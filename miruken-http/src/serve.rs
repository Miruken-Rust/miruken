//! Serving (Go's `httpsrv.ListenAndServe` and `httpsrv.Config`): [`serve`] answers
//! messages for a context, and a [`Server`] serves any axum router, with the timeouts of
//! Go's `http.Server`, which `axum::serve` doesn't have.
//!
//! ```no_run
//! use miruken_http::{serve, ServerConfig};
//!
//! # async fn run(ctx: miruken::Context) -> Result<(), miruken::Error> {
//! serve(ctx, ServerConfig::new().addr("127.0.0.1:8080")).await
//! # }
//! ```
//!
//! [`app`] builds the router [`serve`] uses, to add an application's own routes to:
//!
//! ```no_run
//! # use axum::{routing::get, Router};
//! # use miruken_http::{app, Server, ServerConfig};
//! # async fn run(ctx: miruken::Context) -> Result<(), miruken::Error> {
//! let app = app(&ctx).await?.route("/health", get(|| async { "ok" }));
//! let server = Server::bind(app, ServerConfig::new()).await?.until_ended(&ctx);
//! println!("listening on {}", server.local_addr());
//! server.run().await
//! # }
//! ```

use std::fmt;
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{ready, Context as TaskContext, Poll};
use std::time::Duration;

use axum::body::{Body, BodyDataStream};
use axum::extract::{ConnectInfo, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use futures::future::BoxFuture;
use futures::{FutureExt, StreamExt};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use miruken::{Context, Error};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::{sleep_until, timeout_at, Instant, Sleep};
use tower_service::Service;

use crate::scope::request_scope;

/// How a [`Server`] listens and how long it waits (Go's `httpsrv.Config`). The default
/// timeouts are Go's, which suit short requests: raise
/// [`write_timeout`](ServerConfig::write_timeout) for handlers that take longer than two
/// seconds. `None` waits forever.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct ServerConfig {
    /// The address to listen on (default `0.0.0.0:8080`); port 0 picks a free one.
    pub addr: String,
    /// How long a request may take to arrive, headers and body (default 1 second).
    pub read_timeout: Option<Duration>,
    /// How long the headers may take to arrive (default 1 second).
    pub read_header_timeout: Option<Duration>,
    /// How long handling a request and writing its response may take, once its headers
    /// have arrived (default 2 seconds).
    pub write_timeout: Option<Duration>,
    /// How long a kept-alive connection may wait for its next request (default 30
    /// seconds).
    pub idle_timeout: Option<Duration>,
    /// How long the request line and headers may be; longer ones are answered 431
    /// (default 8 KiB).
    pub max_header_bytes: usize,
}

impl ServerConfig {
    pub fn new() -> Self {
        ServerConfig {
            addr: "0.0.0.0:8080".into(),
            read_timeout: Some(Duration::from_secs(1)),
            read_header_timeout: Some(Duration::from_secs(1)),
            write_timeout: Some(Duration::from_secs(2)),
            idle_timeout: Some(Duration::from_secs(30)),
            max_header_bytes: 8 * 1024,
        }
    }

    pub fn addr(mut self, addr: impl Into<String>) -> Self {
        self.addr = addr.into();
        self
    }

    pub fn read_timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.read_timeout = timeout.into();
        self
    }

    pub fn read_header_timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.read_header_timeout = timeout.into();
        self
    }

    pub fn write_timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.write_timeout = timeout.into();
        self
    }

    pub fn idle_timeout(mut self, timeout: impl Into<Option<Duration>>) -> Self {
        self.idle_timeout = timeout.into();
        self
    }

    pub fn max_header_bytes(mut self, bytes: usize) -> Self {
        self.max_header_bytes = bytes;
        self
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self::new()
    }
}

/// The router [`serve`] serves: [`router`](crate::server::router) in a
/// [`request_scope`], behind the `Authentication` installed in `ctx` as a feature, if any
/// (`security` feature).
///
/// Routes added to it are outside both: give them their own
/// [`request_scope`] layer if they need a context.
///
/// # Errors
///
/// When the `Authentication` can't be resolved.
pub async fn app(ctx: &Context) -> Result<Router, Error> {
    let router = crate::server::router(ctx.clone());
    #[cfg(feature = "security")]
    let router = match ctx.resolve::<crate::auth::Authentication>().await? {
        Some(auth) => router.layer((*auth).clone()),
        None => router,
    };
    Ok(router.layer(request_scope(ctx.clone())))
}

/// Serves the messages of `ctx` over http until it ends (Go's
/// `httpsrv.ListenAndServe(httpsrv.Api(ctx), config)`): [`app`] in a [`Server`].
///
/// # Errors
///
/// When the [`app`] can't be built or the address can't be bound.
pub async fn serve(ctx: Context, config: ServerConfig) -> Result<(), Error> {
    let app = app(&ctx).await?;
    let server = Server::bind(app, config).await?.until_ended(&ctx);
    // The server is what keeps the context alive, through the router.
    drop(ctx);
    server.run().await
}

