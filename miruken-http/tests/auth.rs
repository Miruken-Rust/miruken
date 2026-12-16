//! H8: http authentication middleware (port of Go's
//! `api/http/httpsrv/auth/test/middleware_test.go`), and H9: 401/403 for access denied.
#![cfg(feature = "security")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use miruken::api::json::Json;
use miruken::api::{Message, Routed};
use miruken::security::login::{AnyModule, Flow, Module, ModuleEntry, NameCallback};
use miruken::security::{password, Principal, Required, Subject, User};
use miruken::{config, handler, Composer, Context, Error, Setup};
use miruken_http::auth::Authentication;
use miruken_http::client::BasicAuth;
use miruken_http::scope::{request_scope, RequestContext};
use miruken_http::HttpOptions;
use serde_json::json;
use tower::ServiceExt;

mod common;
use common::{GetQuote, StockQuote};

fn setup() -> Context {
    Setup::new().install(password::Feature).build()
}

/// A `login.pwd` flow accepting `user` with `password`.
fn password_flow(password: &str) -> Flow {
    Flow(vec![
        ModuleEntry::new(password::MODULE).option("credentials", json!({ "user": password }))
    ])
}

async fn hello(RequestContext(ctx): RequestContext) -> String {
    let subject = ctx.require::<Subject>().await.unwrap();
    match subject.first::<User>() {
        Some(user) => format!("Hello {}", user.name()),
        None => "Hello World".to_owned(),
    }
}

fn app(ctx: Context, auth: Authentication) -> Router {
    Router::new()
        .route("/", get(hello))
        .layer(auth)
        .layer(request_scope(ctx))
}

fn request(authorization: Option<&str>) -> Request<Body> {
    let mut builder = Request::get("http://hello.com/");
    if let Some(value) = authorization {
        builder = builder.header(AUTHORIZATION, value);
    }
    builder.body(Body::empty()).unwrap()
}

/// `Basic base64(user:password)`.
fn basic(user: &str, password: &str) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
    format!("Basic {encoded}")
}

async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn challenge(response: &Response) -> Vec<String> {
    response
        .headers()
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect()
}

// --- Go's middleware_test cases ------------------------------------------------------

#[tokio::test]
async fn authorize() {
    let app = app(
        setup(),
        Authentication::flow(password_flow("password")).basic(),
    );
    let response = app
        .oneshot(request(Some(&basic("user", "password"))))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Hello user");
}

#[tokio::test]
async fn anonymous() {
    let app = app(setup(), Authentication::flow(password_flow("foo")).basic());
    let response = app
        .oneshot(request(Some(&basic("user", "password"))))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Hello World");
}

#[tokio::test]
async fn deny() {
    let app = app(
        setup(),
        Authentication::flow(password_flow("password"))
            .basic_in_realm("api")
            .required(),
    );
    let response = app
        .oneshot(request(Some(&basic("user", "foo"))))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(challenge(&response), ["Basic realm=\"api\""]);
}

// --- more ----------------------------------------------------------------------------

