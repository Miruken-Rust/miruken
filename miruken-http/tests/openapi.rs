//! O1–O3: the schema registry, the OpenAPI document and the docs endpoints.
#![cfg(feature = "openapi")]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use miruken::api::json::TypeRegistry;
use miruken::{Context, Setup};
use miruken_http::openapi::{docs_router, ApiSchema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower::ServiceExt;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "PascalCase")]
struct GetQuote {
    symbol: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "PascalCase")]
struct StockQuote {
    symbol: String,
    value: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "PascalCase")]
struct SellStock {
    symbol: String,
    shares: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "PascalCase")]
struct ListQuotes {
    symbols: Vec<String>,
}

fn feature() -> miruken_http::Feature {
    miruken_http::Feature::new()
        .register::<GetQuote>("test.GetQuote")
        .register::<StockQuote>("test.StockQuote")
        .register::<SellStock>("test.SellStock")
        .register::<ListQuotes>("test.ListQuotes")
}

fn schema() -> ApiSchema {
    ApiSchema::new()
        .title("Stocks")
        .version("1.2.3")
        .register::<GetQuote, StockQuote>("test.GetQuote")
        .register::<SellStock, ()>("test.SellStock")
}

fn context(schema: ApiSchema) -> Context {
    Setup::new().install(feature()).install(schema).build()
}

async fn document(schema: ApiSchema) -> Value {
    ApiSchema::openapi(&context(schema)).await.unwrap()
}

// ===================================================================== O1

#[test]
fn registers_message_schemas() {
    let schema = schema();
    let ids: Vec<&str> = schema.messages().map(|m| m.id()).collect();
    assert_eq!(ids, ["test.GetQuote", "test.SellStock"]);

    let get = schema.message("test.GetQuote").unwrap();
    assert_eq!(
        get.request(),
        &json!({"$ref": "#/components/schemas/GetQuote"})
    );
    let request = schema.resolve_schema(get.request()).unwrap();
    assert_eq!(request["properties"]["Symbol"]["type"], "string");
    assert_eq!(request["required"], json!(["Symbol"]));

    let response = schema.resolve_schema(get.response().unwrap()).unwrap();
    assert_eq!(response["properties"]["Symbol"]["type"], "string");
    assert_eq!(response["properties"]["Value"]["type"], "integer");

    let sell = schema.message("test.SellStock").unwrap();
    assert!(sell.response().is_none());
    let request = &schema.definitions()["SellStock"];
    assert_eq!(request["properties"]["Shares"]["type"], "integer");
}

#[test]
fn registering_an_id_again_replaces_it() {
    let schema = schema().register::<ListQuotes, Vec<StockQuote>>("test.GetQuote");
    assert_eq!(schema.messages().count(), 2);
    let get = schema.message("test.GetQuote").unwrap();
    assert_eq!(
        get.request(),
        &json!({"$ref": "#/components/schemas/ListQuotes"})
    );
    assert_eq!(
        get.response().unwrap(),
        &json!({"type": "array", "items": {"$ref": "#/components/schemas/StockQuote"}})
    );
}

#[tokio::test]
async fn is_provided_by_the_context() {
    let ctx = context(schema());
    let schema = ctx.require::<ApiSchema>().await.unwrap();
    assert_eq!(schema.messages().count(), 2);
}

#[test]
fn examples_go_to_their_messages_and_responses() {
    let schema = schema()
        .register_example(GetQuote {
            symbol: "MSFT".into(),
        })
        .register_example(StockQuote {
            symbol: "MSFT".into(),
            value: 42,
        });
    let get = schema.message("test.GetQuote").unwrap();
    assert_eq!(get.example(), Some(&json!({"Symbol": "MSFT"})));
    assert_eq!(
        get.response_example(),
        Some(&json!({"Symbol": "MSFT", "Value": 42}))
    );
}

#[test]
#[should_panic(expected = "before registering it")]
fn an_example_of_an_unregistered_type_panics() {
    let _ = schema().register_example(ListQuotes { symbols: vec![] });
}

// ===================================================================== O2

