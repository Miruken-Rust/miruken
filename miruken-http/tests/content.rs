//! W3: request and response formats, `Content` messages and multipart bodies.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use miruken::api::content::{Content, Part, PartContainer};
use miruken::api::{Message, Routed};
use miruken::{handler, Context, Error, Instance, Setup};
use miruken_http::HttpOptions;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tower::ServiceExt;

mod common;

use common::{GetQuote, StockQuote};

/// Sent with files in the other parts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Upload {
    album: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Uploaded {
    album: String,
    files: Vec<String>,
    bytes: usize,
    media_type: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Download {
    what: String,
}

#[derive(Default)]
struct Albums;

#[handler]
impl Albums {
    #[handles]
    fn upload(upload: &Upload, parts: Arc<PartContainer>, content: Arc<dyn Content>) -> Uploaded {
        let files: Vec<&Part> = parts.parts().values().flatten().collect();
        Uploaded {
            album: upload.album.clone(),
            files: files
                .iter()
                .filter_map(|f| f.filename().map(str::to_owned))
                .collect(),
            bytes: files
                .iter()
                .filter_map(|f| f.body()?.get::<Vec<u8>>())
                .map(|b| b.len())
                .sum(),
            media_type: content
                .media_type()
                .split(';')
                .next()
                .unwrap_or_default()
                .into(),
        }
    }

    #[handles]
    fn download(download: &Download) -> Result<Instance, Error> {
        Ok(match download.what.as_str() {
            "photo" => Instance::new(
                Part::builder()
                    .media_type("image/png")
                    .meta("content-disposition", "attachment; filename=\"a.png\"")
                    .meta("x-tag", json!(["one", "two"]))
                    .meta("content-length", "1")
                    .body(vec![0x89u8, b'P'])
                    .build()?,
            ),
            "quote" => Instance::new(
                Part::builder()
                    .media_type("application/json")
                    .body(StockQuote {
                        symbol: "MSFT".into(),
                        value: 1,
                    })
                    .build()?,
            ),
            "unmapped" => Instance::new(
                Part::builder()
                    .media_type("image/png")
                    .body(StockQuote {
                        symbol: "MSFT".into(),
                        value: 1,
                    })
                    .build()?,
            ),
            _ => Instance::new(
                PartContainer::write_builder()
                    .media_type("mixed")
                    .main_part(
                        Part::builder()
                            .media_type("application/json")
                            .body(StockQuote {
                                symbol: "MSFT".into(),
                                value: 7,
                            })
                            .build()?,
                    )
                    .add_part(
                        "chart",
                        Part::builder()
                            .media_type("image/png")
                            .body(vec![1u8, 2, 3])
                            .build()?,
                    )
                    .build()?,
            ),
        })
    }
}

/// `text/plain` both ways for quotes.
#[derive(Default)]
struct QuoteText;

#[handler]
impl QuoteText {
    #[maps(to = "text/plain")]
    fn write(message: &Message) -> Option<Vec<u8>> {
        if let Some(get) = message.get::<GetQuote>() {
            return Some(get.symbol.clone().into_bytes());
        }
        let quote = message.get::<StockQuote>()?;
        Some(format!("{}={}", quote.symbol, quote.value).into_bytes())
    }

    #[allow(clippy::ptr_arg)]
    #[maps(from = "text/plain")]
    fn read(body: &Vec<u8>) -> Result<Message, Error> {
        let text = String::from_utf8(body.clone()).map_err(Error::failed)?;
        Ok(match text.split_once('=') {
            Some((symbol, value)) => Message::new(StockQuote {
                symbol: symbol.into(),
                value: value.parse().map_err(Error::failed)?,
            }),
            None => Message::new(GetQuote { symbol: text }),
        })
    }
}

fn feature() -> miruken_http::Feature {
    common::feature()
        .register::<Upload>("test.Upload")
        .register::<Uploaded>("test.Uploaded")
        .register::<Download>("test.Download")
}

fn context() -> Context {
    Setup::new()
        .install(feature())
        .handler::<common::StockHandler>()
        .handler::<Albums>()
        .handler::<QuoteText>()
        .build()
}

async fn serve() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = miruken_http::router(context());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

async fn post(
    app: Router,
    content_type: &str,
    accept: Option<&str>,
    body: impl Into<Body>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::post("/process").header(header::CONTENT_TYPE, content_type);
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT, accept);
    }
    let response = app
        .oneshot(request.body(body.into()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (parts.status, parts.headers, bytes.to_vec())
}

/// Asks for a quote; the answer's content type, or its status.
async fn negotiate(accept: Option<&str>) -> Result<String, StatusCode> {
    let body = r#"{"payload":{"@type":"test.GetQuote","Symbol":"MSFT"}}"#;
    let app = miruken_http::router(context());
    let (status, headers, body) = post(app, "application/json", accept, body).await;
    if status != StatusCode::OK {
        return Err(status);
    }
    let content_type = headers[header::CONTENT_TYPE].to_str().unwrap().to_owned();
    let expected: &[u8] = match content_type.as_str() {
        "text/plain" => b"MSFT=40",
        _ => br#"{"payload":{"@type":"test.StockQuote","Symbol":"MSFT","Value":40}}"#,
    };
    assert_eq!(body, expected, "{accept:?}");
    Ok(content_type)
}

// ================================================================ negotiation

#[tokio::test]
async fn the_accept_header_picks_the_response_format() {
    let json = || Ok("application/json".to_owned());
    let text = || Ok("text/plain".to_owned());
    for (accept, expected) in [
        (None, json()),
        (Some("application/json"), json()),
        (Some("text/plain"), text()),
        (Some("*/*"), json()),
        (Some("application/*"), json()),
        (Some("text/*"), text()),
        // Unknown types are passed over.
        (Some("application/xml, text/plain"), text()),
        (Some("text/html, */*;q=0.8"), json()),
        // `q` orders them, and 0 refuses one.
        (Some("text/plain;q=0.5, application/json"), json()),
        (Some("application/json;q=0.5, text/plain;q=0.9"), text()),
        (Some("application/json;q=0, text/*"), text()),
        // Nothing readable is the same as no header.
        (Some("nonsense"), json()),
        (Some("application/xml"), Err(StatusCode::NOT_ACCEPTABLE)),
        (
            Some("application/json;q=0"),
            Err(StatusCode::NOT_ACCEPTABLE),
        ),
    ] {
        assert_eq!(negotiate(accept).await, expected, "{accept:?}");
    }
}

#[tokio::test]
async fn the_content_type_picks_the_request_format() {
    let app = miruken_http::router(context());
    let (status, _, body) = post(app.clone(), "text/plain; charset=utf-8", None, "GOOGL").await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["payload"]["Value"], 50);

    for content_type in ["application/xml", "nonsense"] {
        let (status, _, _) = post(app.clone(), content_type, None, "GOOGL").await;
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{content_type}");
    }
}

