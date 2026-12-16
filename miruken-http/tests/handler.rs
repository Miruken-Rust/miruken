//! W2: http handlers and middleware resolved through miruken. Ports miruken-go
//! `api/http/httpsrv/test/handler_test.go` and `pipeline_test.go`.
//!
//! Go's loggers are a `Log` the tests can read. "Dynamic Context" and "Dynamic" (a type
//! with any method taking `http` arguments and dependencies, found by reflection) are
//! dependencies resolved from the composer here.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Query, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use miruken::{handler, Composer, Context, Setup};
use miruken_http::handler::{middleware, use_, HttpHandler, HttpMiddleware, Next, Pipeline};
use miruken_http::{request_scope, Inject, RequestContext};
use serde::Deserialize;
use tower::ServiceExt;

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Log {
    fn info(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

fn setup() -> Setup {
    Setup::new().with(Log::default())
}

async fn read(response: Response) -> (StatusCode, HeaderMap, String) {
    let (parts, body) = response.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let body = String::from_utf8(body.to_vec()).unwrap();
    (parts.status, parts.headers, body)
}

async fn call<S>(service: S, uri: &str) -> (StatusCode, HeaderMap, String)
where
    S: tower::Service<Request, Response = Response, Error = std::convert::Infallible>,
{
    let request = Request::get(uri).body(Body::empty()).unwrap();
    read(service.oneshot(request).await.unwrap()).await
}

fn query(request: &Request, name: &str) -> String {
    let query: Query<std::collections::HashMap<String, String>> =
        Query::try_from_uri(request.uri()).unwrap();
    query.get(name).cloned().unwrap_or_default()
}

// ==================================================================== handlers

#[derive(Default)]
struct SayHello;

#[handler]
impl SayHello {}

impl HttpHandler for SayHello {
    async fn serve(&self, request: Request, _: &Composer) -> Response {
        format!("Hello {}", query(&request, "name")).into_response()
    }
}

#[derive(Clone, Copy, Default)]
enum WeatherUnit {
    #[default]
    Fahrenheit,
    Celsius,
}

impl WeatherUnit {
    fn convert(self, f: f64) -> f64 {
        match self {
            WeatherUnit::Fahrenheit => f,
            WeatherUnit::Celsius => (f - 32.0) * 5.0 / 9.0,
        }
    }

    fn abbrev(self) -> &'static str {
        match self {
            WeatherUnit::Fahrenheit => "F",
            WeatherUnit::Celsius => "C",
        }
    }
}

struct GetWeather(WeatherUnit);

#[handler]
impl GetWeather {
    #[constructor]
    fn new(unit: Option<Arc<WeatherUnit>>) -> Self {
        GetWeather(unit.map(|u| *u).unwrap_or_default())
    }
}

impl HttpHandler for GetWeather {
    async fn serve(&self, request: Request, _: &Composer) -> Response {
        let (city, f) = match query(&request, "zip").as_str() {
            "75032" => ("Health TX", 76.0),
            "11580" => ("Valley Stream NY", 44.0),
            zip => return format!("Unknown weather for {zip}").into_response(),
        };
        let (degrees, unit) = (self.0.convert(f), self.0.abbrev());
        format!("The weather in {city} is {degrees:.1}°{unit}").into_response()
    }
}

#[derive(Default)]
struct Fibonacci;

#[handler]
impl Fibonacci {}

impl HttpHandler for Fibonacci {
    async fn serve(&self, request: Request, composer: &Composer) -> Response {
        fn fibonacci(n: u32) -> u32 {
            match n {
                0 | 1 => n,
                n => fibonacci(n - 1) + fibonacci(n - 2),
            }
        }
        let Ok(n) = query(&request, "n").parse() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let value = fibonacci(n);
        let log = composer.require::<Log>().await.unwrap();
        log.info(format!("Fibonacci {n} {value}"));
        format!("Fibonacci({n}) = {value}").into_response()
    }
}

async fn hello(_: Request, _: Composer) -> &'static str {
    "Hello World"
}

