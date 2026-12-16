//! Media types, message parts and multipart bodies (Go's `api/mime.go`,
//! `api/parts.go` and `api/multipart.go`).
//!
//! A [`Part`] is a piece of a message: a media type, metadata (headers), an
//! optional file name and a body. A [`PartContainer`] groups parts by key around an
//! optional main part, usually the message payload. [`write_multipart`] encodes a
//! container as a `multipart/*` body and [`read_multipart`] decodes one.
//!
//! ```
//! use miruken::api::content::{Content, Part, PartContainer};
//!
//! let photo = Part::builder()
//!     .media_type("image/png")
//!     .filename("/tmp/photo.png")
//!     .body(vec![0x89u8, b'P', b'N', b'G'])
//!     .build()?;
//! assert_eq!(photo.filename(), Some("photo.png"));
//!
//! let container = PartContainer::write_builder()
//!     .media_type("mixed")
//!     .add_part("photo", photo)
//!     .build()?;
//! assert!(container.media_type().starts_with("multipart/mixed; boundary="));
//! assert_eq!(container.parts()["photo"].len(), 1);
//! # Ok::<(), miruken::Error>(())
//! ```
//!
//! [`MultipartMapper`] offers both as `#[maps]` methods for the `multipart/*` formats, so
//! `ctx.map_to::<Vec<u8>>(&container, media_type_format(..)?)` writes one.

mod multipart;

pub use multipart::{read_multipart, write_multipart, MultipartMapper};

use std::any::Any;
use std::collections::hash_map::RandomState;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::maps::{Direction, Format};
use crate::{Error, Instance};

/// Content metadata: header names to values. A value is a string, or an array of
/// strings for a repeated header; other json values are written with their json
/// text.
pub type Metadata = BTreeMap<String, Value>;

/// Information produced or consumed by an api (Go's `api.Content`).
pub trait Content: Send + Sync {
    /// The media type, e.g. `application/json` or `multipart/form-data; boundary=..`.
    /// Empty when unknown.
    fn media_type(&self) -> &str;

    /// The metadata (headers).
    fn metadata(&self) -> &Metadata;

    /// The body, if any.
    fn body(&self) -> Option<&Instance>;
}

// ================================================================ media types

/// Parses a media type with its parameters (Go's `mime.ParseMediaType` via
/// `api.ParseMediaType`). Fails with [`Error::Content`] when it is malformed.
///
/// ```
/// let mt = miruken::api::content::parse_media_type("Text/HTML; Charset=\"utf-8\"")?;
/// assert_eq!(mt.essence_str(), "text/html");
/// assert_eq!(mt.get_param("charset").map(|v| v.as_str()), Some("utf-8"));
/// # Ok::<(), miruken::Error>(())
/// ```
pub fn parse_media_type(media_type: &str) -> Result<mime::Mime, Error> {
    media_type
        .trim()
        .parse::<mime::Mime>()
        .map_err(|e| Error::Content(format!("invalid media type {media_type:?}: {e}")))
}

/// The map [`Format`] for a media type, with its parameters as params (Go's
/// `api.ParseMediaType`): what a `Content-Type` is mapped from, or a body mapped to.
/// Fails with [`Error::Content`] when the media type is malformed.
///
/// ```
/// use miruken::api::content::media_type_format;
/// use miruken::maps::Direction;
///
/// let format = media_type_format("multipart/mixed; boundary=xyz", Direction::From)?;
/// assert_eq!(format.name(), "multipart/mixed");
/// assert_eq!(format.get_param("boundary"), Some("xyz"));
/// # Ok::<(), miruken::Error>(())
/// ```
pub fn media_type_format(media_type: &str, direction: Direction) -> Result<Format, Error> {
    let mt = parse_media_type(media_type)?;
    let format = Format::parse(direction, mt.essence_str())?;
    Ok(mt.params().fold(format, |format, (name, value)| {
        format.param(name.as_str().to_ascii_lowercase(), value.as_str())
    }))
}