#[tokio::test]
async fn no_credentials_go_on_anonymously_unless_required() {
    let auth = Authentication::flow(password_flow("password")).basic();
    let response = app(setup(), auth.clone())
        .oneshot(request(None))
        .await
        .unwrap();
    assert_eq!(text(response).await, "Hello World");

    let response = app(setup(), auth.required())
        .oneshot(request(None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(challenge(&response), ["Basic"]);
}

#[tokio::test]
async fn unreadable_basic_credentials_are_challenged() {
    let app = app(
        setup(),
        Authentication::flow(password_flow("password")).basic(),
    );
    let response = app.oneshot(request(Some("Basic !!!"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        challenge(&response),
        ["Basic error_description=\"invalid basic credentials\""]
    );
}

#[tokio::test]
async fn without_the_request_scope_it_fails() {
    let app = Router::new()
        .route("/", get(|| async { "unreachable" }))
        .layer(Authentication::flow(password_flow("password")).basic());
    let response = app.oneshot(request(None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

/// A bearer token module: the token `good` is user `alice`, anything else fails.
#[derive(Debug)]
struct TokenModule(Arc<AtomicUsize>);

impl Module for TokenModule {
    async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        let token = NameCallback::new("token", "");
        composer.command(&token).await?;
        match token.name().as_deref() {
            Some("good") => {
                subject.add_principal(User::new("alice"));
                Ok(())
            }
            _ => Err(Error::Login("invalid token".into())),
        }
    }

    async fn logout(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        subject.remove_principals(&[&User::new("alice")]);
        Ok(())
    }
}

/// Logouts of `TokenModule`.
#[derive(Debug, Default)]
struct Logouts(Arc<AtomicUsize>);

#[derive(Default)]
struct TokenFactory;

#[handler]
impl TokenFactory {
    #[creates(key = "login.token")]
    fn create(logouts: Arc<Logouts>) -> AnyModule {
        AnyModule::new(TokenModule(logouts.0.clone()))
    }
}

fn token_setup() -> (Context, Arc<AtomicUsize>) {
    let ctx = Setup::new().handler::<TokenFactory>().build();
    let logouts = Arc::new(AtomicUsize::new(0));
    ctx.store(Logouts(logouts.clone()));
    (ctx, logouts)
}

fn token_flow() -> Flow {
    Flow(vec![ModuleEntry::new("login.token")])
}

#[tokio::test]
async fn bearer_tokens_log_in_and_out() {
    let (ctx, logouts) = token_setup();
    let app = app(ctx, Authentication::flow(token_flow()).bearer());
    let response = app.oneshot(request(Some("Bearer good"))).await.unwrap();
    assert_eq!(text(response).await, "Hello alice");
    assert_eq!(
        logouts.load(Ordering::SeqCst),
        1,
        "logged out after the response"
    );
}

#[tokio::test]
async fn a_failed_login_is_challenged_with_its_error() {
    let (ctx, _) = token_setup();
    let app = app(
        ctx,
        Authentication::flow(token_flow()).bearer_in_realm("api"),
    );
    let response = app.oneshot(request(Some("Bearer bad"))).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        challenge(&response),
        ["Bearer realm=\"api\", error_description=\"login: invalid token\""]
    );
}

#[tokio::test]
async fn flows_are_tried_in_order() {
    let ctx = Setup::new()
        .install(password::Feature)
        .handler::<TokenFactory>()
        .build();
    ctx.store(Logouts::default());
    let auth = Authentication::flow(password_flow("password"))
        .basic()
        .with_flow(token_flow())
        .bearer();
    let response = app(ctx.clone(), auth.clone())
        .oneshot(request(Some("Bearer good")))
        .await
        .unwrap();
    assert_eq!(text(response).await, "Hello alice");
    let response = app(ctx, auth)
        .oneshot(request(Some(&basic("user", "password"))))
        .await
        .unwrap();
    assert_eq!(text(response).await, "Hello user");
}

// --- H9: access denied ---------------------------------------------------------------

/// Only `admin` may get quotes.
#[derive(Default)]
struct AdminQuotes;

#[handler]
impl AdminQuotes {
    #[handles]
    #[filter(instance = Required::principals([User::new("admin")]))]
    fn quote(get: &GetQuote) -> StockQuote {
        StockQuote {
            symbol: get.symbol.clone(),
            value: 1,
        }
    }
}

fn server() -> (Context, Router) {
    let ctx = Setup::new()
        .install(common::feature())
        .install(password::Feature)
        .handler::<AdminQuotes>()
        .build();
    let flow = Flow(vec![ModuleEntry::new(password::MODULE).option(
        "credentials",
        json!({ "admin": "secret", "user": "password" }),
    )]);
    let router = miruken_http::router(ctx.clone())
        .layer(Authentication::flow(flow).basic())
        .layer(request_scope(ctx.clone()));
    (ctx, router)
}

async fn post_quote(authorization: Option<&str>) -> Response {
    let (ctx, router) = server();
    let message = Message::new(GetQuote {
        symbol: "MSFT".into(),
    });
    let body = Json::new(&ctx).encode_message(&message).await.unwrap();
    let mut builder = Request::post("/process").header("content-type", "application/json");
    if let Some(value) = authorization {
        builder = builder.header(AUTHORIZATION, value);
    }
    router
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn access_denied_to_an_anonymous_subject_is_401() {
    let response = post_quote(None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(text(response).await.contains("access denied"));
}

#[tokio::test]
async fn access_denied_to_an_authenticated_subject_is_403() {
    let response = post_quote(Some(&basic("user", "password"))).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn access_granted_is_200() {
    let response = post_quote(Some(&basic("admin", "secret"))).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn access_denied_without_a_subject_is_401() {
    // No authentication layer, so no subject: the mapper still answers 401.
    let ctx = Setup::new().install(common::feature()).build();
    let error = Error::AccessDenied { action: "x".into() };
    let code = ctx
        .map_to::<u16>(&error, miruken_http::STATUS_CODE)
        .await
        .unwrap();
    assert_eq!(code, 401);
}

/// The client's `BasicAuth` policy against the authenticating server, end to end.
#[tokio::test(flavor = "multi_thread")]
async fn a_basic_auth_client_is_authorized() {
    let (_, router) = server();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let client = Setup::new().install(common::feature()).build();
    client.store(HttpOptions::new().policy(BasicAuth::new("admin", "secret")));
    let routed = Routed::new(
        GetQuote {
            symbol: "MSFT".into(),
        },
        url,
    );
    let quote = client.send_routed(&routed).await.unwrap().await.unwrap();
    assert_eq!(quote.get::<StockQuote>().unwrap().value, 1);
}

// --- flows from the configuration (Go's `WithFlowAlias`) --------------------------------

fn configured(value: serde_json::Value) -> Context {
    Setup::new()
        .install(password::Feature)
        .install(config::Feature::new(config::ValueProvider(value)))
        .build()
}

#[tokio::test]
async fn a_flow_alias_is_loaded_from_the_configuration() {
    let ctx = configured(json!({
        "login": {
            "flow1": [{
                "module": password::MODULE,
                "options": { "credentials": { "user": "password" } },
            }],
        },
    }));
    let auth = Authentication::flow_alias("login.flow1").basic().required();
    let app = app(ctx, auth);
    let call = |authorization: Option<String>| {
        let app = app.clone();
        async move {
            let request = request(authorization.as_deref());
            app.oneshot(request).await.unwrap()
        }
    };
    let response = call(Some(basic("user", "password"))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(text(response).await, "Hello user");
    for denied in [None, Some(basic("user", "wrong"))] {
        assert_eq!(call(denied).await.status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn aliases_and_flows_are_tried_in_order() {
    let ctx = configured(json!({
        "other": [{
            "module": password::MODULE,
            "options": { "credentials": { "ann": "secret" } },
        }],
    }));
    let auth = Authentication::flow(password_flow("password"))
        .basic()
        .with_flow_alias("other")
        .basic();
    let app = app(ctx, auth);
    for (user, password) in [("user", "password"), ("ann", "secret")] {
        let request = request(Some(&basic(user, password)));
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(text(response).await, format!("Hello {user}"));
    }
}

#[tokio::test]
async fn a_missing_configured_flow_is_500() {
    // No such flow, and no configuration at all.
    for ctx in [configured(json!({})), setup()] {
        let app = app(ctx, Authentication::flow_alias("login.flow1").basic());
        let request = request(Some(&basic("user", "password")));
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(challenge(&response).is_empty());
        assert_eq!(text(response).await, "");
    }
}

#[test]
#[should_panic(expected = "flow alias cannot be empty")]
fn an_empty_flow_alias_panics() {
    let _ = Authentication::flow_alias("");
}
