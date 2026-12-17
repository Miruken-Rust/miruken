//! JWT (JSON Web Token) authentication (Go's `security/jwt`), on `jsonwebtoken`.
//!
//! [`Feature`] registers the `login.jwt` module. It takes a bearer token from the
//! subject's [`Token`] credential or, failing that, from a [`NameCallback`] (as in
//! Go), checks its signature with a [`KeySet`], validates its `exp` and `nbf` times and the
//! `issuer` and `audience` options, and adds principals from its claims: `sub` →
//! [`Id`], `scp`/`scope` → [`Scope`], `email` → [`Email`], `role`/`roles` →
//! [`Role`], `group`/`groups` → [`Group`] and `entitlement`/`entitlements` →
//! [`Entitlement`]. The validated claims become a [`Claims`] credential.
//!
//! The module's options name its keys: `{"jwks": {"keys": [..]}}` for keys given
//! inline (a JWK set's `keys` array), or `{"jwks": {"uri": ".."}}` for a JWKS
//! document fetched over http(s) (the `jwks` feature; see [`jwks`]).
//!
//! ```
//! use jsonwebtoken::{encode, EncodingKey, Header};
//! use miruken::{block_on, Setup};
//! use miruken::security::login::{self, Flow, ModuleEntry, NameHandler};
//! use miruken::security::{jwt, Id};
//! use serde_json::json;
//!
//! let secret = b"an hmac secret of at least 32 bytes!";
//! let token = encode(
//!     &Header::new(jsonwebtoken::Algorithm::HS256),
//!     &json!({ "sub": "alice", "aud": "api", "exp": 4_102_444_800u64 }),
//!     &EncodingKey::from_secret(secret).unwrap(),
//! ).unwrap();
//!
//! let entry = ModuleEntry::new(jwt::MODULE)
//!     .option("audience", "api")
//!     .option("jwks", json!({ "keys": [jwt::hmac_jwk(None, secret)] }));
//! let ctx = Setup::new()
//!     .install(jwt::Feature)
//!     .instance(NameHandler::new(token))
//!     .build();
//! let login = login::Context::new(Flow(vec![entry]))?;
//! let subject = block_on(login.login(&ctx))?;
//! assert!(subject.has_all(&[&Id::new("alice")]));
//! # Ok::<(), miruken::Error>(())
//! ```

#[cfg(feature = "jwks")]
pub mod jwks;

use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{decode, decode_header, DecodingKey, Validation};
use serde_json::{json, Map, Value};

use super::login::{AnyModule, Module, ModuleOptions, NameCallback};
use super::{Email, Entitlement, Group, Id, Principal, Role, Subject};
use crate::{handler, BoxFuture, Composer, Error, Setup};

/// The module's name in a flow (Go's `creates.It `key:"login.jwt"``).
pub const MODULE: &str = "login.jwt";

/// A grouping of claims that represents a permission set on a token, e.g.
/// `orders:read` (Go's `jwt.Scope`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Scope(String);

impl Scope {
    pub fn new(name: impl Into<String>) -> Self {
        Scope(name.into())
    }
}

