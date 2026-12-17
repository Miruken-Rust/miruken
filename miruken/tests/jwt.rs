//! The `jwt` login module (TASKS.md S8, Go's `security/jwt`) and the JWKS key set
//! (S9, Go's `security/jwt/jwks`).
#![cfg(feature = "jwt")]

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use miruken::security::jwt::{self, hmac_jwk, Claims, LoginModule, Scope, Token};
use miruken::security::login::{self, Flow, Module, ModuleEntry, ModuleOptions, NameHandler};
use miruken::security::{Email, Entitlement, Group, Id, Role, Subject};
use miruken::{block_on, Context, Error, Setup};
use serde_json::{json, Value};

const SECRET: &[u8] = b"a secret for HS256 of 32+ bytes!";

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn sign(claims: Value, kid: Option<&str>, secret: &[u8]) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = kid.map(str::to_owned);
    encode(&header, &claims, &EncodingKey::from_secret(secret).unwrap()).unwrap()
}

fn claims() -> Value {
    json!({
        "sub": "user-1",
        "iss": "https://issuer.example",
        "aud": "api",
        "exp": now() + 3600,
        "scp": "orders:read orders:write",
        "email": "user@example.com",
        "roles": ["admin", "operator"],
        "groups": "staff",
        "entitlements": ["createWidget"]
    })
}

fn entry(keys: Value) -> ModuleEntry {
    ModuleEntry::new(jwt::MODULE)
        .option("issuer", "https://issuer.example")
        .option("audience", "api")
        .option("jwks", json!({ "keys": keys }))
}

fn setup(token: String) -> Context {
    Setup::new()
        .install(jwt::Feature)
        .instance(NameHandler::new(token))
        .build()
}

fn login_error(entry: ModuleEntry, token: String) -> Error {
    let ctx = setup(token);
    let login = login::Context::new(Flow(vec![entry])).unwrap();
    let err = block_on(login.login(&ctx)).unwrap_err();
    let Error::LoginFailed(cause) = err else {
        panic!("expected LoginFailed, got {err:?}")
    };
    *cause
}

fn jwt_kind(err: &Error) -> ErrorKind {
    let source = std::error::Error::source(err).expect("a jsonwebtoken error");
    source
        .downcast_ref::<jsonwebtoken::errors::Error>()
        .expect("a jsonwebtoken error")
        .kind()
        .clone()
}

#[test]
fn logs_in_with_principals_from_claims() {
    let ctx = setup(sign(claims(), None, SECRET));
    let login = login::Context::new(Flow(vec![entry(json!([hmac_jwk(None, SECRET)]))])).unwrap();
    let subject = block_on(login.login(&ctx)).unwrap();
    assert!(subject.has_all(&[
        &Id::new("user-1"),
        &Scope::new("orders:read"),
        &Scope::new("orders:write"),
        &Email::new("user@example.com"),
        &Role::new("admin"),
        &Role::new("operator"),
        &Group::new("staff"),
        &Entitlement::new("createWidget"),
    ]));
    let claims = subject.credential::<Claims>().unwrap();
    assert_eq!(claims.get("sub"), Some(&json!("user-1")));

    let subject = block_on(login.logout(&ctx)).unwrap();
    assert!(subject.principals().is_empty());
    assert!(subject.credentials().is_empty());
}

#[test]
fn expired_token_fails() {
    let mut expired = claims();
    expired["exp"] = json!(now() - 3600);
    let err = login_error(
        entry(json!([hmac_jwk(None, SECRET)])),
        sign(expired, None, SECRET),
    );
    assert_eq!(jwt_kind(&err), ErrorKind::ExpiredSignature);
}

#[test]
fn wrong_audience_fails() {
    let mut other = claims();
    other["aud"] = json!("someone-else");
    let err = login_error(
        entry(json!([hmac_jwk(None, SECRET)])),
        sign(other, None, SECRET),
    );
    assert_eq!(jwt_kind(&err), ErrorKind::InvalidAudience);
}

#[test]
fn wrong_issuer_fails() {
    let mut other = claims();
    other["iss"] = json!("https://evil.example");
    let err = login_error(
        entry(json!([hmac_jwk(None, SECRET)])),
        sign(other, None, SECRET),
    );
    assert_eq!(jwt_kind(&err), ErrorKind::InvalidIssuer);
}

