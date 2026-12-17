//! O1–O3 and W4: the schema registry, the OpenAPI document and the docs endpoints. Ports
//! miruken-go `api/http/httpsrv/openapi/test/openapi_test.go`; its `feature_test.go` is a
//! generated handler list without cases.
#![cfg(feature = "openapi")]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use miruken::api::json::TypeRegistry;
use miruken::{handler, handles, Context, Error, Instance, Setup};
use miruken_http::openapi::{docs_router, ApiSchema, Config};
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
fn an_example_of_an_undocumented_type_fails_the_setup() {
    let error = Setup::new()
        .install(feature())
        .install(schema().register_example(ListQuotes { symbols: vec![] }))
        .try_build()
        .unwrap_err();
    assert!(error.to_string().contains("ListQuotes"), "{error}");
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
    assert_eq!(schema["required"], json!(["payload"]));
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
            // `test.SellStock` has no response.
            {"type": "null"},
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
        json!({
            "type": "object",
            "required": ["payload"],
            "properties": {"payload": {"type": "null"}},
        })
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
    let mut expected = ApiSchema::openapi(&ctx).await.unwrap();
    assert!(expected.get("servers").is_none());
    expected["servers"] = json!([{"url": "http://quotes.example"}]);
    let (status, content_type, body) =
        get(docs_router(ctx), "http://quotes.example/openapi.json").await;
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

// ===================================================================== W4

/// Go's `PlayerHandler`.
#[derive(Default)]
struct PlayerHandler;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct Address {
    line: String,
    zip: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct CreatePlayer {
    name: String,
    address: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct UpdatePlayer {
    id: i32,
    name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct PlayerResult {
    id: i32,
    version: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct DeletePlayer {
    id: i32,
}

/// Has no schema.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct BanPlayer {}

/// Has no json id.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct InternalPlayer {}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
struct FindPlayer {
    id: i32,
}

#[handler]
impl PlayerHandler {
    #[handles]
    async fn create(_: &CreatePlayer) -> Result<PlayerResult, Error> {
        Ok(PlayerResult { id: 1, version: 1 })
    }

    #[handles]
    fn update(_: &UpdatePlayer) -> Option<PlayerResult> {
        None
    }

    #[handles]
    fn delete(_: &DeletePlayer) {}

    #[handles]
    fn ban(_: &BanPlayer) {}

    #[handles]
    fn internal(_: &InternalPlayer) {}

    #[handles]
    fn find(_: &FindPlayer) -> Instance {
        Instance::new(PlayerResult { id: 1, version: 1 })
    }
}

#[handles]
fn audit(_: &CreatePlayer) {}

fn players(schema: ApiSchema) -> Setup {
    Setup::new()
        .install(
            miruken_http::Feature::new()
                .register::<CreatePlayer>("team.CreatePlayer")
                .register::<UpdatePlayer>("team.UpdatePlayer")
                .register::<DeletePlayer>("team.DeletePlayer")
                .register::<BanPlayer>("team.BanPlayer")
                .register::<FindPlayer>("team.FindPlayer")
                .register::<PlayerResult>("team.PlayerResult"),
        )
        .install(schema)
        .handler::<PlayerHandler>()
        .handler::<audit>()
}

/// Go's "Generates OpenApi", with what its installer puts in the document.
#[tokio::test]
async fn documents_the_messages_of_every_handler() {
    let schema = ApiSchema::new()
        .title("Team Api")
        .description("REST Api used for managing Teams")
        .base(json!({
            "info": {
                "license": {"name": "MIT", "url": "https://opensource.org/licenses/MIT"},
                "contact": {"url": "https://github.com/craig/team-microservice"},
            },
        }))
        .register_example(DeletePlayer { id: 7 })
        .register_example(PlayerResult { id: 1, version: 2 });
    let ctx = players(schema).build();
    let schema = ctx.require::<ApiSchema>().await.unwrap();
    let ids: Vec<&str> = schema.messages().map(|m| m.id()).collect();
    // Neither the one without a schema nor the one without an id.
    assert_eq!(
        ids,
        [
            "team.CreatePlayer",
            "team.UpdatePlayer",
            "team.DeletePlayer",
            "team.FindPlayer"
        ]
    );
    // The first handler documents a message.
    let create = schema.message("team.CreatePlayer").unwrap();
    assert!(create.handler().unwrap().ends_with("PlayerHandler"));
    assert!(create.response().is_some());

    let doc = ApiSchema::openapi(&ctx).await.unwrap();
    assert_eq!(doc["info"]["title"], "Team Api");
    assert_eq!(doc["info"]["license"]["name"], "MIT");
    let paths: Vec<&String> = doc["paths"].as_object().unwrap().keys().collect();
    assert_eq!(
        paths,
        [
            "/process",
            "/publish",
            "/process/createplayer",
            "/process/updateplayer",
            "/process/deleteplayer",
            "/process/findplayer",
        ]
    );

    let create = &doc["paths"]["/process/createplayer"]["post"];
    assert_eq!(create["operationId"], "CreatePlayer");
    assert_eq!(
        create["description"],
        "Handled by `openapi::PlayerHandler`."
    );
    assert_eq!(create["tags"], json!(["openapi"]));
    assert_eq!(
        create["requestBody"]["$ref"],
        "#/components/requestBodies/CreatePlayerRequest"
    );
    assert_eq!(
        create["responses"]["200"]["$ref"],
        "#/components/responses/CreatePlayerResponse"
    );
    assert_eq!(
        create["responses"]["422"]["$ref"],
        "#/components/responses/ValidationError"
    );
    let components = &doc["components"];
    let request = &components["requestBodies"]["CreatePlayerRequest"];
    let payload = &request["content"]["application/json"]["schema"]["properties"]["payload"];
    assert_eq!(
        payload["allOf"][0]["$ref"],
        "#/components/schemas/CreatePlayer"
    );
    assert_eq!(
        payload["allOf"][1]["properties"]["@type"]["const"],
        "team.CreatePlayer"
    );
    assert!(components["schemas"]["Address"].is_object());

    let response = &components["responses"]["CreatePlayerResponse"]["content"]["application/json"];
    assert_eq!(
        response["example"],
        json!({"payload": {"@type": "team.PlayerResult", "id": 1, "version": 2}})
    );
    assert_eq!(
        components["requestBodies"]["DeletePlayerRequest"]["content"]["application/json"]
            ["example"],
        json!({"payload": {"@type": "team.DeletePlayer", "id": 7}})
    );
    assert_eq!(
        doc["paths"]["/process/deleteplayer"]["post"]["responses"]["200"]["$ref"],
        "#/components/responses/NoResponse"
    );
    // An `Instance` could be anything.
    let find = &components["responses"]["FindPlayerResponse"]["content"]["application/json"]
        ["schema"]["properties"]["payload"];
    assert_eq!(find["allOf"][0], json!({}));
}

#[tokio::test]
async fn every_reference_resolves() {
    fn references<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    match value {
                        Value::String(reference) if key == "$ref" => found.push(reference),
                        value => references(value, found),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| references(item, found)),
            _ => {}
        }
    }
    let ctx = players(ApiSchema::new()).build();
    let doc = ApiSchema::openapi(&ctx).await.unwrap();
    let mut found = Vec::new();
    references(&doc, &mut found);
    assert!(found.len() > 20);
    for reference in found {
        let pointer = reference.strip_prefix('#').unwrap();
        assert!(doc.pointer(pointer).is_some(), "{reference}");
    }
}

#[tokio::test]
async fn a_registered_message_wins_over_its_handler() {
    let schema = ApiSchema::new().register::<FindPlayer, PlayerResult>("team.FindPlayer");
    let ctx = players(schema).build();
    let schema = ctx.require::<ApiSchema>().await.unwrap();
    let find = schema.message("team.FindPlayer").unwrap();
    assert_eq!(
        find.response(),
        Some(&json!({"$ref": "#/components/schemas/PlayerResult"}))
    );
    assert_eq!(find.handler(), None);
    assert_eq!(schema.messages().count(), 4);
}

#[tokio::test]
async fn operations_have_their_own_names() {
    let doc = document(
        ApiSchema::new()
            .register::<GetQuote, ()>("a.Get")
            .register::<SellStock, ()>("b.get")
            .register::<ListQuotes, ()>("c.Process")
            .register::<StockQuote, ()>("d.process")
            .register::<StockQuote, ()>("e.Quote<T>"),
    )
    .await;
    let mut operations = std::collections::HashSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        let id = item["post"]["operationId"].as_str().unwrap();
        assert!(operations.insert(id.to_owned()), "{path} {id}");
    }
    for name in ["Get", "get1", "Process", "process1", "Quote_T_"] {
        assert!(operations.contains(name), "{name} in {operations:?}");
    }
    assert_eq!(doc["paths"].as_object().unwrap().len(), 7);
}

#[tokio::test]
async fn an_operation_path_is_served() {
    let app = miruken_http::router(players(ApiSchema::new()).build());
    let body = r#"{"payload": {"@type": "team.CreatePlayer", "name": "Tim", "address": {"line": "1", "zip": "2"}}}"#;
    let request = Request::post("/process/createplayer")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn extra_components_and_base_are_merged() {
    let doc = document(
        schema()
            .component::<Address>()
            .base(json!({"info": {"version": "9"}, "tags": [{"name": "quotes"}]})),
    )
    .await;
    assert!(doc["components"]["schemas"]["Address"].is_object());
    assert_eq!(doc["info"], json!({"title": "Stocks", "version": "9"}));
    assert_eq!(doc["tags"], json!([{"name": "quotes"}]));
    assert!(doc["components"]["schemas"]["GetQuote"].is_object());
}

fn oauth() -> Config {
    Config::new()
        .authorization_url("https://login.example/authorize")
        .token_url("https://login.example/token")
        .client_id("docs</script>")
        .scope("read", "Read quotes")
        .scope("sell", "Sell stock")
}

#[tokio::test]
async fn the_config_becomes_security_schemes() {
    assert_eq!(oauth().scope_names(), ["read", "sell"]);
    assert_eq!(oauth().scope_map()["sell"], "Sell stock");

    let config = oauth().open_id_connect_url("https://login.example/.well-known");
    let doc = document(schema().config(config)).await;
    assert_eq!(
        doc["components"]["securitySchemes"],
        json!({
            "oauth2": {
                "type": "oauth2",
                "flows": {
                    "authorizationCode": {
                        "authorizationUrl": "https://login.example/authorize",
                        "tokenUrl": "https://login.example/token",
                        "scopes": {"read": "Read quotes", "sell": "Sell stock"},
                    },
                },
            },
            "openId": {
                "type": "openIdConnect",
                "openIdConnectUrl": "https://login.example/.well-known",
            },
        })
    );
    assert_eq!(
        doc["security"],
        json!([{"oauth2": ["read", "sell"]}, {"openId": ["read", "sell"]}])
    );
    assert!(document(schema().config(Config::new()))
        .await
        .get("security")
        .is_none());
}

#[tokio::test]
async fn swagger_ui_signs_in_with_the_config() {
    let (_, _, body) = get(docs_router(context(schema().config(oauth()))), "/docs").await;
    assert!(body.contains("initOAuth("), "{body}");
    assert!(
        body.contains(r#""clientId":"docs\u003c/script>""#),
        "{body}"
    );
    assert!(body.contains(r#""scopes":["read","sell"]"#), "{body}");
    let (_, _, body) = get(docs_router(context(schema())), "/docs").await;
    assert!(!body.contains("initOAuth("));

    let path = "/docs/oauth2-redirect.html";
    let (status, _, body) = get(docs_router(context(schema())), path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("swaggerUIRedirectOauth2"));
}

#[tokio::test]
async fn servers_come_from_the_request() {
    async fn servers(app: Router, path: &str, headers: &[(&str, &str)]) -> Value {
        let mut request = Request::get(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let request = request.body(Body::empty()).unwrap();
        let response = app.oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&body).unwrap()["servers"].clone()
    }
    let base = json!({"servers": [{"url": "http://127.0.0.1:9234", "description": "Local"}]});
    let docs = docs_router(context(schema().base(base)));
    let local = json!({"url": "http://127.0.0.1:9234", "description": "Local"});
    assert_eq!(
        servers(
            docs.clone(),
            "/openapi.json",
            &[("host", "quotes.example:81")]
        )
        .await,
        json!([{"url": "http://quotes.example:81"}, local])
    );
    assert_eq!(
        servers(docs.clone(), "/openapi.json", &[("host", "127.0.0.1:9234")]).await,
        json!([{"url": "http://127.0.0.1:9234"}])
    );
    let proxied = [
        ("host", "quotes.example"),
        ("x-forwarded-proto", "https, http"),
    ];
    let nested = Router::new().nest("/api", docs.clone());
    assert_eq!(
        servers(nested, "/api/openapi.json", &proxied).await[0],
        json!({"url": "https://quotes.example/api"})
    );
    // Without a host there is only what was configured.
    assert_eq!(servers(docs, "/openapi.json", &[]).await, json!([local]));
}

#[tokio::test]
async fn swagger_ui_files() {
    let app = Router::new().nest("/api", docs_router(context(schema())));
    let (_, _, page) = get(app.clone(), "/api/docs").await;
    if !cfg!(feature = "swagger-ui") {
        assert!(page.contains(r#"src="https://unpkg.com/swagger-ui-dist@"#));
        return;
    }
    assert!(!page.contains("https://"), "{page}");
    let mut found = 0;
    for link in page.split(['"']).filter(|s| s.starts_with("docs/")) {
        // Relative to `/api/docs`.
        let path = format!("/api/{link}");
        let response = app
            .clone()
            .oneshot(Request::get(&path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        found += 1;
    }
    assert_eq!(found, 6);
}