impl Principal for Scope {
    fn name(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A bearer token to log in with: add it to the subject (or answer a
/// [`NameCallback`] with it) before the login runs.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(pub String);

impl Token {
    pub fn new(token: impl Into<String>) -> Self {
        Token(token.into())
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(***)")
    }
}

/// The claims of a validated token, added to the subject as a credential (Go adds
/// the `*jwt.Token`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Claims(pub Map<String, Value>);

impl Claims {
    /// The claim called `name`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }
}

/// Provides the keys that verify token signatures (Go's `jwt.KeySet`).
pub trait KeySet: Send + Sync + 'static {
    /// The key with id `kid` (a token header's `kid`). Without a `kid`, a key set
    /// with exactly one key returns it.
    fn key(&self, kid: Option<&str>) -> impl Future<Output = Result<DecodingKey, Error>> + Send;
}

/// The object-safe form of [`KeySet`].
trait DynKeySet: Send + Sync {
    fn dyn_key<'a>(&'a self, kid: Option<&'a str>) -> BoxFuture<'a, Result<DecodingKey, Error>>;
}

impl<K: KeySet> DynKeySet for K {
    fn dyn_key<'a>(&'a self, kid: Option<&'a str>) -> BoxFuture<'a, Result<DecodingKey, Error>> {
        Box::pin(self.key(kid))
    }
}

/// One fixed key, whatever the `kid`.
impl KeySet for DecodingKey {
    async fn key(&self, _kid: Option<&str>) -> Result<DecodingKey, Error> {
        Ok(self.clone())
    }
}

/// Picks a key of a JWK set by `kid`; see [`KeySet::key`].
impl KeySet for JwkSet {
    async fn key(&self, kid: Option<&str>) -> Result<DecodingKey, Error> {
        find_key(self, kid)
    }
}

/// The key of `set` with id `kid`, or its only key when `kid` is `None`. Fails with
/// [`Error::Login`] when there is no such key.
pub fn find_key(set: &JwkSet, kid: Option<&str>) -> Result<DecodingKey, Error> {
    let jwk = match kid {
        Some(kid) => set
            .find(kid)
            .ok_or_else(|| Error::Login(format!("no signing key with kid \"{kid}\"")))?,
        None => match set.keys.as_slice() {
            [only] => only,
            _ => {
                return Err(Error::Login(
                    "the token has no kid to choose a signing key".into(),
                ))
            }
        },
    };
    DecodingKey::from_jwk(jwk).map_err(Error::failed)
}

/// A JWK (`"kty": "oct"`) for an HMAC `secret`, for the `jwks.keys` option.
pub fn hmac_jwk(kid: Option<&str>, secret: &[u8]) -> Value {
    let mut jwk = json!({ "kty": "oct", "k": base64url(secret) });
    if let (Some(kid), Value::Object(map)) = (kid, &mut jwk) {
        map.insert("kid".into(), kid.into());
    }
    jwk
}

/// Unpadded base64url, as JWKs encode key material.
fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
        }
    }
    out
}

enum Keys {
    Set(Arc<dyn DynKeySet>),
    /// A JWKS document's url, fetched through the composer's [`jwks::JwksCache`].
    #[cfg(feature = "jwks")]
    Uri(String),
}

#[derive(Default)]
struct LoggedIn {
    principals: Vec<Arc<dyn Principal>>,
    claims: Option<Claims>,
}

/// Authenticates a subject from a JWT (Go's `jwt.LoginModule`). Created by the
/// `login.jwt` factory that [`Feature`] installs, or directly.
pub struct LoginModule {
    issuer: Option<String>,
    audience: Option<String>,
    keys: Keys,
    state: Mutex<LoggedIn>,
}

impl LoginModule {
    /// A module verifying signatures with `keys`, without issuer or audience checks.
    pub fn new(keys: impl KeySet) -> Self {
        Self::with_keys(Keys::Set(Arc::new(keys)))
    }

    fn with_keys(keys: Keys) -> Self {
        LoginModule {
            issuer: None,
            audience: None,
            keys,
            state: Mutex::new(LoggedIn::default()),
        }
    }

