//! Writing and reading `multipart/*` bodies (Go's `api.MultipartMapper`).

use std::convert::Infallible;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use serde_json::Value;

use super::{
    canonical_header_key, is_json, new_header, parse_media_type, random_boundary, Content, Part,
    PartContainer,
};
use crate::api::json::Json;
use crate::{Error, Instance};

fn missing_boundary() -> Error {
    Error::Content("multipart: missing \"boundary\" parameter".into())
}

/// Go's `%q` for header parameters: quoted, with `"` and `\` escaped.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// A boundary Go's `multipart.Writer.SetBoundary` accepts: 1 to 70 characters
/// from RFC 2046's set, not ending in a space.
fn valid_boundary(boundary: &str) -> bool {
    (1..=70).contains(&boundary.len())
        && !boundary.ends_with(' ')
        && boundary
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "'()+_,-./:=? ".contains(c))
}

/// Encodes `container` as a `multipart/*` body (Go's `MultipartMapper.WriteParts`).
///
/// Returns the `Content-Type` to send (the container's media type, with a random
/// `boundary` added if it has none) and the body. The main part is written first
/// under the `start` parameter's key (default `main`), then the other parts in key
/// order. For `multipart/form-data` each part gets a `Content-Disposition` with its
/// key and file name; otherwise a `Content-ID` with its key and a
/// `Content-Filename`. Metadata the part already has wins.
///
/// Bodies of `Vec<u8>`, `String`, `&'static str` and `bytes::Bytes` are written as
/// they are. Other bodies are encoded by the part's media type: json media types
/// through `json` (a `serde_json::Value` as it is, anything else with
/// [`Json::to_vec_any`], so registered types only). Anything else fails with
/// [`Error::Content`], as does a media type that isn't `multipart/*`.
pub async fn write_multipart(
    container: &PartContainer,
    json: &Json<'_>,
) -> Result<(String, Vec<u8>), Error> {
    let mut content_type = match container.media_type().trim() {
        "" => "multipart/form-data".to_owned(),
        mt => mt.to_owned(),
    };
    let mut mt = parse_media_type(&content_type)?;
    if mt.type_() != mime::MULTIPART {
        return Err(Error::Content(format!(
            "multipart: {content_type:?} is not a multipart media type"
        )));
    }
    if mt.get_param(mime::BOUNDARY).is_none() {
        content_type = format!("{content_type}; boundary={}", random_boundary());
        mt = parse_media_type(&content_type)?;
    }
    let boundary = mt
        .get_param(mime::BOUNDARY)
        .map(|b| b.as_str().to_owned())
        .ok_or_else(missing_boundary)?;
    if !valid_boundary(&boundary) {
        return Err(Error::Content(format!(
            "multipart: invalid boundary {boundary:?}"
        )));
    }
    let start = mt.get_param("start").map_or("main", |s| s.as_str());
    let form_data = mt.subtype() == mime::FORM_DATA;

    let mut body = Vec::new();
    let mut first = true;
    let mut write = |key: &str, part: &Part, bytes: Vec<u8>| {
        if !first {
            body.extend_from_slice(b"\r\n");
        }
        first = false;
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        for (name, values) in part_header(key, part, form_data) {
            for value in values {
                body.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
            }
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&bytes);
    };
    if let Some(main) = container.main_part() {
        write(start, main, encode_body(main, json).await?);
    }
    for (key, set) in container.parts() {
        for part in set {
            write(key, part, encode_body(part, json).await?);
        }
    }
    if !first {
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((content_type, body))
}

/// The part's headers (Go's `addPart`).
fn part_header(
    key: &str,
    part: &Part,
    form_data: bool,
) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut header = new_header(part.metadata());
    if !part.media_type().is_empty() {
        header.insert("Content-Type".into(), vec![part.media_type().into()]);
    }
    let filename = part.filename();
    if form_data {
        header
            .entry("Content-Disposition".into())
            .or_insert_with(|| {
                vec![match filename {
                    Some(f) => format!("form-data; name={}; filename={}", quote(key), quote(f)),
                    None => format!("form-data; name={}", quote(key)),
                }]
            });
    } else {
        header
            .entry("Content-Id".into())
            .or_insert_with(|| vec![key.to_owned()]);
        if let Some(filename) = filename {
            header.insert("Content-Filename".into(), vec![filename.to_owned()]);
        }
    }
    header
}