/// `body` as raw bytes, when it holds a `Vec<u8>`, `String`, `&'static str` or
/// `bytes::Bytes`; `None` for a value that needs encoding.
pub fn body_bytes(body: &Instance) -> Option<Vec<u8>> {
    if let Some(bytes) = body.get::<Vec<u8>>() {
        return Some((*bytes).clone());
    }
    if let Some(text) = body.get::<String>() {
        return Some(text.as_bytes().to_vec());
    }
    if let Some(text) = body.get::<&'static str>() {
        return Some(text.as_bytes().to_vec());
    }
    body.get::<bytes::Bytes>().map(|bytes| bytes.to_vec())
}

/// `media_type` (default `multipart/form-data`) with a random `boundary` unless it has
/// one.
fn with_boundary(media_type: &str) -> Result<String, Error> {
    let media_type = match media_type.trim() {
        "" => "multipart/form-data",
        media_type => media_type,
    };
    let mt = parse_media_type(media_type)?;
    Ok(match mt.get_param(mime::BOUNDARY) {
        Some(_) => media_type.to_owned(),
        None => format!("{media_type}; boundary={}", random_boundary()),
    })
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_graphic() && !"()<>@,;:\\\"/[]?=".contains(c)
}

/// Formats a media type and parameters according to RFC 2045 and RFC 2616 (Go's
/// `mime.FormatMediaType`): the type and parameter names are lowercased, parameters
/// are sorted by name, and values that aren't tokens are quoted (escaping `"` and `\`). Fails with
/// [`Error::Content`] for an invalid type or parameter name.
///
/// ```
/// use miruken::api::content::format_media_type;
///
/// let mt = format_media_type("Multipart/Mixed", [("start", "main"), ("boundary", "a b")])?;
/// assert_eq!(mt, "multipart/mixed; boundary=\"a b\"; start=main");
/// # Ok::<(), miruken::Error>(())
/// ```
pub fn format_media_type<K: AsRef<str>, V: AsRef<str>>(
    media_type: &str,
    params: impl IntoIterator<Item = (K, V)>,
) -> Result<String, Error> {
    let mut out = media_type.trim().to_ascii_lowercase();
    // The `mime` crate can't parse escaped quotes in values, so only the type is
    // checked with it; the parameters are built correctly below.
    let essence = parse_media_type(&out)?;
    if essence.params().next().is_some() {
        return Err(Error::Content(format!(
            "invalid media type {media_type:?}: pass parameters separately"
        )));
    }
    let params: BTreeMap<String, String> = params
        .into_iter()
        .map(|(k, v)| (k.as_ref().to_ascii_lowercase(), v.as_ref().to_owned()))
        .collect();
    for (name, value) in &params {
        if name.is_empty() || !name.chars().all(is_token_char) {
            return Err(Error::Content(format!(
                "invalid media type parameter {name:?}"
            )));
        }
        let _ = write!(out, "; {name}=");
        if !value.is_empty() && value.chars().all(is_token_char) {
            out.push_str(value);
        } else {
            out.push('"');
            for c in value.chars() {
                if c == '"' || c == '\\' {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('"');
        }
    }
    Ok(out)
}

/// Whether `media_type` is json: `application/json` or a `+json` suffix.
pub fn is_json(media_type: &str) -> bool {
    parse_media_type(media_type).is_ok_and(|mt| {
        mt.essence_str() == crate::api::json::APPLICATION_JSON
            || mt.suffix().is_some_and(|s| s == mime::JSON)
    })
}

/// A header name in canonical form, e.g. `content-type` → `Content-Type` (Go's
/// `textproto.CanonicalMIMEHeaderKey`).
pub fn canonical_header_key(key: &str) -> String {
    let mut upper = true;
    key.chars()
        .map(|c| {
            let c = if upper {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            };
            upper = c == '-';
            c
        })
        .collect()
}

/// The headers for `metadata` (Go's `api.NewHeader`): canonical names, one value per
/// string and one per element of an array.
pub fn new_header(metadata: &Metadata) -> BTreeMap<String, Vec<String>> {
    fn text(value: &Value) -> String {
        match value {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        }
    }
    let mut header: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, value) in metadata {
        let values = header.entry(canonical_header_key(key)).or_default();
        match value {
            Value::Null => {}
            Value::Array(items) => values.extend(items.iter().map(text)),
            other => *values = vec![text(other)],
        }
    }
    header.retain(|_, values| !values.is_empty());
    header
}

/// A random multipart boundary (60 hex digits, like Go's), from randomly seeded
/// hashes of the time and a counter.
fn random_boundary() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut out = String::with_capacity(64);
    for round in 0u64..4 {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(nanos);
        hasher.write_u64(count);
        hasher.write_u64(round);
        let _ = write!(out, "{:016x}", hasher.finish());
    }
    out.truncate(60);
    out
}

