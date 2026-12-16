//! W1: `serve` and `Server`: a round trip, the timeouts and stopping.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::routing::{get, post};
use axum::Router;
use miruken::api::Routed;
use miruken::{Context, Setup};
use miruken_http::{app, serve, Server, ServerConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

mod common;

use common::{GetQuote, StockQuote};

const SHORT: Duration = Duration::from_millis(100);

fn config() -> ServerConfig {
    ServerConfig::new().addr("127.0.0.1:0")
}

async fn start(
    app: Router,
    config: ServerConfig,
) -> (SocketAddr, JoinHandle<Result<(), miruken::Error>>) {
    let server = Server::bind(app, config).await.unwrap();
    let addr = server.local_addr();
    (addr, tokio::spawn(server.run()))
}

/// Everything the server answers to `request` until it closes the connection, and how
/// long that took.
async fn exchange(addr: SocketAddr, request: &str) -> (String, Duration) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let start = Instant::now();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let reading = stream.read_to_end(&mut response);
    let read = tokio::time::timeout(Duration::from_secs(10), reading).await;
    // A reset is a close too.
    let _ = read.expect("the connection stays open");
    (String::from_utf8(response).unwrap(), start.elapsed())
}

const GET: &str = "GET / HTTP/1.1\r\nhost: test\r\n\r\n";

fn hello() -> Router {
    Router::new().route("/", get(|| async { "hello" }))
}

#[test]
fn the_defaults_are_gos() {
    let config = ServerConfig::default();
    assert_eq!(config.addr, "0.0.0.0:8080");
    assert_eq!(config.read_timeout, Some(Duration::from_secs(1)));
    assert_eq!(config.read_header_timeout, Some(Duration::from_secs(1)));
    assert_eq!(config.write_timeout, Some(Duration::from_secs(2)));
    assert_eq!(config.idle_timeout, Some(Duration::from_secs(30)));
    assert_eq!(config.write_timeout(None).write_timeout, None);
}

async fn quote(client: &Context, addr: SocketAddr) -> Result<u32, miruken::Error> {
    let get = GetQuote {
        symbol: "MSFT".into(),
    };
    let routed = Routed::new(get, format!("http://{addr}"));
    let quote = client.send_routed(&routed).await?.await?;
    Ok(quote.get::<StockQuote>().unwrap().value)
}

#[tokio::test]
async fn serves_messages_until_the_context_ends() {
    let (ctx, _) = common::server_context();
    let app = app(&ctx).await.unwrap().merge(hello_at("/hello"));
    let server = Server::bind(app, config()).await.unwrap().until_ended(&ctx);
    let addr = server.local_addr();
    let running = tokio::spawn(server.run());

    let client = Setup::new().install(common::feature()).build();
    assert_eq!(quote(&client, addr).await.unwrap(), 40);
    let text = reqwest::get(format!("http://{addr}/hello")).await.unwrap();
    assert_eq!(text.text().await.unwrap(), "hello");

    ctx.end();
    running.await.unwrap().unwrap();
    assert!(quote(&client, addr).await.is_err());
}

fn hello_at(path: &str) -> Router {
    Router::new().route(path, get(|| async { "hello" }))
}

#[tokio::test]
async fn serve_binds_builds_and_runs() {
    // `serve` doesn't tell its port, so pick a free one.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = free.local_addr().unwrap();
    drop(free);
    let (ctx, _) = common::server_context();
    let running = tokio::spawn(serve(ctx.clone(), config().addr(addr.to_string())));
    let client = Setup::new().install(common::feature()).build();
    let mut answer = quote(&client, addr).await;
    for _ in 0..100 {
        if answer.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        answer = quote(&client, addr).await;
    }
    assert_eq!(answer.unwrap(), 40);
    ctx.end();
    running.await.unwrap().unwrap();
}

#[tokio::test]
async fn an_address_in_use_is_an_error() {
    let (addr, running) = start(hello(), config()).await;
    let (ctx, _) = common::server_context();
    let error = serve(ctx, config().addr(addr.to_string()))
        .await
        .unwrap_err();
    assert!(matches!(error, miruken::Error::Failed(_)), "{error}");
    running.abort();
}

#[tokio::test]
async fn stopping_lets_requests_finish() {
    let (entered, stop) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let signal = entered.clone();
    let slow = move || async move {
        signal.notify_one();
        tokio::time::sleep(SHORT).await;
        "done"
    };
    let stopped = stop.clone();
    let server = Server::bind(Router::new().route("/", get(slow)), config())
        .await
        .unwrap()
        .until(async move { stopped.notified().await });
    let addr = server.local_addr();
    let running = tokio::spawn(server.run());

    let request = tokio::spawn(async move { exchange(addr, GET).await });
    entered.notified().await;
    stop.notify_one();
    running.await.unwrap().unwrap();
    assert!(request.await.unwrap().0.ends_with("done"));
    assert!(TcpStream::connect(addr).await.is_err());
}

#[tokio::test]
async fn slow_headers_close_the_connection() {
    let (addr, _running) = start(hello(), config().read_header_timeout(SHORT)).await;
    let (response, elapsed) = exchange(addr, "GET / HTTP/1.1\r\nhost:").await;
    assert_eq!(response, "");
    assert!(elapsed >= SHORT, "{elapsed:?}");
    // A connection that sends nothing, too.
    assert_eq!(exchange(addr, "").await.0, "");
}

