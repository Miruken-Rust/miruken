//! H4: routing messages to a miruken http server.

use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::post;
use axum::Router;
use miruken::api::json::RemoteError;
use miruken::api::Routed;
use miruken::{Deferred, Error, Instance};
use miruken_http::client::HttpError;
use miruken_http::HttpOptions;

mod common;
use common::{GetQuote, SellStock, StockQuote, StockSold};

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn client() -> miruken::Context {
    miruken::Setup::new().install(common::feature()).build()
}

/// The response, or why it failed: outside a batch a failure is returned by
/// `send_routed` itself, inside one by the `Deferred`.
async fn send(ctx: &miruken::Context, routed: &Routed) -> Result<Instance, Error> {
    ctx.send_routed(routed).await?.await
}

fn quote(symbol: &str) -> GetQuote {
    GetQuote {
        symbol: symbol.into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_a_request() {
    let url = serve(miruken_http::router(common::server_context().0)).await;
    let response = client()
        .send_routed(&Routed::new(quote("MSFT"), url))
        .await
        .unwrap()
        .await
        .unwrap();
    assert_eq!(
        *response.get::<StockQuote>().unwrap(),
        StockQuote {
            symbol: "MSFT".into(),
            value: 40
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_a_command() {
    let url = serve(miruken_http::router(common::server_context().0)).await;
    let routed = Routed::new(
        SellStock {
            symbol: "MSFT".into(),
            shares: 2,
        },
        format!("{url}/"),
    );
    let response = client().send_routed(&routed).await.unwrap().await.unwrap();
    assert!(response.is::<()>());
    client().post(&routed).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn publish_posts_to_publish() {
    let (ctx, sold) = common::server_context();
    let url = serve(miruken_http::router(ctx)).await;
    let routed = Routed::new(
        StockSold {
            symbol: "MSFT".into(),
        },
        url,
    );
    client().publish(&routed).await.unwrap();
    assert_eq!(sold.count(), 2, "both server handlers ran");
    client().send_routed(&routed).await.unwrap().await.unwrap();
    assert_eq!(sold.count(), 3, "send reaches one handler");
}

#[tokio::test(flavor = "multi_thread")]
async fn options_change_the_paths() {
    let (ctx, sold) = common::server_context();
    let url = serve(Router::new().nest("/v1", miruken_http::router(ctx))).await;
    let client = client();
    client.store(
        HttpOptions::new()
            .process_path("v1/process")
            .publish_path("/v1/publish"),
    );
    let response = client
        .send_routed(&Routed::new(quote("AAPL"), url.clone()))
        .await
        .unwrap()
        .await
        .unwrap();
    assert_eq!(response.get::<StockQuote>().unwrap().value, 40);
    let sold_msg = StockSold {
        symbol: "AAPL".into(),
    };
    client.publish(&Routed::new(sold_msg, url)).await.unwrap();
    assert_eq!(sold.count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn validation_errors_come_back_as_validation() {
    let url = serve(miruken_http::router(common::server_context().0)).await;
    let err = send(&client(), &Routed::new(quote(""), url))
        .await
        .unwrap_err();
    let Error::Validation(outcome) = err else {
        panic!("expected a validation error, got {err:?}");
    };
    assert_eq!(outcome.field_errors("Symbol"), vec!["Symbol is required"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_come_back_as_remote_errors() {
    let url = serve(miruken_http::router(common::server_context().0)).await;
    let client = client();
    for (message, expected) in [
        (
            Routed::new(quote("EX"), url.clone()),
            "stock exchange is down",
        ),
        (
            Routed::new(common::Unhandled { id: 1 }, url),
            "callback not handled",
        ),
    ] {
        let err = send(&client, &message).await.unwrap_err();
        let Error::Failed(cause) = &err else {
            panic!("expected a remote error, got {err:?}");
        };
        let remote = cause.downcast_ref::<RemoteError>().unwrap();
        assert!(remote.message.contains(expected), "{remote}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unsupported_media_type_is_not_handled() {
    let url = serve(Router::new().route(
        "/process",
        post(|| async { StatusCode::UNSUPPORTED_MEDIA_TYPE }),
    ))
    .await;
    let err = send(&client(), &Routed::new(quote("MSFT"), url))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotHandled { .. }), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn other_failures_are_http_errors() {
    let url = serve(Router::new().route(
        "/process",
        post(|| async { (StatusCode::BAD_GATEWAY, "upstream is down") }),
    ))
    .await;
    let err = send(&client(), &Routed::new(quote("MSFT"), url))
        .await
        .unwrap_err();
    let Error::Failed(cause) = &err else {
        panic!("expected an http error, got {err:?}");
    };
    assert_eq!(
        *cause.downcast_ref::<HttpError>().unwrap(),
        HttpError {
            status: 502,
            body: "upstream is down".into()
        }
    );
    assert_eq!(err.to_string(), "http 502 Bad Gateway: upstream is down");
}

#[tokio::test(flavor = "multi_thread")]
async fn timeouts_and_unreachable_servers_fail() {
    let url = serve(Router::new().route(
        "/process",
        post(|| async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            "{}"
        }),
    ))
    .await;
    let client = client();
    client.store(HttpOptions::new().timeout(Duration::from_millis(50)));
    let err = send(&client, &Routed::new(quote("MSFT"), url))
        .await
        .unwrap_err();
    let Error::Failed(cause) = &err else {
        panic!("expected a transport error, got {err:?}");
    };
    assert!(cause.downcast_ref::<reqwest::Error>().unwrap().is_timeout());

    // A port that was just released has no listener.
    let closed = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap()
    };
    let err = send(
        &client,
        &Routed::new(quote("MSFT"), format!("http://{closed}")),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Failed(_)), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn other_schemes_are_not_routed() {
    let err = client()
        .send_routed(&Routed::new(quote("MSFT"), "ftp://127.0.0.1"))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotHandled { .. }), "{err:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn batched_messages_go_as_one_concurrent_batch() {
    let url = serve(miruken_http::router(common::server_context().0)).await;
    let (msft, ex): (Deferred<Instance>, Deferred<Instance>) = client()
        .batch(|batch| async move {
            (
                batch
                    .send_routed(&Routed::new(quote("MSFT"), url.clone()))
                    .await
                    .unwrap(),
                batch
                    .send_routed(&Routed::new(quote("EX"), url))
                    .await
                    .unwrap(),
            )
        })
        .await
        .unwrap();
    assert_eq!(msft.await.unwrap().get::<StockQuote>().unwrap().value, 40);
    assert!(ex
        .await
        .unwrap_err()
        .to_string()
        .contains("stock exchange is down"));
}