// ====================================================================== parts

/// A piece of a message (Go's `api.Part`). Build one with [`Part::builder`].
#[derive(Clone, Debug, Default)]
pub struct Part {
    media_type: String,
    metadata: Metadata,
    filename: Option<String>,
    body: Option<Instance>,
}

impl Part {
    pub fn builder() -> PartBuilder {
        PartBuilder::default()
    }

    /// The file name, without directories.
    pub fn filename(&self) -> Option<&str> {
        self.filename.as_deref()
    }
}

impl Content for Part {
    fn media_type(&self) -> &str {
        &self.media_type
    }

    fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    fn body(&self) -> Option<&Instance> {
        self.body.as_ref()
    }
}

/// Builds a [`Part`] (Go's `api.PartBuilder`).
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct PartBuilder {
    part: Part,
}

impl PartBuilder {
    /// The part's media type; [`build`](PartBuilder::build) checks it.
    pub fn media_type(mut self, media_type: impl Into<String>) -> Self {
        self.part.media_type = media_type.into();
        self
    }

    /// Replaces the metadata.
    pub fn metadata(mut self, metadata: Metadata) -> Self {
        self.part.metadata = metadata;
        self
    }

    /// Replaces the metadata with headers: a single value becomes a string, several
    /// an array (Go's `MetadataStrings`).
    pub fn metadata_strings<K: Into<String>>(
        self,
        metadata: impl IntoIterator<Item = (K, Vec<String>)>,
    ) -> Self {
        let metadata = metadata
            .into_iter()
            .map(|(k, mut v)| {
                let value = if v.len() == 1 {
                    Value::String(v.remove(0))
                } else {
                    Value::from(v)
                };
                (k.into(), value)
            })
            .collect();
        self.metadata(metadata)
    }

    /// Adds one metadata entry.
    pub fn meta(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.part.metadata.insert(key.into(), value.into());
        self
    }

    /// The file name; only its last path component is kept (Go's `filepath.Base`).
    pub fn filename(mut self, filename: impl AsRef<str>) -> Self {
        let filename = filename.as_ref();
        let base = filename
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        self.part.filename = (!base.is_empty()).then(|| base.to_owned());
        self
    }

    /// The body: raw bytes (`Vec<u8>`, `String`, `bytes::Bytes`) or a value encoded
    /// by the part's media type when written.
    pub fn body<T: Any + Send + Sync>(self, body: T) -> Self {
        self.body_instance(Instance::new(body))
    }

    pub fn body_instance(mut self, body: Instance) -> Self {
        self.part.body = Some(body);
        self
    }

    /// The part. Fails with [`Error::Content`] when the media type is set but
    /// malformed (Go panics).
    pub fn build(self) -> Result<Part, Error> {
        if !self.part.media_type.is_empty() {
            parse_media_type(&self.part.media_type)?;
        }
        Ok(self.part)
    }
}

/// The parts of a message, by key, around an optional main part (Go's
/// `api.PartContainer`). Build one with [`read_builder`](PartContainer::read_builder)
/// or, to write it, [`write_builder`](PartContainer::write_builder).
///
/// Its body is the main part's body.
#[derive(Clone, Debug, Default)]
pub struct PartContainer {
    media_type: String,
    metadata: Metadata,
    parts: BTreeMap<String, Vec<Part>>,
    main: Option<Part>,
}

impl PartContainer {
    pub fn read_builder() -> ReadPartsBuilder {
        ReadPartsBuilder::default()
    }

    pub fn write_builder() -> WritePartsBuilder {
        WritePartsBuilder::default()
    }

    /// The parts other than the main part, by key (sorted, so written in a stable
    /// order).
    pub fn parts(&self) -> &BTreeMap<String, Vec<Part>> {
        &self.parts
    }

    /// The main part, usually the message payload.
    pub fn main_part(&self) -> Option<&Part> {
        self.main.as_ref()
    }

