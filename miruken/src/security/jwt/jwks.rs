//! JWKS (JSON Web Key Set) documents fetched over http(s) and cached (Go's
//! `security/jwt/jwks`), on `reqwest`.
//!
//! The `login.jwt` module uses this for its `jwks.uri` option. It resolves a
//! [`JwksCache`] through the composer (install one with [`Feature`] to choose its
//! settings) and otherwise shares [`JwksCache::shared`].
//!
//! Fetching uses `reqwest`, so it must run inside a tokio runtime.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::DecodingKey;

use super::{find_key, KeySet};
use crate::{handler, Error, Setup};

struct Entry {
    keys: Arc<JwkSet>,
    fetched: Instant,
}

/// Fetches JWKS documents by url and caches them (Go's `jwks.KeySet`).
///
/// A cached document is used until it is [`ttl`](JwksCache::ttl) old. A `kid` it
/// doesn't contain refetches it, at most once per
/// [`refresh_limit`](JwksCache::refresh_limit), so keys rotated in by the issuer are
/// found (Go's `RefreshUnknownKID`).
pub struct JwksCache {
    client: reqwest::Client,
    ttl: Duration,
    refresh_limit: Duration,
    entries: Mutex<HashMap<String, Entry>>,
}

impl JwksCache {
    /// A cache keeping documents for an hour and refetching for an unknown `kid` at
    /// most every five minutes.
    pub fn new() -> Self {
        Self::with_client(reqwest::Client::new())
    }

    /// Like [`new`](JwksCache::new), fetching with `client` (for timeouts, proxies,
    /// tls settings).
    pub fn with_client(client: reqwest::Client) -> Self {
        JwksCache {
            client,
            ttl: Duration::from_secs(60 * 60),
            refresh_limit: Duration::from_secs(5 * 60),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The process-wide cache, used when none is installed.
    pub fn shared() -> Arc<JwksCache> {
        static SHARED: OnceLock<Arc<JwksCache>> = OnceLock::new();
        SHARED.get_or_init(|| Arc::new(JwksCache::new())).clone()
    }

    /// Keeps documents for `ttl`.
    #[must_use]
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// Refetches a document for an unknown `kid` at most once per `limit`.
    #[must_use]
    pub fn refresh_limit(mut self, limit: Duration) -> Self {
        self.refresh_limit = limit;
        self
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cached document at `uri` younger than `max_age`.
    fn cached(&self, uri: &str, max_age: Duration) -> Option<Arc<JwkSet>> {
        self.entries()
            .get(uri)
            .filter(|e| e.fetched.elapsed() < max_age)
            .map(|e| e.keys.clone())
    }

    async fn fetch(&self, uri: &str) -> Result<Arc<JwkSet>, Error> {
        let keys: JwkSet = self
            .client
            .get(uri)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(Error::failed)?
            .json()
            .await
            .map_err(Error::failed)?;
        let keys = Arc::new(keys);
        self.entries().insert(
            uri.to_owned(),
            Entry {
                keys: keys.clone(),
                fetched: Instant::now(),
            },
        );
        Ok(keys)
    }

    /// The JWKS document at `uri`, from the cache while it is fresh.
    pub async fn key_set(&self, uri: &str) -> Result<Arc<JwkSet>, Error> {
        match self.cached(uri, self.ttl) {
            Some(keys) => Ok(keys),
            None => self.fetch(uri).await,
        }
    }

    /// The key with id `kid` in the document at `uri`; see [`KeySet::key`]. Fails
    /// with [`Error::Login`] when the document has no such key, and with
    /// [`Error::Failed`] when it can't be fetched or parsed.
    pub async fn key(&self, uri: &str, kid: Option<&str>) -> Result<DecodingKey, Error> {
        let keys = self.key_set(uri).await?;
        match (find_key(&keys, kid), kid) {
            (Err(Error::Login(_)), Some(_)) if self.cached(uri, self.refresh_limit).is_none() => {
                find_key(&*self.fetch(uri).await?, kid)
            }
            (result, _) => result,
        }
    }

    /// The document at `uri` as a [`KeySet`].
    pub fn at(self: &Arc<Self>, uri: impl Into<String>) -> Remote {
        Remote {
            cache: self.clone(),
            uri: uri.into(),
        }
    }
}

impl Default for JwksCache {
    fn default() -> Self {
        JwksCache::new()
    }
}

impl fmt::Debug for JwksCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JwksCache")
            .field("ttl", &self.ttl)
            .field("refresh_limit", &self.refresh_limit)
            .field("cached", &self.entries().keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

/// The JWKS document at one url, as a [`KeySet`]: [`JwksCache::at`].
#[derive(Clone, Debug)]
pub struct Remote {
    cache: Arc<JwksCache>,
    uri: String,
}

impl KeySet for Remote {
    async fn key(&self, kid: Option<&str>) -> Result<DecodingKey, Error> {
        self.cache.key(&self.uri, kid).await
    }
}

/// Provides the installed [`JwksCache`].
#[derive(Debug)]
struct Caches(Arc<JwksCache>);

#[handler(no_constructor)]
impl Caches {
    #[provides]
    fn cache(&self) -> Arc<JwksCache> {
        self.0.clone()
    }
}

/// Installs a [`JwksCache`] for the `login.jwt` module's `jwks.uri` option (Go's
/// `jwks.Feature()`). [`jwt::Feature`](super::Feature) depends on the
/// [`shared`](Feature::shared) one; install your own to replace it.
#[must_use]
#[derive(Debug, Default)]
pub struct Feature {
    cache: Arc<JwksCache>,
}

impl Feature {
    pub fn new(cache: JwksCache) -> Self {
        Feature {
            cache: Arc::new(cache),
        }
    }

    /// Installs the process-wide [`JwksCache::shared`].
    pub fn shared() -> Self {
        Feature {
            cache: JwksCache::shared(),
        }
    }
}

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.instance(Caches(self.cache))
    }
}