#[tokio::test]
async fn documents_process_and_publish() {
    let doc = document(schema()).await;
    assert_eq!(doc["openapi"], "3.1.0");
    assert_eq!(doc["info"], json!({"title": "Stocks", "version": "1.2.3"}));

    let process = &doc["paths"]["/process"]["post"];
    assert_eq!(process["operationId"], "process");
    assert_eq!(
        process["requestBody"],
        json!({"$ref": "#/components/requestBodies/Message"})
    );
    let mut codes: Vec<&String> = process["responses"].as_object().unwrap().keys().collect();
    codes.sort();
    let mut expected = vec!["200", "400", "404", "415", "422", "500"];
    if cfg!(feature = "security") {
        expected.extend(["401", "403"]);
    }
    expected.sort();
    assert_eq!(codes, expected);
    assert_eq!(
        process["responses"]["200"],
        json!({"$ref": "#/components/responses/Response"})
    );
    assert_eq!(
        process["responses"]["422"],
        json!({"$ref": "#/components/responses/ValidationError"})
    );

    let publish = &doc["paths"]["/publish"]["post"];
    assert_eq!(
        publish["requestBody"],
        json!({"$ref": "#/components/requestBodies/Message"})
    );
    assert_eq!(
        publish["responses"]["200"],
        json!({"$ref": "#/components/responses/NoResponse"})
    );
    assert!(publish["responses"].get("404").is_none());
}

#[tokio::test]
async fn the_request_body_is_one_of_the_messages() {
    let doc = document(schema()).await;
    let body = &doc["components"]["requestBodies"]["Message"];
    assert_eq!(body["required"], true);
    let schema = &body["content"]["application/json"]["schema"];
    assert_eq!(schema["required"], json!(["payload"]));
    assert_eq!(
        schema["properties"]["payload"]["oneOf"],
        json!([
            {
                "title": "test.GetQuote",
                "allOf": [
                    {"$ref": "#/components/schemas/GetQuote"},
                    {
                        "type": "object",
                        "required": ["@type"],
                        "properties": {"@type": {"type": "string", "const": "test.GetQuote"}},
                    },
                ],
            },
            {
                "title": "test.SellStock",
                "allOf": [
                    {"$ref": "#/components/schemas/SellStock"},
                    {
                        "type": "object",
                        "required": ["@type"],
                        "properties": {"@type": {"type": "string", "const": "test.SellStock"}},
                    },
                ],
            },
        ])
    );
    let schemas = &doc["components"]["schemas"];
    assert_eq!(
        schemas["GetQuote"]["properties"]["Symbol"]["type"],
        "string"
    );
    assert_eq!(
        schemas["SellStock"]["properties"]["Shares"]["type"],
        "integer"
    );
}

#[tokio::test]
async fn the_response_is_one_of_the_responses() {
    let doc = document(
        schema()
            .register::<ListQuotes, Vec<StockQuote>>("test.ListQuotes")
            .register::<GetQuote, StockQuote>("test.GetQuote"),
    )
    .await;
    let schema =
        &doc["components"]["responses"]["Response"]["content"]["application/json"]["schema"];
    // No `required`: a message without a response answers `{}`.
    assert!(schema.get("required").is_none());
    assert_eq!(
        schema["properties"]["payload"]["oneOf"],
        json!([
            {
                "title": "[]test.StockQuote",
                "type": "object",
                "required": ["@type", "@values"],
                "properties": {
                    "@type": {"type": "string", "const": "[]test.StockQuote"},
                    "@values": {"type": "array", "items": {"$ref": "#/components/schemas/StockQuote"}},
                },
            },
            {
                "title": "test.StockQuote",
                "allOf": [
                    {"$ref": "#/components/schemas/StockQuote"},
                    {
                        "type": "object",
                        "required": ["@type"],
                        "properties": {"@type": {"type": "string", "const": "test.StockQuote"}},
                    },
                ],
            },
        ])
    );
}

#[tokio::test]
async fn an_unregistered_response_has_any_type_id() {
    #[derive(Serialize, JsonSchema)]
    struct Unregistered {
        id: u32,
    }
    let doc = document(ApiSchema::new().register::<GetQuote, Unregistered>("test.GetQuote")).await;
    let payload = &doc["components"]["responses"]["Response"]["content"]["application/json"]
        ["schema"]["properties"]["payload"]["oneOf"][0];
    assert!(payload.get("title").is_none());
    assert_eq!(
        payload["allOf"][1]["properties"]["@type"],
        json!({"type": "string"})
    );
}