    /// Requires the token's `iss` to be `issuer`.
    #[must_use]
    pub fn issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    /// Requires the token's `aud` to include `audience`.
    #[must_use]
    pub fn audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = Some(audience.into());
        self
    }

    /// A module configured by a flow entry's options (Go's `LoginModule.Init`):
    /// `issuer`, `audience`, and `jwks` with exactly one of `keys` (a JWK set's keys)
    /// or `uri` (needs the `jwks` feature). Option names ignore ASCII case.
    pub fn from_options(options: &ModuleOptions) -> Result<Self, Error> {
        let string = |name: &str| -> Result<Option<String>, Error> {
            match options.get_ignore_case(name) {
                None => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(_) => Err(Error::Login(format!("invalid {name} option"))),
            }
        };
        let issuer = string("issuer")?;
        let audience = string("audience")?;
        let (mut uri, mut keys) = (None, None);
        match options.get_ignore_case("jwks") {
            None => {}
            Some(Value::Object(jwks)) => {
                for (name, value) in jwks {
                    if name.eq_ignore_ascii_case("uri") {
                        let Value::String(u) = value else {
                            return Err(Error::Login("invalid jwks.uri option".into()));
                        };
                        uri = Some(u.clone());
                    } else if name.eq_ignore_ascii_case("keys") {
                        let set: JwkSet = serde_json::from_value(json!({ "keys": value }))
                            .map_err(|e| Error::Login(format!("invalid jwks.keys option: {e}")))?;
                        keys = Some(set);
                    }
                }
            }
            Some(_) => return Err(Error::Login("invalid jwks option".into())),
        }
        let keys = match (uri, keys) {
            (None, Some(set)) => Keys::Set(Arc::new(set)),
            #[cfg(feature = "jwks")]
            (Some(uri), None) if !uri.is_empty() => Keys::Uri(uri),
            #[cfg(not(feature = "jwks"))]
            (Some(_), None) => {
                return Err(Error::Login(
                    "option jwks.uri requires the `jwks` feature".into(),
                ))
            }
            _ => {
                return Err(Error::Login(
                    "option jwks.uri or jwks.keys is required".into(),
                ))
            }
        };
        let mut module = Self::with_keys(keys);
        module.issuer = issuer;
        module.audience = audience;
        Ok(module)
    }

    fn state(&self) -> MutexGuard<'_, LoggedIn> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn token(subject: &Subject, composer: &Composer) -> Result<String, Error> {
        if let Some(token) = subject.credential::<Token>() {
            return Ok(token.0.clone());
        }
        let name = NameCallback::new("prompt", "");
        match composer.command(&name).await {
            Err(Error::NotHandled { .. }) => Err(Error::Login("missing security token".into())),
            Err(e) => Err(e),
            Ok(()) => Ok(name.name().unwrap_or_default()),
        }
    }

    async fn decoding_key(
        &self,
        kid: Option<&str>,
        #[allow(unused_variables)] composer: &Composer,
    ) -> Result<DecodingKey, Error> {
        match &self.keys {
            Keys::Set(set) => set.dyn_key(kid).await,
            #[cfg(feature = "jwks")]
            Keys::Uri(uri) => {
                let cache = composer
                    .resolve::<jwks::JwksCache>()
                    .await?
                    .unwrap_or_else(jwks::JwksCache::shared);
                cache.key(uri, kid).await
            }
        }
    }

    /// Checks the token's signature, expiry (`exp`), start (`nbf`), issuer and audience,
    /// returning its claims. The two times have a minute of leeway, and a token may leave
    /// them out; it can't leave out an issuer or audience this module requires.
    pub async fn validate(&self, token: &str, composer: &Composer) -> Result<Claims, Error> {
        if token.is_empty() {
            return Err(Error::Login("empty security token".into()));
        }
        let header = decode_header(token).map_err(Error::failed)?;
        let key = self.decoding_key(header.kid.as_deref(), composer).await?;
        // Only the key's algorithm family, so a token can't pick a weaker one.
        let mut validation = Validation::new_for_family(key.family());
        validation.validate_nbf = true;
        // Go's jwt parser checks `exp` when present but doesn't require it. It does
        // require the claims it compares; `jsonwebtoken` skips one that is missing.
        let mut required = HashSet::new();
        match &self.audience {
            Some(audience) => {
                validation.set_audience(&[audience]);
                required.insert("aud".to_owned());
            }
            None => validation.validate_aud = false,
        }
        if let Some(issuer) = &self.issuer {
            validation.set_issuer(&[issuer]);
            required.insert("iss".to_owned());
        }
        validation.required_spec_claims = required;
        let data = decode::<Map<String, Value>>(token, &key, &validation).map_err(Error::failed)?;
        Ok(Claims(data.claims))
    }
}