async fn encode_body(part: &Part, json: &Json<'_>) -> Result<Vec<u8>, Error> {
    let Some(body) = part.body() else {
        return Ok(Vec::new());
    };
    if let Some(bytes) = body.get::<Vec<u8>>() {
        return Ok((*bytes).clone());
    }
    if let Some(text) = body.get::<String>() {
        return Ok(text.as_bytes().to_vec());
    }
    if let Some(text) = body.get::<&'static str>() {
        return Ok(text.as_bytes().to_vec());
    }
    if let Some(bytes) = body.get::<Bytes>() {
        return Ok(bytes.to_vec());
    }
    if is_json(part.media_type()) {
        if let Some(value) = body.get::<Value>() {
            return serde_json::to_vec(&*value).map_err(Error::failed);
        }
        return json.to_vec_any(body).await;
    }
    Err(Error::Content(format!(
        "multipart: can't encode a {} body as {:?}",
        body.type_name(),
        part.media_type()
    )))
}

/// Decodes a `multipart/*` body (Go's `MultipartMapper.Read`), given its
/// `Content-Type` with the `boundary`.
///
/// The main part is the one whose key is the `start` parameter, or the first part
/// without one. A part's key is its form field name, else its `Content-ID`, else
/// a generated one. Its metadata are its headers (canonical names; a repeated header
/// becomes an array) and its file name comes from `Content-Disposition` or
/// `Content-Filename`. A json main part is decoded with
/// [`Json::decode_slice_any`] (typed by its discriminator, else a
/// `serde_json::Value`); other bodies are kept as `Vec<u8>`.
///
/// Fails with [`Error::Content`] for a media type that isn't `multipart/*` or has
/// no boundary, and with [`Error::Failed`] for a malformed body.
pub async fn read_multipart(
    content_type: &str,
    body: impl Into<Bytes>,
    json: &Json<'_>,
) -> Result<PartContainer, Error> {
    let mt = parse_media_type(content_type)?;
    if mt.type_() != mime::MULTIPART {
        return Err(Error::Content(format!(
            "multipart: {content_type:?} is not a multipart media type"
        )));
    }
    let boundary = mt
        .get_param(mime::BOUNDARY)
        .map(|b| b.as_str().to_owned())
        .ok_or_else(missing_boundary)?;
    let start = mt.get_param("start").map(|s| s.as_str().to_owned());

    let body: Bytes = body.into();
    let stream = futures::stream::once(async move { Ok::<_, Infallible>(body) });
    let mut reader = multer::Multipart::new(stream, boundary);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());

    let mut builder = PartContainer::read_builder().media_type(content_type);
    let mut have_main = false;
    let mut i = 0usize;
    while let Some(field) = reader.next_field().await.map_err(Error::failed)? {
        let mut headers: Vec<(String, Vec<String>)> = Vec::new();
        for (name, value) in field.headers() {
            let name = canonical_header_key(name.as_str());
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            match headers.iter_mut().find(|(n, _)| *n == name) {
                Some((_, values)) => values.push(value),
                None => headers.push((name, vec![value])),
            }
        }
        let header = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n == name)
                .and_then(|(_, v)| v.first().cloned())
        };
        let media_type = header("Content-Type").unwrap_or_default();
        let filename = field
            .file_name()
            .map(str::to_owned)
            .or_else(|| header("Content-Filename"));
        let key = field
            .name()
            .map(str::to_owned)
            .or_else(|| header("Content-Id"))
            .unwrap_or_else(|| format!("{now}-{i}"));

        let mut part = Part::builder()
            .media_type(media_type.clone())
            .metadata_strings(headers.clone());
        if let Some(filename) = filename {
            part = part.filename(filename);
        }
        let bytes = field.bytes().await.map_err(Error::failed)?;

        let is_main = !have_main
            && match &start {
                None => i == 0,
                Some(start) => key == *start,
            };
        if is_main {
            if !bytes.is_empty() {
                let body = if is_json(&media_type) {
                    json.decode_slice_any(&bytes).await?
                } else {
                    Instance::new(bytes.to_vec())
                };
                part = part.body_instance(body);
            }
            builder = builder.main_part(part.build()?);
            have_main = true;
        } else {
            builder = builder.add_part(key, part.body(bytes.to_vec()).build()?);
        }
        i += 1;
    }
    builder.build()
}