#[tokio::test]
async fn commands_only_answer_no_response() {
    let doc = document(ApiSchema::new().register::<SellStock, ()>("test.SellStock")).await;
    assert_eq!(
        doc["paths"]["/process"]["post"]["responses"]["200"],
        json!({"$ref": "#/components/responses/NoResponse"})
    );
    assert!(doc["components"]["responses"].get("Response").is_none());
    assert_eq!(
        doc["components"]["responses"]["NoResponse"]["content"]["application/json"]["schema"],
        json!({"type": "object", "maxProperties": 0})
    );
}

#[tokio::test]
async fn errors_use_the_json_surrogates() {
    let doc = document(schema()).await;
    let responses = &doc["components"]["responses"];
    let payload = |name: &str| {
        responses[name]["content"]["application/json"]["schema"]["properties"]["payload"].clone()
    };
    assert_eq!(
        payload("ValidationError"),
        json!({"$ref": "#/components/schemas/json.Outcome"})
    );
    for name in ["BadRequest", "NotHandled", "GenericError"] {
        assert_eq!(
            payload(name),
            json!({"$ref": "#/components/schemas/json.Error"}),
            "{name}"
        );
    }
    assert_eq!(
        responses["UnsupportedMediaType"]["content"]["text/plain"]["schema"],
        json!({"type": "string"})
    );
    let schemas = &doc["components"]["schemas"];
    assert_eq!(
        schemas["json.Error"]["properties"]["@type"]["const"],
        "json.Error"
    );
    assert_eq!(
        schemas["json.Outcome"]["properties"]["@values"]["items"],
        json!({"$ref": "#/components/schemas/json.OutcomeField"})
    );
}

#[tokio::test]
async fn examples_carry_their_type_id() {
    let doc = document(schema().register_example(GetQuote {
        symbol: "MSFT".into(),
    }))
    .await;
    assert_eq!(
        doc["components"]["requestBodies"]["Message"]["content"]["application/json"]["examples"],
        json!({
            "test.GetQuote": {
                "value": {"payload": {"@type": "test.GetQuote", "Symbol": "MSFT"}},
            },
        })
    );
}

#[test]
fn document_takes_response_ids_from_the_registry() {
    // An empty registry knows no response id.
    let doc = schema().document(&TypeRegistry::default());
    let payload = &doc["components"]["responses"]["Response"]["content"]["application/json"]
        ["schema"]["properties"]["payload"]["oneOf"][0];
    assert_eq!(
        payload["allOf"][1]["properties"]["@type"],
        json!({"type": "string"})
    );
}

#[tokio::test]
async fn openapi_needs_an_api_schema() {
    let ctx = Setup::new().install(feature()).build();
    let error = ApiSchema::openapi(&ctx).await.unwrap_err();
    assert!(
        matches!(error, miruken::Error::NotHandled { .. }),
        "{error}"
    );
}

// ===================================================================== O3

async fn get(app: Router, path: &str) -> (StatusCode, Option<String>, String) {
    let response = app
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn serves_the_document() {
    let ctx = context(schema());
    let expected = ApiSchema::openapi(&ctx).await.unwrap();
    let (status, content_type, body) = get(docs_router(ctx), "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("application/json"));
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), expected);
}

#[tokio::test]
async fn serves_swagger_ui() {
    let (status, content_type, body) = get(docs_router(context(schema())), "/docs").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
    assert!(body.contains("SwaggerUIBundle"));
    assert!(body.contains(r#"new URL("openapi.json", window.location.href)"#));
}

#[tokio::test]
async fn no_document_without_an_api_schema() {
    let ctx = Setup::new().install(feature()).build();
    let (status, _, _) = get(docs_router(ctx), "/openapi.json").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn merges_with_the_message_router() {
    let ctx = context(schema());
    let app = miruken_http::router(ctx.clone()).merge(docs_router(ctx));
    let (status, _, body) = get(app.clone(), "/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("/process"));
    let (status, _, _) = get(app.clone(), "/docs").await;
    assert_eq!(status, StatusCode::OK);
    // `/process` is still served.
    let response = app
        .oneshot(
            Request::post("/process")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    r#"{"payload": {"@type": "test.SellStock", "Symbol": "MSFT", "Shares": 1}}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    // No handler for SellStock here.
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn works_nested_under_a_prefix() {
    let app = Router::new().nest("/api", docs_router(context(schema())));
    let (status, _, _) = get(app.clone(), "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = get(app, "/api/docs").await;
    assert_eq!(status, StatusCode::OK);
}