/// An http/1.1 server bound to its address (Go's `httpsrv.New`).
#[must_use = "a server does nothing until `run`"]
pub struct Server {
    listener: TcpListener,
    addr: SocketAddr,
    app: Router,
    config: ServerConfig,
    shutdown: BoxFuture<'static, ()>,
}

impl Server {
    /// Binds [`ServerConfig::addr`] to serve `app`.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] holding the `io::Error` when the address can't be bound.
    pub async fn bind(app: Router, config: ServerConfig) -> Result<Self, Error> {
        let listener = TcpListener::bind(&config.addr)
            .await
            .map_err(Error::failed)?;
        let addr = listener.local_addr().map_err(Error::failed)?;
        Ok(Server {
            listener,
            addr,
            app,
            config,
            shutdown: Box::pin(std::future::pending()),
        })
    }

    /// The address it listens on, with the port the system picked for port 0.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops once `shutdown` completes: no new connections or requests, while those being
    /// handled finish.
    pub fn until(mut self, shutdown: impl Future<Output = ()> + Send + 'static) -> Self {
        let before = self.shutdown;
        self.shutdown = Box::pin(futures::future::select(before, Box::pin(shutdown)).map(|_| ()));
        self
    }

    /// Stops [when](Self::until) `ctx` starts ending.
    pub fn until_ended(self, ctx: &Context) -> Self {
        let (ending, mut ended) = watch::channel(ctx.is_ended());
        ctx.on_ending(move |_, _| {
            ending.send_replace(true);
        })
        .detach();
        self.until(async move {
            // An error is the context, with its observer, being dropped.
            let _ = ended.wait_for(|ended| *ended).await;
        })
    }

