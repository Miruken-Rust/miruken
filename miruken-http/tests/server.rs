//! H2–H3: `POST /process` and `/publish`, content types, error payloads and status codes.

use std::collections::HashMap;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use miruken::api::json::null_default;
use miruken::{handler, Error};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower::ServiceExt;

mod common;

async fn call(
    app: Router,
    path: &str,
    content_type: Option<&str>,
    body: &str,
) -> (StatusCode, Option<String>, String) {
    let mut request = Request::post(path);
    if let Some(content_type) = content_type {
        request = request.header(header::CONTENT_TYPE, content_type);
    }
    let response = app
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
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

async fn post_json(app: Router, path: &str, body: &str) -> (StatusCode, Value) {
    let (status, content_type, body) = call(app, path, Some("application/json"), body).await;
    assert_eq!(content_type.as_deref(), Some("application/json"), "{body}");
    (status, serde_json::from_str(&body).unwrap())
}

fn app() -> Router {
    miruken_http::router(common::server_context().0)
}

// --- H2: success path -----------------------------------------------------------------

#[tokio::test]
async fn process_returns_the_response() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":"MSFT"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({"payload": {"@type": "test.StockQuote", "Symbol": "MSFT", "Value": 40}})
    );
}

#[tokio::test]
async fn process_command_returns_a_null_payload() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.SellStock","Symbol":"MSFT","Shares":3}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"payload": null}));
}

/// A message a Go client sends, with its nil slice and map.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CreateTeam {
    name: String,
    #[serde(default, deserialize_with = "null_default")]
    players: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    tags: HashMap<String, String>,
}

#[derive(Default)]
struct TeamHandler;

#[handler]
impl TeamHandler {
    #[handles]
    fn create(team: &CreateTeam) -> Result<(), Error> {
        if team.name == "Breakaway" && team.players.is_empty() && team.tags.is_empty() {
            return Ok(());
        }
        Err(Error::Invalid(format!("unexpected {team:?}")))
    }
}

#[tokio::test]
async fn a_body_written_by_go_with_nil_fields() {
    let ctx = miruken::Setup::new()
        .install(miruken_http::Feature::new().register::<CreateTeam>("main.CreateTeam"))
        .handler::<TeamHandler>()
        .build();
    // Copied from the output of Go's stdjson mapper, as is the answer.
    let (status, _, body) = call(
        miruken_http::router(ctx),
        "/process",
        Some("application/json"),
        r#"{"payload":{"@type":"main.CreateTeam","Name":"Breakaway","Players":null,"Tags":null}}"#,
    )
    .await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::OK, r#"{"payload":null}"#)
    );
}

#[tokio::test]
async fn process_accepts_json_with_parameters_and_sub_paths() {
    let (status, _, body) = call(
        app(),
        "/process/quotes",
        Some("application/json; charset=utf-8"),
        r#"{"payload":{"@type":"test.GetQuote","Symbol":"GOOGL"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(r#""Value":50"#), "{body}");
}

#[tokio::test]
async fn publish_reaches_every_handler() {
    let (ctx, sold) = common::server_context();
    let (status, body) = post_json(
        miruken_http::router(ctx),
        "/publish",
        r#"{"payload":{"@type":"test.StockSold","Symbol":"MSFT"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"payload": null}));
    assert_eq!(sold.count(), 2);
}

#[tokio::test]
async fn process_reaches_one_handler() {
    let (ctx, sold) = common::server_context();
    let (status, _) = post_json(
        miruken_http::router(ctx),
        "/process",
        r#"{"payload":{"@type":"test.StockSold","Symbol":"MSFT"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sold.count(), 1);
}

#[tokio::test]
async fn publish_without_handlers_succeeds() {
    let (status, body) = post_json(
        app(),
        "/publish",
        r#"{"payload":{"@type":"test.Unhandled","id":1}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"payload": null}));
}

#[tokio::test]
async fn missing_content_type_is_400() {
    let (status, _, _) = call(app(), "/process", None, "{}").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn other_content_type_is_415() {
    let (status, _, _) = call(app(), "/process", Some("application/xml"), "<x/>").await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn get_is_405() {
    let response = app()
        .oneshot(Request::get("/process").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
}

// --- H3: errors -----------------------------------------------------------------------

#[tokio::test]
async fn unhandled_message_is_404() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.Unhandled","id":1}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["payload"]["@type"], "json.Error");
    assert!(body["payload"]["Message"]
        .as_str()
        .unwrap()
        .contains("not handled"));
}

#[tokio::test]
async fn unknown_type_id_is_400() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.Nope","Symbol":"MSFT"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        json!({"payload": {"@type": "json.Error", "Message": "json: unknown type id \"test.Nope\""}})
    );
}

#[tokio::test]
async fn validation_failure_is_422_with_the_outcome() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":""}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body,
        json!({"payload": {"@type": "json.Outcome", "@values": [
            {"PropertyName": "Symbol", "Errors": ["Symbol is required"], "Nested": null}
        ]}})
    );
}

#[tokio::test]
async fn malformed_json_is_400() {
    let (status, body) = post_json(app(), "/process", r#"{"payload": {"#).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["payload"]["@type"], "json.Error");
}

#[tokio::test]
async fn missing_payload_is_400() {
    let (status, _) = post_json(app(), "/process", r#"{"message": {}}"#).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn wrong_field_type_is_400() {
    let (status, _) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":7}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn handler_failure_is_500() {
    let (status, body) = post_json(
        app(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":"EX"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body,
        json!({"payload": {"@type": "json.Error", "Message": "stock exchange is down"}})
    );
}

#[tokio::test]
async fn handler_panic_is_500() {
    let (status, body) =
        post_json(app(), "/process", r#"{"payload":{"@type":"test.Explode"}}"#).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body["payload"]["Message"]
        .as_str()
        .unwrap()
        .contains("boom"));
}

#[derive(Default)]
struct CustomCodes;

#[handler]
impl CustomCodes {
    #[maps(to = "http:status-code")]
    fn status(error: &Error) -> Option<u16> {
        match error {
            Error::Invalid(_) => Some(503),
            Error::Validation(_) => Some(400),
            _ => None,
        }
    }
}

#[tokio::test]
async fn applications_map_their_own_status_codes() {
    // Registered before the feature, so it is asked first and can override 422.
    let ctx = miruken::Setup::new()
        .handler::<CustomCodes>()
        .install(common::feature())
        .handler::<common::StockHandler>()
        .build();
    let app = miruken_http::router(ctx);
    let (status, _) = post_json(
        app.clone(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":"EX"}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _) = post_json(
        app.clone(),
        "/process",
        r#"{"payload":{"@type":"test.GetQuote","Symbol":""}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // Errors it leaves alone keep the default codes.
    let (status, _) = post_json(
        app,
        "/process",
        r#"{"payload":{"@type":"test.Unhandled","id":1}}"#,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
