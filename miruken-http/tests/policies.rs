//! H6: http client policies (Go's `http.Policy`, `http.Pipeline`, `http.Client` and
//! `http.BasicAuth`).

use std::sync::{Arc, Mutex};

use axum::http::header::AUTHORIZATION;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::Router;
use miruken::api::Routed;
use miruken::Error;
use miruken_http::client::{BasicAuth, HttpPolicy, PolicyNext, WithClient};
use miruken_http::HttpOptions;
use reqwest::header::{HeaderMap as ReqwestHeaders, HeaderValue};
use reqwest::{Request, Response};
use serde_json::json;

mod common;
use common::{GetQuote, StockQuote};

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// A server answering every `/process` with a `StockQuote` whose symbol is the
/// request's `header`.
async fn echo(header: &'static str) -> String {
    serve(Router::new().route(
        "/process",
        post(move |headers: HeaderMap| async move {
            let value = headers
                .get(header)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("<none>")
                .to_owned();
            axum::Json(json!({
                "payload": { "@type": "test.StockQuote", "Symbol": value, "Value": 1 }
            }))
        }),
    ))
    .await
}

fn client(options: HttpOptions) -> miruken::Context {
    let ctx = miruken::Setup::new().install(common::feature()).build();
    ctx.store(options);
    ctx
}

async fn echoed(ctx: &miruken::Composer, url: String) -> Result<String, Error> {
    let routed = Routed::new(
        GetQuote {
            symbol: "MSFT".into(),
        },
        url,
    );
    let response = ctx.send_routed(&routed).await?.await?;
    Ok(response.get::<StockQuote>().unwrap().symbol.clone())
}

#[derive(Debug)]
struct AddHeader(&'static str, &'static str);

impl HttpPolicy for AddHeader {
    async fn apply(&self, mut request: Request, next: PolicyNext<'_>) -> Result<Response, Error> {
        request
            .headers_mut()
            .insert(self.0, HeaderValue::from_static(self.1));
        next.run(request).await
    }
}

/// Records its name before and after the rest of the pipeline.
#[derive(Debug)]
struct Record(&'static str, Arc<Mutex<Vec<String>>>);

impl HttpPolicy for Record {
    async fn apply(&self, request: Request, next: PolicyNext<'_>) -> Result<Response, Error> {
        self.1.lock().unwrap().push(format!("{} before", self.0));
        let response = next.run(request).await;
        self.1.lock().unwrap().push(format!("{} after", self.0));
        response
    }
}

/// Answers without sending anything.
#[derive(Debug)]
struct Refuse;

impl HttpPolicy for Refuse {
    async fn apply(&self, _: Request, _: PolicyNext<'_>) -> Result<Response, Error> {
        Err(Error::Invalid("refused".into()))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_adds_a_header() {
    let url = echo("x-tenant").await;
    let ctx = client(HttpOptions::new().policy(AddHeader("x-tenant", "acme")));
    assert_eq!(echoed(&ctx, url).await.unwrap(), "acme");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_added_per_call() {
    let url = echo("x-tenant").await;
    let ctx = miruken::Setup::new().install(common::feature()).build();
    let tenant = ctx.with_options(HttpOptions::new().policy(AddHeader("x-tenant", "per-call")));
    assert_eq!(echoed(&tenant, url.clone()).await.unwrap(), "per-call");
    assert_eq!(echoed(&ctx, url).await.unwrap(), "<none>");
}

#[tokio::test(flavor = "multi_thread")]
async fn per_call_policies_run_before_stored_ones() {
    let url = echo("x-tenant").await;
    let log = Arc::new(Mutex::new(Vec::new()));
    let ctx = client(HttpOptions::new().policy(Record("stored", log.clone())));
    let composer = ctx.with_options(HttpOptions::new().policy(Record("call", log.clone())));
    echoed(&composer, url).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["call before", "stored before", "stored after", "call after"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_policy_sends_as_is() {
    let url = echo("x-tenant").await;
    assert_eq!(
        echoed(&client(HttpOptions::new()), url).await.unwrap(),
        "<none>"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn basic_auth_reaches_the_server() {
    let url = echo(AUTHORIZATION.as_str()).await;
    let ctx = client(HttpOptions::new().policy(BasicAuth::new("user", "password")));
    // base64("user:password")
    assert_eq!(
        echoed(&ctx, url).await.unwrap(),
        "Basic dXNlcjpwYXNzd29yZA=="
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn policies_run_in_order() {
    let url = echo("x-tenant").await;
    let log = Arc::new(Mutex::new(Vec::new()));
    let ctx = client(
        HttpOptions::new()
            .policy(Record("outer", log.clone()))
            .policy(Record("inner", log.clone())),
    );
    echoed(&ctx, url).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        ["outer before", "inner before", "inner after", "outer after"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_can_answer_without_sending() {
    let url = echo("x-tenant").await;
    let log = Arc::new(Mutex::new(Vec::new()));
    let ctx = client(
        HttpOptions::new()
            .policy(Refuse)
            .policy(Record("never", log.clone())),
    );
    let err = echoed(&ctx, url).await.unwrap_err();
    assert!(
        matches!(&err, Error::Invalid(m) if m == "refused"),
        "{err:?}"
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn with_client_sends_through_that_client() {
    let url = echo("x-client").await;
    let mut headers = ReqwestHeaders::new();
    headers.insert("x-client", HeaderValue::from_static("custom"));
    let custom = reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .unwrap();
    let ctx = client(
        HttpOptions::new()
            .policy(WithClient(custom))
            .policy(AddHeader("x-other", "still runs")),
    );
    assert_eq!(echoed(&ctx, url).await.unwrap(), "custom");
}