    /// The `Content-Type` to write it with: its media type (default
    /// `multipart/form-data`), with a random `boundary` unless it has one. Fails with
    /// [`Error::Content`] when the media type is malformed or isn't `multipart/*`.
    pub fn content_type(&self) -> Result<String, Error> {
        let content_type = with_boundary(&self.media_type)?;
        if parse_media_type(&content_type)?.type_() != mime::MULTIPART {
            return Err(Error::Content(format!(
                "multipart: {content_type:?} is not a multipart media type"
            )));
        }
        Ok(content_type)
    }
}

impl Content for PartContainer {
    fn media_type(&self) -> &str {
        &self.media_type
    }

    fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    fn body(&self) -> Option<&Instance> {
        self.main.as_ref().and_then(|main| main.body.as_ref())
    }
}

/// Builds a [`PartContainer`] that was read (Go's `api.ReadPartsBuilder`).
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct ReadPartsBuilder {
    container: PartContainer,
    error: Option<String>,
}

impl ReadPartsBuilder {
    /// The container's media type, e.g. the `Content-Type` it was read from.
    pub fn media_type(mut self, media_type: impl Into<String>) -> Self {
        self.container.media_type = media_type.into();
        self
    }

    pub fn metadata(mut self, metadata: Metadata) -> Self {
        self.container.metadata = metadata;
        self
    }

    pub fn main_part(mut self, main: Part) -> Self {
        self.container.main = Some(main);
        self
    }

    /// Adds `part` under `key`; parts with the same key are kept in order. An empty
    /// key makes [`build`](ReadPartsBuilder::build) fail (Go panics).
    pub fn add_part(mut self, key: impl Into<String>, part: Part) -> Self {
        let key = key.into();
        if key.is_empty() {
            self.error
                .get_or_insert_with(|| "part key cannot be empty".into());
        } else {
            self.container.parts.entry(key).or_default().push(part);
        }
        self
    }

    pub fn add_parts<K: Into<String>>(
        mut self,
        parts: impl IntoIterator<Item = (K, Vec<Part>)>,
    ) -> Self {
        for (key, set) in parts {
            let key = key.into();
            for part in set {
                self = self.add_part(key.clone(), part);
            }
        }
        self
    }

    /// The container. Fails with [`Error::Content`] for an empty part key.
    pub fn build(self) -> Result<PartContainer, Error> {
        match self.error {
            Some(error) => Err(Error::Content(error)),
            None => Ok(self.container),
        }
    }
}

/// Builds a [`PartContainer`] to write as a multipart body (Go's
/// `api.WritePartsBuilder`).
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct WritePartsBuilder {
    inner: ReadPartsBuilder,
}

impl WritePartsBuilder {
    /// The multipart media type: `form-data` (the default), `mixed`, ... with or
    /// without the `multipart/` prefix, optionally with a `boundary` and `start`.
    pub fn media_type(mut self, media_type: impl Into<String>) -> Self {
        self.inner = self.inner.media_type(media_type);
        self
    }

    pub fn metadata(mut self, metadata: Metadata) -> Self {
        self.inner = self.inner.metadata(metadata);
        self
    }

    pub fn main_part(mut self, main: Part) -> Self {
        self.inner = self.inner.main_part(main);
        self
    }

    pub fn add_part(mut self, key: impl Into<String>, part: Part) -> Self {
        self.inner = self.inner.add_part(key, part);
        self
    }

    pub fn add_parts<K: Into<String>>(
        mut self,
        parts: impl IntoIterator<Item = (K, Vec<Part>)>,
    ) -> Self {
        self.inner = self.inner.add_parts(parts);
        self
    }

    /// The container, with a `multipart/` media type and a random `boundary` unless
    /// one was given. Fails with [`Error::Content`] for an invalid media type or an
    /// empty part key.
    pub fn build(self) -> Result<PartContainer, Error> {
        let mut container = self.inner.build()?;
        let media_type = container.media_type.trim();
        let media_type = match media_type {
            "" => String::new(),
            mt if mt.to_ascii_lowercase().starts_with("multipart/") => mt.to_owned(),
            mt => format!("multipart/{mt}"),
        };
        container.media_type = with_boundary(&media_type)?;
        Ok(container)
    }
}