    /// Accepts connections until told to stop, then returns once they are done.
    ///
    /// # Errors
    ///
    /// None at present: a connection that fails only ends itself.
    pub async fn run(self) -> Result<(), Error> {
        let Server {
            listener,
            app,
            config,
            mut shutdown,
            ..
        } = self;
        let (stop, stopping) = watch::channel(false);
        // Every connection holds a receiver, so `closed` waits for them.
        loop {
            let accepted = tokio::select! {
                () = &mut shutdown => break,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((stream, peer)) => {
                    let connection =
                        connection(stream, peer, app.clone(), config.clone(), stopping.clone());
                    tokio::spawn(connection);
                }
                // Such as too many open files: let some close.
                Err(error) => {
                    #[cfg(feature = "tracing")]
                    tracing::error!(%error, "unable to accept a connection");
                    let _ = error;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
        drop(listener);
        drop(stopping);
        stop.send_replace(true);
        stop.closed().await;
        Ok(())
    }
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("addr", &self.addr)
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

async fn connection(
    stream: TcpStream,
    peer: SocketAddr,
    app: Router,
    config: ServerConfig,
    mut stopping: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let max_header_bytes = config.max_header_bytes;
    let timing = Arc::new(Timing::new(config));
    let io = TokioIo::new(TimedStream {
        stream,
        timing: timing.clone(),
        read_sleep: None,
        write_sleep: None,
    });
    let service = service_fn(move |request| {
        handle(app.clone(), timing.clone(), peer, request).map(Ok::<_, std::convert::Infallible>)
    });
    let connection = http1::Builder::new()
        // `TimedStream` has the timeouts.
        .header_read_timeout(None)
        .max_header_size(max_header_bytes)
        .serve_connection(io, service)
        .with_upgrades();
    let mut connection = std::pin::pin!(connection);
    let stop = async {
        let _ = stopping.wait_for(|stopping| *stopping).await;
    };
    // A connection's failure (a timeout, the client leaving) concerns only itself.
    let _ = tokio::select! {
        result = connection.as_mut() => result,
        () = stop => {
            connection.as_mut().graceful_shutdown();
            connection.await
        }
    };
}

/// Handles one request within its read and write timeouts.
async fn handle(
    mut app: Router,
    timing: Arc<Timing>,
    peer: SocketAddr,
    request: Request<Incoming>,
) -> Response {
    let (read, write) = timing.begin();
    let (mut parts, body) = request.into_parts();
    parts.extensions.insert(ConnectInfo(peer));
    let body = match read {
        Some(deadline) => body_until(Body::new(body), deadline),
        None => Body::new(body),
    };
    let response = app.call(Request::from_parts(parts, body));
    let response = match write {
        None => response.await,
        Some(deadline) => match timeout_at(deadline, response).await {
            Ok(response) => response,
            Err(_) => {
                timing.extend_write();
                Ok((StatusCode::SERVICE_UNAVAILABLE, "503 request timed out").into_response())
            }
        },
    };
    let response = match response {
        Ok(response) => response,
        Err(never) => match never {},
    };
    if response.status() == StatusCode::SWITCHING_PROTOCOLS {
        // The connection is no longer http (a websocket, say): it has no deadlines.
        timing.state().write = None;
        return response;
    }
    // The connection is idle once hyper is done with the body.
    let done = Done(timing);
    response.map(|body| Body::new(Finish { body, _done: done }))
}

/// `body`, failing once `deadline` passes before its end.
fn body_until(body: Body, deadline: Instant) -> Body {
    use hyper::body::Body as _;
    if body.is_end_stream() {
        return body;
    }
    let data: Option<BodyDataStream> = Some(body.into_data_stream());
    Body::from_stream(futures::stream::unfold(data, move |data| async move {
        let mut data = data?;
        match timeout_at(deadline, data.next()).await {
            Ok(item) => item.map(|item| (item, Some(data))),
            Err(_) => Some((Err(axum::Error::new(timed_out("reading the body"))), None)),
        }
    }))
}

fn timed_out(doing: &str) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, format!("timed out {doing}"))
}

/// What a connection is doing, with the deadlines that follow from it.
struct Timing {
    config: ServerConfig,
    state: Mutex<State>,
}

#[derive(Clone, Copy)]
struct State {
    phase: Phase,
    /// When the current phase started, or for `Handling`, when its request did.
    since: Instant,
    /// The deadline of the response being written.
    write: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Reading the headers of a request.
    Headers,
    /// A handler runs and its response is written. Its body reads have their own
    /// deadline ([`body_until`]).
    Handling,
    /// Waiting for the first byte of the next request.
    Idle,
}

impl Timing {
    fn new(config: ServerConfig) -> Self {
        Timing {
            config,
            state: Mutex::new(State {
                phase: Phase::Headers,
                since: Instant::now(),
                write: None,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The headers of a request were read: the deadlines of its body and its response.
    fn begin(&self) -> (Option<Instant>, Option<Instant>) {
        let mut state = self.state();
        let now = Instant::now();
        // A pipelined request was read with the one before it.
        let started = match state.phase {
            Phase::Headers => state.since,
            _ => now,
        };
        state.phase = Phase::Handling;
        state.write = self.config.write_timeout.map(|timeout| now + timeout);
        let read = self.config.read_timeout.map(|timeout| started + timeout);
        (read, state.write)
    }

    /// Time to write that the request took too long.
    fn extend_write(&self) {
        self.state().write = self.config.write_timeout.map(|t| Instant::now() + t);
    }

    fn idle(&self) {
        let mut state = self.state();
        state.phase = Phase::Idle;
        state.since = Instant::now();
    }

    fn received(&self) {
        let mut state = self.state();
        if state.phase == Phase::Idle {
            state.phase = Phase::Headers;
            state.since = Instant::now();
        }
    }

    fn read_deadline(&self) -> Option<Instant> {
        let state = self.state();
        let timeout = match state.phase {
            Phase::Headers => match (self.config.read_header_timeout, self.config.read_timeout) {
                (Some(header), Some(read)) => Some(header.min(read)),
                (header, read) => header.or(read),
            },
            Phase::Handling => None,
            Phase::Idle => self.config.idle_timeout,
        };
        timeout.map(|timeout| state.since + timeout)
    }
}

/// Marks the connection idle when dropped.
struct Done(Arc<Timing>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.idle();
    }
}

/// A response body that tells when it was sent or given up.
struct Finish {
    body: Body,
    _done: Done,
}

impl hyper::body::Body for Finish {
    type Data = axum::body::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

/// A connection whose reads and writes fail past their deadline, as with Go's
/// `SetReadDeadline` and `SetWriteDeadline`.
struct TimedStream {
    stream: TcpStream,
    timing: Arc<Timing>,
    read_sleep: Option<Pin<Box<Sleep>>>,
    write_sleep: Option<Pin<Box<Sleep>>>,
}

/// Ready once `deadline` has passed; else wakes the task when it does.
fn poll_deadline(
    sleep: &mut Option<Pin<Box<Sleep>>>,
    cx: &mut TaskContext<'_>,
    deadline: Option<Instant>,
) -> Poll<()> {
    let Some(deadline) = deadline else {
        return Poll::Pending;
    };
    let sleep = sleep.get_or_insert_with(|| Box::pin(sleep_until(deadline)));
    if sleep.deadline() != deadline {
        sleep.as_mut().reset(deadline);
    }
    sleep.as_mut().poll(cx)
}

impl TimedStream {
    fn poll_write_deadline<T>(
        &mut self,
        cx: &mut TaskContext<'_>,
        written: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if written.is_ready() {
            return written;
        }
        let deadline = self.timing.state().write;
        ready!(poll_deadline(&mut self.write_sleep, cx, deadline));
        Poll::Ready(Err(timed_out("writing the response")))
    }
}

impl AsyncRead for TimedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        if let Poll::Ready(read) = Pin::new(&mut self.stream).poll_read(cx, buf) {
            if buf.filled().len() > before {
                self.timing.received();
            }
            return Poll::Ready(read);
        }
        let deadline = self.timing.read_deadline();
        ready!(poll_deadline(&mut self.read_sleep, cx, deadline));
        Poll::Ready(Err(timed_out("waiting for a request")))
    }
}

impl AsyncWrite for TimedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.poll_write_deadline(cx, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.poll_write_deadline(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
