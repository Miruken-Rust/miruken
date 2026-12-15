//! H1: the feature installs json support, the status mapper and the router.

use miruken::api::json::Json;
use miruken::api::Message;
use miruken::Error;
use miruken_http::server::STATUS_CODE;

mod common;

#[tokio::test]
async fn feature_installs_json_and_handlers() {
    let ctx = miruken::Setup::new().install(common::feature()).build();
    let message = Message::new(common::GetQuote {
        symbol: "MSFT".into(),
    });
    let bytes = Json::new(&ctx).encode_message(&message).await.unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        r#"{"payload":{"@type":"test.GetQuote","Symbol":"MSFT"}}"#
    );
    let code: u16 = ctx
        .map_to(&Error::not_handled("x"), STATUS_CODE)
        .await
        .unwrap();
    assert_eq!(code, 404);
    let router = ctx.resolve::<miruken_http::HttpRouter>().await.unwrap();
    assert!(router.is_some());
}

#[tokio::test]
async fn feature_with_a_json_feature() {
    let json = miruken::api::json::Feature::new().register::<common::Explode>("x.Explode");
    let ctx = miruken::Setup::new()
        .install(miruken_http::Feature::with_json(json))
        .build();
    let bytes = Json::new(&ctx)
        .encode_message(&Message::new(common::Explode {}))
        .await
        .unwrap();
    assert_eq!(bytes, br#"{"payload":{"@type":"x.Explode"}}"#);
}

#[tokio::test]
async fn an_installed_json_feature_replaces_the_default() {
    let json = miruken::api::json::Feature::new().register::<common::Explode>("x.Explode");
    let ctx = miruken::Setup::new()
        .install(miruken_http::Feature::new())
        .install(json)
        .build();
    let bytes = Json::new(&ctx)
        .encode_message(&Message::new(common::Explode {}))
        .await
        .unwrap();
    assert_eq!(bytes, br#"{"payload":{"@type":"x.Explode"}}"#);
}