#[tokio::test]
async fn errors_are_json_whatever_is_accepted() {
    let app = miruken_http::router(context());
    let (status, headers, _) = post(app, "text/plain", Some("text/plain"), "EX").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
}

#[tokio::test]
async fn the_client_sends_its_format() {
    let client = context();
    let url = serve().await;
    let routed = Routed::new(
        GetQuote {
            symbol: "MSFT".into(),
        },
        url,
    );
    let options = HttpOptions::new().format("text/plain");
    let quote = client
        .with_options(options)
        .send_routed(&routed)
        .await
        .unwrap()
        .await
        .unwrap();
    assert_eq!(quote.get::<StockQuote>().unwrap().value, 40);

    let options = HttpOptions::new().format("application/xml");
    let error = client
        .with_options(options)
        .send_routed(&routed)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Content(_)), "{error}");
}

// ================================================================== multipart

const FORM: &str = "--b\r\n\
    Content-Disposition: form-data; name=\"main\"\r\n\
    Content-Type: application/json\r\n\r\n\
    {\"@type\":\"test.Upload\",\"album\":\"Trip\"}\r\n\
    --b\r\n\
    Content-Disposition: form-data; name=\"f\"; filename=\"a.png\"\r\n\
    Content-Type: image/png\r\n\r\n\
    12345\r\n\
    --b--\r\n";