/// A required audience or issuer can't be left out.
#[test]
fn missing_audience_or_issuer_fails() {
    for name in ["aud", "iss"] {
        let mut without = claims();
        without.as_object_mut().unwrap().remove(name);
        let err = login_error(
            entry(json!([hmac_jwk(None, SECRET)])),
            sign(without, None, SECRET),
        );
        assert_eq!(
            jwt_kind(&err),
            ErrorKind::MissingRequiredClaim(name.to_owned())
        );
    }
}

#[test]
fn audience_issuer_and_expiry_are_optional_unless_configured() {
    let ctx = setup(sign(json!({ "sub": "user-1" }), None, SECRET));
    let entry =
        ModuleEntry::new(jwt::MODULE).option("jwks", json!({ "keys": [hmac_jwk(None, SECRET)] }));
    let login = login::Context::new(Flow(vec![entry])).unwrap();
    let subject = block_on(login.login(&ctx)).unwrap();
    assert!(subject.has_all(&[&Id::new("user-1")]));
}

#[test]
fn a_token_that_is_not_valid_yet_fails() {
    let mut early = claims();
    early["nbf"] = json!(now() + 3600);
    let err = login_error(
        entry(json!([hmac_jwk(None, SECRET)])),
        sign(early, None, SECRET),
    );
    assert_eq!(jwt_kind(&err), ErrorKind::ImmatureSignature);
}

#[test]
fn wrong_signature_fails() {
    let err = login_error(
        entry(json!([hmac_jwk(None, SECRET)])),
        sign(claims(), None, b"another secret, also 32+ bytes!!"),
    );
    assert_eq!(jwt_kind(&err), ErrorKind::InvalidSignature);
}

#[test]
fn picks_the_key_by_kid() {
    let keys = json!([
        hmac_jwk(Some("k1"), b"the first secret, 32 bytes long.."),
        hmac_jwk(Some("k2"), SECRET),
    ]);
    let ctx = setup(sign(claims(), Some("k2"), SECRET));
    let login = login::Context::new(Flow(vec![entry(keys.clone())])).unwrap();
    assert!(block_on(login.login(&ctx))
        .unwrap()
        .has_all(&[&Id::new("user-1")]));

    let err = login_error(entry(keys.clone()), sign(claims(), Some("k3"), SECRET));
    assert_eq!(err.to_string(), "login: no signing key with kid \"k3\"");

    let err = login_error(entry(keys), sign(claims(), None, SECRET));
    assert_eq!(
        err.to_string(),
        "login: the token has no kid to choose a signing key"
    );
}

#[test]
fn logs_in_with_a_token_credential() {
    let ctx = Setup::new().install(jwt::Feature).build();
    let login = login::Context::new(Flow(vec![entry(json!([hmac_jwk(None, SECRET)]))])).unwrap();
    let subject =
        Arc::new(Subject::new().with_credential(Token::new(sign(claims(), None, SECRET))));
    let out = block_on(login.login_with(subject.clone(), &ctx)).unwrap();
    assert!(Arc::ptr_eq(&subject, &out));
    assert!(out.has_all(&[&Id::new("user-1")]));
    assert_eq!(format!("{:?}", Token::new("x")), "Token(***)");
}

#[test]
fn missing_and_empty_tokens() {
    let ctx = Setup::new().install(jwt::Feature).build();
    let login = login::Context::new(Flow(vec![entry(json!([hmac_jwk(None, SECRET)]))])).unwrap();
    let err = block_on(login.login(&ctx)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "login failed: login: missing security token"
    );

    let err = login_error(entry(json!([hmac_jwk(None, SECRET)])), String::new());
    assert_eq!(err.to_string(), "login: empty security token");
}

#[test]
fn module_with_a_decoding_key() {
    let ctx = Setup::new().build();
    let module = LoginModule::new(jsonwebtoken::DecodingKey::from_secret(SECRET).unwrap())
        .audience("api")
        .issuer("https://issuer.example");
    let subject = Subject::new().with_credential(Token::new(sign(claims(), None, SECRET)));
    block_on(module.login(&subject, &ctx)).unwrap();
    assert!(subject.has_all(&[&Id::new("user-1"), &Role::new("admin")]));
    block_on(module.logout(&subject, &ctx)).unwrap();
    // Only what the module added is removed.
    assert_eq!(subject.credentials().len(), 1);
    assert!(subject.principals().is_empty());
}