/// Go's "Function" and "Context": a handler that knows nothing of miruken.
#[tokio::test]
async fn a_plain_handler() {
    let plain = Router::new().route("/", get(|| async { "Hello World" }));
    let service = use_(setup().build(), plain, Pipeline::new());
    let (status, _, body) = call(service, "/").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "Hello World"));
}

/// Go's "Extended Function" and "Extended Context".
#[tokio::test]
async fn a_function_with_the_composer() {
    async fn log(_: Request, composer: Composer) -> Response {
        composer.require::<Log>().await.unwrap().info("called");
        "Hello World".into_response()
    }
    let ctx = setup().build();
    let (status, _, body) = call(use_(ctx.clone(), log, Pipeline::new()), "/").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "Hello World"));
    assert_eq!(ctx.require::<Log>().await.unwrap().lines(), ["called"]);
}

/// Go's "Function Dependencies".
#[tokio::test]
async fn an_axum_handler_with_dependencies() {
    async fn hello(
        Inject(log): Inject<Arc<Log>>,
        Inject(missing): Inject<Option<Arc<WeatherUnit>>>,
        Inject(composer): Inject<Composer>,
    ) -> &'static str {
        assert!(missing.is_none());
        assert!(composer.resolve::<Log>().await.unwrap().is_some());
        log.info("Hello World");
        "Hello World"
    }
    async fn needs_more(_: Inject<Arc<WeatherUnit>>) {}

    let ctx = setup().build();
    let routes = Router::new()
        .route("/", get(hello))
        .route("/more", get(needs_more));
    let app = routes.clone().layer(request_scope(ctx.clone()));
    let (status, _, body) = call(app.clone(), "/").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "Hello World"));
    assert_eq!(ctx.require::<Log>().await.unwrap().lines(), ["Hello World"]);

    let (status, _, _) = call(app, "/more").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, _, _) = call(routes, "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "no scope");
}

/// Go's "Resolve" cases: Context, Extended Context, with Options, Dynamic Context.
#[tokio::test]
async fn resolved_handlers() {
    let ctx = setup()
        .instance(SayHello)
        .handler::<GetWeather>()
        .handler::<Fibonacci>()
        .build();
    let app = Router::new()
        .route("/hello", get(miruken_http::handler::<SayHello>()))
        .route("/f", get(miruken_http::handler::<GetWeather>()))
        .route(
            "/c",
            get(miruken_http::handler::<GetWeather>().with(WeatherUnit::Celsius)),
        )
        .route("/fib", get(miruken_http::handler::<Fibonacci>()))
        .layer(request_scope(ctx.clone()));
    for (uri, expected) in [
        ("/hello?name=Craig", "Hello Craig"),
        ("/f?zip=11580", "The weather in Valley Stream NY is 44.0°F"),
        ("/c?zip=11580", "The weather in Valley Stream NY is 6.7°C"),
        ("/c?zip=1", "Unknown weather for 1"),
        ("/fib?n=5", "Fibonacci(5) = 5"),
    ] {
        let (status, _, body) = call(app.clone(), uri).await;
        assert_eq!((status, body.as_str()), (StatusCode::OK, expected));
    }
    assert_eq!(
        ctx.require::<Log>().await.unwrap().lines(),
        ["Fibonacci 5 5"]
    );

    // The same through `use_`.
    let handler = miruken_http::handler::<SayHello>();
    let (_, _, body) = call(use_(ctx, handler, Pipeline::new()), "/?name=Tim").await;
    assert_eq!(body, "Hello Tim");
}