#[tokio::test]
async fn a_slow_body_fails_the_request() {
    let echo = Router::new().route("/", post(|body: String| async { body }));
    let (addr, _running) = start(echo, config().read_timeout(SHORT)).await;
    let head = "POST / HTTP/1.1\r\nhost: test\r\nconnection: close\r\ncontent-length: 4\r\n\r\n";
    let (response, _) = exchange(addr, &format!("{head}ab")).await;
    assert!(response.starts_with("HTTP/1.1 400"), "{response}");
    let (response, _) = exchange(addr, &format!("{head}abcd")).await;
    assert!(response.ends_with("\r\n\r\nabcd"), "{response}");
}

#[tokio::test]
async fn a_slow_handler_is_503() {
    let slow = Router::new().route("/", get(std::future::pending::<()>));
    let config = config().write_timeout(SHORT).idle_timeout(SHORT);
    let (addr, _running) = start(slow, config).await;
    let (response, elapsed) = exchange(addr, GET).await;
    assert!(response.starts_with("HTTP/1.1 503"), "{response}");
    assert!(elapsed >= SHORT, "{elapsed:?}");
}

#[tokio::test]
async fn a_client_that_does_not_read_is_dropped() {
    let finished = Arc::new(Notify::new());
    struct NotifyDrop(Arc<Notify>);
    impl Drop for NotifyDrop {
        fn drop(&mut self) {
            self.0.notify_one();
        }
    }
    let guard = finished.clone();
    // More than the socket buffers hold, in chunks.
    let large = move || async move {
        let guard = NotifyDrop(guard);
        axum::body::Body::from_stream(futures::stream::iter(0..4096).map(move |_| {
            let _ = &guard;
            Ok::<_, std::io::Error>(vec![0u8; 64 * 1024])
        }))
    };
    use futures::StreamExt;
    let app = Router::new().route("/", get(large));
    let (addr, _running) = start(app, config().write_timeout(SHORT)).await;
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(GET.as_bytes()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), finished.notified())
        .await
        .expect("the connection is still being written");
}

#[tokio::test]
async fn an_idle_connection_is_closed_and_a_busy_one_kept() {
    // Headers may take less time than the connection may be idle.
    let config = config()
        .read_header_timeout(Duration::from_millis(50))
        .idle_timeout(Duration::from_millis(400));
    let (addr, _running) = start(hello(), config).await;
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let mut buffer = [0u8; 1024];
    for _ in 0..3 {
        stream.write_all(GET.as_bytes()).await.unwrap();
        let read = stream.read(&mut buffer).await.unwrap();
        assert!(buffer[..read].ends_with(b"hello"));
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let start = Instant::now();
    let closed = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buffer)).await;
    assert_eq!(closed.unwrap().unwrap_or(0), 0);
    assert!(start.elapsed() >= Duration::from_millis(100));
}

#[tokio::test]
async fn headers_over_the_limit_are_431() {
    let (addr, _running) = start(hello(), config().max_header_bytes(1024)).await;
    let request = |length: usize| {
        let padding = "x".repeat(length);
        format!("GET / HTTP/1.1\r\nhost: test\r\nconnection: close\r\nx-long: {padding}\r\n\r\n")
    };
    let (response, _) = exchange(addr, &request(500)).await;
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let (response, _) = exchange(addr, &request(2000)).await;
    assert!(response.starts_with("HTTP/1.1 431"), "{response}");
}

#[cfg(feature = "security")]
#[tokio::test]
async fn app_uses_the_installed_authentication() {
    use axum::http::{Request, StatusCode};
    use miruken::security::login::{Flow, ModuleEntry};
    use miruken::security::password;
    use miruken_http::auth::Authentication;
    use tower::ServiceExt;

    let flow = Flow(vec![ModuleEntry::new(password::MODULE)
        .option("credentials", serde_json::json!({ "user": "password" }))]);
    let ctx = Setup::new()
        .install(common::feature())
        .install(password::Feature)
        .install(Authentication::flow(flow).basic().required())
        .handler::<common::StockHandler>()
        .build();
    let app = app(&ctx).await.unwrap();
    let request = |credentials: Option<&str>| {
        let mut request = Request::post("/process").header("content-type", "application/json");
        if let Some(credentials) = credentials {
            request = request.header("authorization", format!("Basic {credentials}"));
        }
        let body = r#"{"payload":{"@type":"test.GetQuote","Symbol":"MSFT"}}"#;
        request.body(axum::body::Body::from(body)).unwrap()
    };
    let response = app.clone().oneshot(request(None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    // user:password
    let response = app
        .oneshot(request(Some("dXNlcjpwYXNzd29yZA==")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[cfg(feature = "security")]
#[tokio::test]
async fn authentication_is_middleware_too() {
    use axum::extract::Request;
    use miruken::security::login::{Flow, ModuleEntry};
    use miruken::security::{password, Subject};
    use miruken::Composer;
    use miruken_http::auth::Authentication;
    use miruken_http::{use_, Pipeline};
    use tower::ServiceExt;

    async fn whoami(_: Request, composer: Composer) -> String {
        let subject = composer.require::<Subject>().await.unwrap();
        subject.authenticated().to_string()
    }
    let flow = Flow(vec![ModuleEntry::new(password::MODULE)
        .option("credentials", serde_json::json!({ "user": "password" }))]);
    let ctx = Setup::new().install(password::Feature).build();
    let service = use_(
        ctx,
        whoami,
        Pipeline::new().with(Authentication::flow(flow).basic()),
    );
    for (authorization, expected) in [("Basic dXNlcjpwYXNzd29yZA==", "true"), ("Other x", "false")]
    {
        let request = Request::get("/")
            .header("authorization", authorization)
            .body(axum::body::Body::empty())
            .unwrap();
        let response = service.clone().oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 100)
            .await
            .unwrap();
        assert_eq!(body, expected);
    }
}