#[test]
fn invalid_options() {
    let err = |options: Value| {
        LoginModule::from_options(&ModuleOptions(options.as_object().unwrap().clone()))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        err(json!({})),
        "login: option jwks.uri or jwks.keys is required"
    );
    assert_eq!(
        err(json!({ "jwks": { "uri": "http://a", "keys": [] } })),
        "login: option jwks.uri or jwks.keys is required"
    );
    assert_eq!(err(json!({ "jwks": 1 })), "login: invalid jwks option");
    assert_eq!(
        err(json!({ "jwks": { "uri": 1 } })),
        "login: invalid jwks.uri option"
    );
    assert_eq!(
        err(json!({ "Audience": 1, "jwks": { "keys": [] } })),
        "login: invalid audience option"
    );
    assert_eq!(
        err(json!({ "issuer": true, "jwks": { "keys": [] } })),
        "login: invalid issuer option"
    );
    assert!(
        err(json!({ "jwks": { "keys": "nope" } })).starts_with("login: invalid jwks.keys option")
    );
}

#[cfg(feature = "jwks")]
mod jwks {
    use super::*;
    use miruken::security::jwt::jwks::{self, JwksCache};
    use miruken::security::jwt::KeySet;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serves `body` as json on `127.0.0.1:0`; returns the url and a request counter.
    async fn serve(body: String) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/.well-known/jwks.json",
            listener.local_addr().unwrap()
        );
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        (url, hits)
    }

    fn document() -> String {
        json!({ "keys": [hmac_jwk(Some("k1"), SECRET)] }).to_string()
    }

    #[tokio::test]
    async fn resolves_a_key_by_kid_and_caches() {
        let (url, hits) = serve(document()).await;
        let cache = Arc::new(JwksCache::new());
        assert!(cache.key(&url, Some("k1")).await.is_ok());
        assert!(cache.at(&url).key(Some("k1")).await.is_ok());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // An unknown kid is an error; the document was just fetched, so it isn't
        // fetched again.
        let err = cache.key(&url, Some("nope")).await.unwrap_err();
        assert_eq!(err.to_string(), "login: no signing key with kid \"nope\"");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn refetches_for_an_unknown_kid() {
        let (url, hits) = serve(document()).await;
        let cache = JwksCache::new().refresh_limit(Duration::ZERO);
        assert!(cache.key(&url, Some("k1")).await.is_ok());
        assert!(cache.key(&url, Some("nope")).await.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn refetches_after_the_ttl() {
        let (url, hits) = serve(document()).await;
        let cache = JwksCache::new().ttl(Duration::ZERO);
        assert!(cache.key(&url, Some("k1")).await.is_ok());
        assert!(cache.key(&url, Some("k1")).await.is_ok());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn unreachable_uri_fails() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/jwks", listener.local_addr().unwrap());
        drop(listener);
        let err = JwksCache::new().key(&url, Some("k1")).await.unwrap_err();
        assert!(matches!(err, Error::Failed(_)));
    }

    #[tokio::test]
    async fn logs_in_with_a_jwks_uri() {
        let (url, hits) = serve(document()).await;
        let ctx = Setup::new()
            .install(jwt::Feature)
            .install(jwks::Feature::new(JwksCache::new()))
            .instance(NameHandler::new(sign(claims(), Some("k1"), SECRET)))
            .build();
        let entry = ModuleEntry::new(jwt::MODULE)
            .option("audience", "api")
            .option("jwks", json!({ "uri": url }));
        let login = login::Context::new(Flow(vec![entry])).unwrap();
        let subject = login.login(&ctx).await.unwrap();
        assert!(subject.has_all(&[&Id::new("user-1"), &Role::new("operator")]));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn jwt_installs_the_shared_cache_unless_replaced() {
        let cache =
            |setup: Setup| async move { setup.build().require::<JwksCache>().await.unwrap() };
        let shared = cache(Setup::new().install(jwt::Feature)).await;
        assert!(Arc::ptr_eq(&shared, &JwksCache::shared()));
        let own = cache(
            Setup::new()
                .install(jwt::Feature)
                .install(jwks::Feature::new(JwksCache::new())),
        )
        .await;
        assert!(!Arc::ptr_eq(&own, &JwksCache::shared()));
    }
}
