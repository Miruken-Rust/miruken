//! H7: a request-scoped miruken context for axum handlers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use miruken::api::Message;
use miruken::{handler, Context, Setup};
use miruken_http::scope::{request_scope, RequestContext};
use tower::ServiceExt;

mod common;

static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

/// One per request context.
struct UnitOfWork(usize);

#[handler]
impl UnitOfWork {
    #[constructor(scoped)]
    fn new() -> Self {
        UnitOfWork(NEXT_ID.fetch_add(1, Ordering::SeqCst))
    }
}

async fn body(response: axum::response::Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn get_request(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header("x-user", "alice")
        .body(Body::empty())
        .unwrap()
}

/// The ids of the unit of work, resolved twice per request.
async fn work(RequestContext(ctx): RequestContext) -> String {
    let a = ctx.require::<UnitOfWork>().await.unwrap();
    let b = ctx.require::<UnitOfWork>().await.unwrap();
    format!("{} {}", a.0, b.0)
}

fn app(ctx: Context) -> Router {
    Router::new()
        .route("/work", get(work))
        .route(
            "/header",
            get(|RequestContext(ctx): RequestContext| async move {
                let parts = ctx.require::<Parts>().await.unwrap();
                format!(
                    "{} {} {}",
                    parts.method,
                    parts.uri.path(),
                    parts.headers["x-user"].to_str().unwrap()
                )
            }),
        )
        .layer(request_scope(ctx))
}

#[tokio::test]
async fn each_request_gets_its_own_scoped_instances() {
    let ctx = Setup::new().handler::<UnitOfWork>().build();
    let app = app(ctx);
    let first = body(app.clone().oneshot(get_request("/work")).await.unwrap()).await;
    let second = body(app.oneshot(get_request("/work")).await.unwrap()).await;
    let ids = |s: &str| -> Vec<usize> { s.split(' ').map(|n| n.parse().unwrap()).collect() };
    let (first, second) = (ids(&first), ids(&second));
    assert_eq!(first[0], first[1], "one per request");
    assert_eq!(second[0], second[1], "one per request");
    assert_ne!(first[0], second[0], "a new one for each request");
}

#[tokio::test]
async fn handlers_see_the_request_parts() {
    let app = app(Setup::new().build());
    let response = app.oneshot(get_request("/header")).await.unwrap();
    assert_eq!(body(response).await, "GET /header alice");
}

#[tokio::test]
async fn the_request_context_ends_after_the_response() {
    let seen: Arc<Mutex<Option<Context>>> = Arc::default();
    let root = Setup::new().build();
    let app = Router::new()
        .route(
            "/",
            get({
                let seen = seen.clone();
                move |RequestContext(ctx): RequestContext| async move {
                    assert!(!ctx.is_ended());
                    *seen.lock().unwrap() = Some(ctx);
                }
            }),
        )
        .layer(request_scope(root.clone()));
    let response = app.oneshot(get_request("/")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let request_ctx = seen.lock().unwrap().take().unwrap();
    assert!(request_ctx.is_ended());
    assert!(!root.is_ended(), "the application's context lives on");
    assert!(request_ctx.parent().is_some());
}

#[tokio::test]
async fn without_the_layer_the_extractor_is_rejected() {
    let app = Router::new().route("/work", get(work));
    let response = app.oneshot(get_request("/work")).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body(response).await.contains("request_scope"));
}

/// Message handlers served by `router` see the request through its context.
#[derive(Default)]
struct WhoAmI;

#[handler]
impl WhoAmI {
    #[handles]
    fn quote(_: &common::GetQuote, parts: Arc<Parts>) -> common::StockQuote {
        common::StockQuote {
            symbol: parts.headers["x-user"].to_str().unwrap().to_owned(),
            value: 0,
        }
    }
}

#[tokio::test]
async fn the_server_sends_messages_through_the_request_context() {
    let ctx = Setup::new()
        .install(common::feature())
        .handler::<WhoAmI>()
        .build();
    let app = miruken_http::router(ctx.clone()).layer(request_scope(ctx.clone()));
    let message = Message::new(common::GetQuote {
        symbol: "MSFT".into(),
    });
    let body_bytes = miruken::api::json::Json::new(&ctx)
        .encode_message(&message)
        .await
        .unwrap();
    let request = Request::post("/process")
        .header("content-type", "application/json")
        .header("x-user", "bob")
        .body(Body::from(body_bytes))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body(response).await.contains("\"Symbol\":\"bob\""));
}