/// The names in a claim: a string (split on whitespace, as OAuth scopes are) or an
/// array of strings (Go's `principal.Parse`).
fn names(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => s.split_whitespace().map(str::to_owned).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// The principals for `claims` (Go's `addScopes` and `addKnownPrincipals`).
fn principals(claims: &Claims) -> Vec<Arc<dyn Principal>> {
    fn each<P: Principal>(value: &Value, make: fn(String) -> P, out: &mut Vec<Arc<dyn Principal>>) {
        out.extend(
            names(value)
                .into_iter()
                .map(|n| Arc::new(make(n)) as Arc<dyn Principal>),
        );
    }
    let mut out: Vec<Arc<dyn Principal>> = Vec::new();
    for (name, value) in &claims.0 {
        match name.to_ascii_lowercase().as_str() {
            "sub" => {
                if let Some(sub) = value.as_str().filter(|s| !s.is_empty()) {
                    out.push(Arc::new(Id::new(sub)));
                }
            }
            "scp" | "scope" => each(value, Scope::new, &mut out),
            "email" => {
                if let Some(email) = value.as_str() {
                    out.push(Arc::new(Email::new(email)));
                }
            }
            "role" | "roles" => each(value, Role::new, &mut out),
            "group" | "groups" => each(value, Group::new, &mut out),
            "entitlement" | "entitlements" => each(value, Entitlement::new, &mut out),
            _ => {}
        }
    }
    out
}

impl fmt::Debug for LoginModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = match &self.keys {
            Keys::Set(_) => "key set".to_owned(),
            #[cfg(feature = "jwks")]
            Keys::Uri(uri) => uri.clone(),
        };
        f.debug_struct("LoginModule")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("keys", &keys)
            .finish_non_exhaustive()
    }
}

impl Module for LoginModule {
    /// Fails with [`Error::Login`] for a missing or empty token or an unknown key,
    /// and with [`Error::Failed`] wrapping a `jsonwebtoken` error for a token that
    /// doesn't validate (bad signature, expired, wrong issuer or audience).
    async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        let token = Self::token(subject, composer).await?;
        let claims = self.validate(&token, composer).await?;
        let principals = principals(&claims);
        subject.add_principals(principals.iter().cloned());
        subject.add_credential(claims.clone());
        *self.state() = LoggedIn {
            principals,
            claims: Some(claims),
        };
        Ok(())
    }

    async fn logout(&self, subject: &Subject, _composer: &Composer) -> Result<(), Error> {
        let LoggedIn { principals, claims } = std::mem::take(&mut *self.state());
        let principals: Vec<&dyn Principal> = principals.iter().map(|p| &**p).collect();
        subject.remove_principals(&principals);
        if let Some(claims) = claims {
            subject.remove_credential(&claims);
        }
        Ok(())
    }
}

/// Creates the `login.jwt` module.
#[derive(Debug, Default)]
struct Factory;

#[handler]
impl Factory {
    #[creates(key = "login.jwt")]
    fn create(options: Arc<ModuleOptions>) -> Result<AnyModule, Error> {
        LoginModule::from_options(&options).map(AnyModule::new)
    }
}

/// Enables JWT authentication: the `login.jwt` module (Go's `jwt.Feature()`). With the
/// `jwks` feature it depends on `jwks::Feature::shared()`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Feature;

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.handler::<Factory>()
    }

    #[cfg(feature = "jwks")]
    fn depends_on(&self) -> Vec<Box<dyn crate::DynFeature>> {
        vec![Box::new(jwks::Feature::shared())]
    }
}