#[tokio::test]
async fn the_main_part_is_the_message() {
    let app = miruken_http::router(context());
    let (status, _, body) = post(app, "multipart/form-data; boundary=b", None, FORM).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["payload"],
        json!({
            "@type": "test.Uploaded",
            "album": "Trip",
            "files": ["a.png"],
            "bytes": 5,
            "media_type": "multipart/form-data",
        })
    );
}

#[tokio::test]
async fn bad_multipart_bodies_are_400() {
    let empty_main = "--b\r\nContent-Disposition: form-data; name=\"main\"\r\n\r\n\r\n--b--\r\n";
    for (content_type, body) in [
        ("multipart/form-data", FORM),
        ("multipart/form-data; boundary=b", "not multipart"),
        ("multipart/form-data; boundary=b", "--b\r\nContent-"),
        ("multipart/form-data; boundary=b", empty_main),
    ] {
        let app = miruken_http::router(context());
        let (status, _, _) = post(app, content_type, None, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{content_type} {body}");
    }
}

fn upload() -> Part {
    Part::builder()
        .media_type("application/json")
        .body(Upload {
            album: "Trip".into(),
        })
        .build()
        .unwrap()
}

#[tokio::test]
async fn the_client_sends_content_as_multipart() {
    let client = context();
    let url = serve().await;
    let file = |name: &str| {
        Part::builder()
            .media_type("image/png")
            .filename(name)
            .body(vec![0u8; 10])
            .build()
            .unwrap()
    };
    for media_type in ["", "mixed"] {
        let container = PartContainer::write_builder()
            .media_type(media_type)
            .main_part(upload())
            .add_part("a", file("a.png"))
            .add_part("b", file("b.png"))
            .build()
            .unwrap();
        let reply = client
            .send_routed(&Routed::new(container, url.as_str()))
            .await
            .unwrap()
            .await
            .unwrap();
        let uploaded = reply.get::<Uploaded>().unwrap();
        assert_eq!(uploaded.files, ["a.png", "b.png"]);
        assert_eq!(uploaded.bytes, 20);
    }

    // A part on its own is the main part.
    let reply = client
        .send_routed(&Routed::new(upload(), url.as_str()))
        .await
        .unwrap()
        .await
        .unwrap();
    assert_eq!(reply.get::<Uploaded>().unwrap().album, "Trip");
}

// =========================================================== content responses

async fn download(what: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let app = miruken_http::router(context());
    let body = json!({"payload": {"@type": "test.Download", "what": what}}).to_string();
    post(app, "application/json", Some("application/json"), body).await
}

#[tokio::test]
async fn a_part_answers_with_its_own_type_and_headers() {
    let (status, headers, body) = download("photo").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"a.png\""
    );
    let tags: Vec<_> = headers.get_all("x-tag").iter().collect();
    assert_eq!(tags, ["one", "two"]);
    // The content's own `content-length` would be wrong.
    assert_ne!(
        headers.get(header::CONTENT_LENGTH).map(|v| v.as_bytes()),
        Some(&b"1"[..])
    );
    assert_eq!(body, [0x89, b'P']);

    let (status, _, body) = download("quote").await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["payload"]["@type"], "test.StockQuote");

    let (status, _, _) = download("unmapped").await;
    assert_eq!(status, StatusCode::NOT_ACCEPTABLE);
}

#[tokio::test]
async fn a_container_answers_as_multipart() {
    let client = context();
    let routed = Routed::new(
        Download {
            what: "both".into(),
        },
        serve().await,
    );
    let reply = client.send_routed(&routed).await.unwrap().await.unwrap();
    let container = reply.get::<PartContainer>().unwrap();
    assert!(container.media_type().starts_with("multipart/mixed"));
    let quote = container.body().unwrap().get::<StockQuote>().unwrap();
    assert_eq!(quote.value, 7);
    let chart = container.parts()["chart"][0].body().unwrap();
    assert_eq!(*chart.get::<Vec<u8>>().unwrap(), [1, 2, 3]);
}