#[tokio::test]
async fn an_unresolved_handler_is_500() {
    let route = || Router::new().route("/", get(miruken_http::handler::<Fibonacci>()));
    let (status, _, _) = call(route().layer(request_scope(setup().build())), "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    // Nor is there anything to resolve it from without a scope.
    let (status, _, _) = call(route(), "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn a_panic_is_500() {
    async fn explode(_: Request, _: Composer) -> Response {
        panic!("boom")
    }
    let (status, _, _) = call(use_(setup().build(), explode, Pipeline::new()), "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

static CREATED: AtomicUsize = AtomicUsize::new(0);

/// Counts its instances.
struct PerRequest(usize);

#[handler(scoped)]
impl PerRequest {
    #[constructor]
    fn new() -> Self {
        PerRequest(CREATED.fetch_add(1, Ordering::SeqCst))
    }
}

impl HttpHandler for PerRequest {
    async fn serve(&self, _: Request, composer: &Composer) -> Response {
        // The request's own instance.
        let same = composer.require::<PerRequest>().await.unwrap();
        assert_eq!(same.0, self.0);
        self.0.to_string().into_response()
    }
}

#[tokio::test]
async fn lifestyles_apply_per_request() {
    let ctx = setup().handler::<PerRequest>().build();
    let app = Router::new()
        .route("/", get(miruken_http::handler::<PerRequest>()))
        .layer(request_scope(ctx));
    assert_eq!(call(app.clone(), "/").await.2, "0");
    assert_eq!(call(app, "/").await.2, "1");
}

// =================================================================== pipelines

struct Logger(Arc<Log>);

#[handler]
impl Logger {
    #[constructor]
    fn new(log: Arc<Log>) -> Self {
        Logger(log)
    }
}

impl HttpMiddleware for Logger {
    async fn call(&self, request: Request, _: &Composer, next: Next) -> Response {
        self.0
            .info(format!("{} {}", request.method(), request.uri().path()));
        next.run(request).await
    }
}

/// Go's `AddHeader`.
#[derive(Clone)]
struct AddHeader(&'static str, &'static str);

impl HttpMiddleware for AddHeader {
    async fn call(&self, request: Request, _: &Composer, next: Next) -> Response {
        let mut response = next.run(request).await;
        response
            .headers_mut()
            .append(self.0, HeaderValue::from_static(self.1));
        response
    }
}

async fn log_of(ctx: &Context) -> Vec<String> {
    ctx.require::<Log>().await.unwrap().lines()
}

/// Go's "Empty", "Middleware" and "Function".
#[tokio::test]
async fn middleware_instances_and_functions() {
    async fn add_header(request: Request, _: Composer, next: Next) -> Response {
        let mut response = next.run(request).await;
        let value = HeaderValue::from_static("World");
        response.headers_mut().insert("x-test", value);
        response
    }
    let ctx = setup().build();
    let log = Arc::new(Log::default());
    let pipeline = Pipeline::new().with(Logger(log.clone())).with(add_header);
    let (status, headers, body) = call(use_(ctx, hello, pipeline), "/a").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "Hello World"));
    assert_eq!(headers["x-test"], "World");
    assert_eq!(log.lines(), ["GET /a"]);
}

/// Go's "Resolve" cases and "Pipe".
#[tokio::test]
async fn resolved_middleware() {
    let ctx = setup().handler::<Logger>().build();
    let pipeline = Pipeline::new()
        .with(middleware::<Logger>())
        .with(AddHeader("x-test", "Goodbye"));
    let (_, headers, body) = call(use_(ctx.clone(), hello, pipeline), "/a").await;
    assert_eq!(body, "Hello World");
    assert_eq!(headers["x-test"], "Goodbye");
    assert_eq!(log_of(&ctx).await, ["GET /a"]);

    // As a layer, around an ordinary axum handler.
    let app = Router::new()
        .route("/b", get(|| async { "Hello" }))
        .layer(middleware::<Logger>());
    let (_, _, body) = call(app.clone().layer(request_scope(ctx.clone())), "/b").await;
    assert_eq!(body, "Hello");
    assert_eq!(log_of(&ctx).await, ["GET /a", "GET /b"]);

    // Not registered, and without a scope.
    let unregistered = app.clone().layer(request_scope(setup().build()));
    assert_eq!(
        call(unregistered, "/b").await.0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(call(app, "/b").await.0, StatusCode::INTERNAL_SERVER_ERROR);
}

struct Prefix(Arc<String>);

#[handler]
impl Prefix {
    #[constructor]
    fn new(prefix: Arc<String>) -> Self {
        Prefix(prefix)
    }
}

impl HttpMiddleware for Prefix {
    async fn call(&self, request: Request, _: &Composer, next: Next) -> Response {
        let (status, _, body) = read(next.run(request).await).await;
        (status, format!("{}{body}", self.0)).into_response()
    }
}

#[tokio::test]
async fn middleware_runs_in_order_and_takes_options() {
    let ctx = setup().handler::<Prefix>().build();
    let inner = Pipeline::new()
        .with(middleware::<Prefix>().with("2".to_owned()))
        .with(middleware::<Prefix>().with("3".to_owned()));
    // A pipeline is middleware too.
    let pipeline = Pipeline::new()
        .with(middleware::<Prefix>().with("1".to_owned()))
        .with(inner)
        .with(middleware::<Prefix>().with("4 ".to_owned()));
    let (_, _, body) = call(use_(ctx, hello, pipeline), "/").await;
    assert_eq!(body, "1234 Hello World");
}

#[tokio::test]
async fn middleware_can_answer_itself() {
    async fn forbid(_: Request, _: Composer, _: Next) -> StatusCode {
        StatusCode::FORBIDDEN
    }
    async fn unreachable(_: Request, _: Composer) -> Response {
        panic!("called")
    }
    let pipeline = Pipeline::new().with(forbid);
    let (status, _, _) = call(use_(setup().build(), unreachable, pipeline), "/").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

struct Tenant(&'static str);

/// Goes on with a composer that knows the tenant.
async fn tenant(request: Request, composer: Composer, next: Next) -> Response {
    next.run_with(request, composer.with(Tenant("acme"))).await
}

#[tokio::test]
async fn what_follows_sees_the_composer_middleware_goes_on_with() {
    async fn show(_: Request, composer: Composer) -> &'static str {
        composer.require::<Tenant>().await.unwrap().0
    }
    async fn forward(request: Request, _: Composer, next: Next) -> Response {
        next.run(request).await
    }
    // A handler, past middleware that changes nothing.
    let pipeline = Pipeline::new().with(tenant).with(forward);
    let (_, _, body) = call(use_(setup().build(), show, pipeline.clone()), "/").await;
    assert_eq!(body, "acme");

    // An axum handler, whose context is still the request's.
    async fn inject(
        Inject(tenant): Inject<Arc<Tenant>>,
        RequestContext(ctx): RequestContext,
    ) -> &'static str {
        assert!(ctx.resolve::<Tenant>().await.unwrap().is_none());
        tenant.0
    }
    let app = Router::new()
        .route("/", get(inject))
        .layer(pipeline)
        .layer(request_scope(setup().build()));
    assert_eq!(call(app, "/").await.2, "acme");
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, Deserialize)]
struct WhoAmI {}

#[derive(Default)]
struct Who;

#[handler]
impl Who {
    #[handles]
    fn who(_: &WhoAmI, tenant: Arc<Tenant>) -> String {
        tenant.0.into()
    }
}

#[tokio::test]
async fn messages_are_sent_through_that_composer() {
    let ctx = setup()
        .install(miruken_http::Feature::new().register::<WhoAmI>("test.WhoAmI"))
        .handler::<Who>()
        .build();
    let app = miruken_http::router(ctx.clone())
        .layer(Pipeline::new().with(tenant))
        .layer(request_scope(ctx));
    let request = Request::post("/process")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"payload":{"@type":"test.WhoAmI"}}"#))
        .unwrap();
    let (status, _, body) = read(app.oneshot(request).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("acme"), "{body}");
}
