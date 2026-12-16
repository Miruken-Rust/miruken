//! The `content` feature: media types and parts (TASKS.md P1), the multipart writer
//! (P2) and reader (P3), ports of Go's `api/{mime,parts,multipart}.go`.
#![cfg(feature = "content")]

use miruken::api::content::{
    canonical_header_key, format_media_type, is_json, new_header, parse_media_type, read_multipart,
    write_multipart, Content, Metadata, Part, PartContainer,
};
use miruken::api::json::{self, Json};
use miruken::{block_on, Context, Error, Setup};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct CreateAvatar {
    user: String,
    size: u32,
}

fn setup() -> Context {
    Setup::new()
        .install(json::Feature::new().register::<CreateAvatar>("test.CreateAvatar"))
        .build()
}

fn png() -> Vec<u8> {
    vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 1, 2]
}

// --- P1: media types --------------------------------------------------------------

#[test]
fn parses_media_types_with_parameters() {
    let mt = parse_media_type("multipart/Mixed; boundary=\"abc def\"; start=main").unwrap();
    assert_eq!(mt.essence_str(), "multipart/mixed");
    assert_eq!(mt.get_param("boundary").unwrap().as_str(), "abc def");
    assert_eq!(mt.get_param("start").unwrap().as_str(), "main");

    let err = parse_media_type("not a media type").unwrap_err();
    assert!(matches!(err, Error::Content(_)));
    assert!(err
        .to_string()
        .starts_with("invalid media type \"not a media type\""));
}

#[test]
fn formats_media_types() {
    assert_eq!(
        format_media_type("Application/JSON", [("Charset", "utf-8")]).unwrap(),
        "application/json; charset=utf-8"
    );
    assert_eq!(
        format_media_type("text/plain", [("title", "say \"hi\"")]).unwrap(),
        r#"text/plain; title="say \"hi\"""#
    );
    assert_eq!(
        format_media_type("image/png", Vec::<(&str, &str)>::new()).unwrap(),
        "image/png"
    );
    assert!(format_media_type("text/plain", [("bad name", "x")]).is_err());
    assert!(format_media_type("nope", [("a", "b")]).is_err());

    // Formatting what was parsed round-trips.
    let mt = parse_media_type("multipart/mixed; start=main; boundary=\"a b\"").unwrap();
    let params = mt.params().map(|(k, v)| (k.as_str(), v.as_str()));
    let again = format_media_type(mt.essence_str(), params).unwrap();
    assert_eq!(again, "multipart/mixed; boundary=\"a b\"; start=main");
}

#[test]
fn recognizes_json_media_types() {
    assert!(is_json("application/json"));
    assert!(is_json("application/json; charset=utf-8"));
    assert!(is_json("application/problem+json"));
    assert!(!is_json("text/plain"));
    assert!(!is_json(""));
}

#[test]
fn builds_headers_from_metadata() {
    assert_eq!(canonical_header_key("content-ID"), "Content-Id");
    assert_eq!(canonical_header_key("x-request-id"), "X-Request-Id");
    let metadata: Metadata = [
        ("x-tags".to_owned(), json!(["a", "b"])),
        ("x-count".to_owned(), json!(3)),
        ("x-name".to_owned(), json!("value")),
        ("x-none".to_owned(), Value::Null),
    ]
    .into_iter()
    .collect();
    let header = new_header(&metadata);
    assert_eq!(header["X-Tags"], ["a", "b"]);
    assert_eq!(header["X-Count"], ["3"]);
    assert_eq!(header["X-Name"], ["value"]);
    assert!(!header.contains_key("X-None"));
}

// --- P1: parts ----------------------------------------------------------------------

#[test]
fn builds_parts() {
    let part = Part::builder()
        .media_type("image/png")
        .meta("x-origin", "camera")
        .filename("C:\\photos/me.png")
        .body(png())
        .build()
        .unwrap();
    assert_eq!(part.media_type(), "image/png");
    assert_eq!(part.filename(), Some("me.png"));
    assert_eq!(part.metadata()["x-origin"], "camera");
    assert_eq!(*part.body().unwrap().get::<Vec<u8>>().unwrap(), png());

    let part = Part::builder()
        .metadata_strings([
            ("One", vec!["1".to_owned()]),
            ("Many", vec!["a".to_owned(), "b".to_owned()]),
        ])
        .build()
        .unwrap();
    assert_eq!(part.metadata()["One"], "1");
    assert_eq!(part.metadata()["Many"], json!(["a", "b"]));
    assert!(part.body().is_none());
    assert_eq!(part.filename(), None);

    let err = Part::builder().media_type("garbage").build().unwrap_err();
    assert!(matches!(err, Error::Content(_)));
}

#[test]
fn builds_containers() {
    let main = Part::builder()
        .media_type("application/json")
        .body(CreateAvatar {
            user: "ann".into(),
            size: 64,
        })
        .build()
        .unwrap();
    let photo = || {
        Part::builder()
            .media_type("image/png")
            .body(png())
            .build()
            .unwrap()
    };
    let container = PartContainer::read_builder()
        .main_part(main)
        .add_part("photo", photo())
        .add_parts([("photo", vec![photo()]), ("thumb", vec![photo()])])
        .build()
        .unwrap();
    assert_eq!(container.parts()["photo"].len(), 2);
    assert_eq!(container.parts()["thumb"].len(), 1);
    assert!(container.body().unwrap().is::<CreateAvatar>());
    assert_eq!(container.media_type(), "");

    let err = PartContainer::read_builder()
        .add_part("", photo())
        .build()
        .unwrap_err();
    assert_eq!(err.to_string(), "part key cannot be empty");
}

#[test]
fn write_builder_defaults_to_form_data_with_a_boundary() {
    let container = PartContainer::write_builder().build().unwrap();
    let mt = parse_media_type(container.media_type()).unwrap();
    assert_eq!(mt.essence_str(), "multipart/form-data");
    assert_eq!(mt.get_param("boundary").unwrap().as_str().len(), 60);

    let other = PartContainer::write_builder().build().unwrap();
    assert_ne!(container.media_type(), other.media_type());

    let mixed = PartContainer::write_builder()
        .media_type("mixed; boundary=xyz")
        .build()
        .unwrap();
    assert_eq!(mixed.media_type(), "multipart/mixed; boundary=xyz");

    let related = PartContainer::write_builder()
        .media_type("multipart/related")
        .build()
        .unwrap();
    assert!(related
        .media_type()
        .starts_with("multipart/related; boundary="));

    assert!(PartContainer::write_builder()
        .media_type("bad type here")
        .build()
        .is_err());
}

// --- P2: writer -----------------------------------------------------------------------

fn avatar_container(media_type: &str) -> PartContainer {
    PartContainer::write_builder()
        .media_type(media_type)
        .main_part(
            Part::builder()
                .media_type("application/json")
                .body(CreateAvatar {
                    user: "ann".into(),
                    size: 64,
                })
                .build()
                .unwrap(),
        )
        .add_part(
            "photo",
            Part::builder()
                .media_type("image/png")
                .filename("me.png")
                .body(png())
                .build()
                .unwrap(),
        )
        .add_part(
            "note",
            Part::builder()
                .media_type("text/plain")
                .meta("x-lang", "en")
                .body("hello".to_owned())
                .build()
                .unwrap(),
        )
        .build()
        .unwrap()
}

#[test]
fn writes_form_data() {
    let ctx = setup();
    let container = avatar_container("form-data; boundary=BOUNDARY");
    let (content_type, body) = block_on(write_multipart(&container, &Json::new(&ctx))).unwrap();
    assert_eq!(content_type, "multipart/form-data; boundary=BOUNDARY");

    let mut expected = Vec::new();
    expected.extend_from_slice(
        b"--BOUNDARY\r\n\
          Content-Disposition: form-data; name=\"main\"\r\n\
          Content-Type: application/json\r\n\r\n\
          {\"@type\":\"test.CreateAvatar\",\"user\":\"ann\",\"size\":64}\r\n\
          --BOUNDARY\r\n\
          Content-Disposition: form-data; name=\"note\"\r\n\
          Content-Type: text/plain\r\n\
          X-Lang: en\r\n\r\n\
          hello\r\n\
          --BOUNDARY\r\n\
          Content-Disposition: form-data; name=\"photo\"; filename=\"me.png\"\r\n\
          Content-Type: image/png\r\n\r\n",
    );
    expected.extend_from_slice(&png());
    expected.extend_from_slice(b"\r\n--BOUNDARY--\r\n");
    assert_eq!(
        String::from_utf8_lossy(&body),
        String::from_utf8_lossy(&expected)
    );
}

#[test]
fn writes_mixed_with_content_ids() {
    let ctx = setup();
    let container = avatar_container("mixed; boundary=b1; start=payload");
    let (_, body) = block_on(write_multipart(&container, &Json::new(&ctx))).unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(
        text.starts_with("--b1\r\nContent-Id: payload\r\nContent-Type: application/json\r\n\r\n")
    );
    assert!(text.contains(
        "--b1\r\nContent-Filename: me.png\r\nContent-Id: photo\r\nContent-Type: image/png\r\n\r\n"
    ));
    assert!(!text.contains("Content-Disposition"));
    assert!(text.ends_with("\r\n--b1--\r\n"));
}

#[test]
fn writes_json_values_and_empty_containers() {
    let ctx = setup();
    let container = PartContainer::write_builder()
        .media_type("mixed; boundary=b")
        .add_part(
            "data",
            Part::builder()
                .media_type("application/json")
                .body(json!({ "a": 1 }))
                .build()
                .unwrap(),
        )
        .build()
        .unwrap();
    let (_, body) = block_on(write_multipart(&container, &Json::new(&ctx))).unwrap();
    assert!(String::from_utf8_lossy(&body).contains("\r\n\r\n{\"a\":1}\r\n--b--"));

    let empty = PartContainer::write_builder()
        .media_type("mixed; boundary=b")
        .build()
        .unwrap();
    let (_, body) = block_on(write_multipart(&empty, &Json::new(&ctx))).unwrap();
    assert_eq!(body, b"--b--\r\n");
}

#[test]
fn write_errors() {
    let ctx = setup();
    let json = Json::new(&ctx);

    // A container that wasn't built for writing gets a boundary.
    let read = PartContainer::read_builder()
        .media_type("multipart/mixed")
        .build()
        .unwrap();
    let (content_type, _) = block_on(write_multipart(&read, &json)).unwrap();
    assert!(content_type.starts_with("multipart/mixed; boundary="));

    let not_multipart = PartContainer::read_builder()
        .media_type("application/json")
        .build()
        .unwrap();
    let err = block_on(write_multipart(&not_multipart, &json)).unwrap_err();
    assert!(matches!(err, Error::Content(_)));

    let bad_boundary = PartContainer::read_builder()
        .media_type("multipart/mixed; boundary=\"a\tb\"")
        .build()
        .unwrap();
    assert!(block_on(write_multipart(&bad_boundary, &json)).is_err());

    #[derive(Debug)]
    struct Opaque;
    let unencodable = PartContainer::write_builder()
        .add_part(
            "x",
            Part::builder()
                .media_type("application/octet-stream")
                .body(Opaque)
                .build()
                .unwrap(),
        )
        .build()
        .unwrap();
    let err = block_on(write_multipart(&unencodable, &json)).unwrap_err();
    assert!(err.to_string().contains("can't encode"));
}

// --- P3: reader -----------------------------------------------------------------------

#[test]
fn round_trips_form_data() {
    let ctx = setup();
    let json = Json::new(&ctx);
    let (content_type, body) =
        block_on(write_multipart(&avatar_container("form-data"), &json)).unwrap();
    let read = block_on(read_multipart(&content_type, body, &json)).unwrap();

    assert_eq!(read.media_type(), content_type);
    let main = read.main_part().unwrap();
    assert_eq!(main.media_type(), "application/json");
    assert_eq!(
        *read.body().unwrap().get::<CreateAvatar>().unwrap(),
        CreateAvatar {
            user: "ann".into(),
            size: 64
        }
    );

    let photo = &read.parts()["photo"][0];
    assert_eq!(photo.media_type(), "image/png");
    assert_eq!(photo.filename(), Some("me.png"));
    assert_eq!(*photo.body().unwrap().get::<Vec<u8>>().unwrap(), png());

    let note = &read.parts()["note"][0];
    assert_eq!(note.metadata()["X-Lang"], "en");
    assert_eq!(&*note.body().unwrap().get::<Vec<u8>>().unwrap(), b"hello");
    assert_eq!(read.parts().len(), 2);
}

#[test]
fn round_trips_mixed_with_start() {
    let ctx = setup();
    let json = Json::new(&ctx);
    let container = avatar_container("mixed; boundary=xyz; start=payload");
    let (content_type, body) = block_on(write_multipart(&container, &json)).unwrap();
    let read = block_on(read_multipart(&content_type, body, &json)).unwrap();
    assert!(read.body().unwrap().is::<CreateAvatar>());
    assert_eq!(
        read.main_part().unwrap().metadata()["Content-Id"],
        "payload"
    );
    let photo = &read.parts()["photo"][0];
    assert_eq!(photo.filename(), Some("me.png"));
}

#[test]
fn reads_a_handwritten_body() {
    let ctx = setup();
    let json = Json::new(&ctx);
    // The main part is named by `start`, so the first part is an ordinary one.
    let body = "--frontier\r\n\
                Content-Type: text/plain\r\n\r\n\
                first\r\n\
                --frontier\r\n\
                Content-ID: doc\r\n\
                Content-Type: application/json\r\n\r\n\
                {\"title\": \"untyped\"}\r\n\
                --frontier\r\n\
                Content-Disposition: attachment; filename=\"report.csv\"\r\n\
                Content-Type: text/csv\r\n\r\n\
                a,b\r\n\
                --frontier--\r\n";
    let read = block_on(read_multipart(
        "multipart/related; boundary=frontier; start=doc",
        body.as_bytes().to_vec(),
        &json,
    ))
    .unwrap();
    // No discriminator: the main part decodes as a `serde_json::Value`.
    assert_eq!(
        *read.body().unwrap().get::<Value>().unwrap(),
        json!({ "title": "untyped" })
    );
    // Parts without a name or Content-ID get generated keys.
    assert_eq!(read.parts().len(), 2);
    let mut parts: Vec<&Part> = read.parts().values().flatten().collect();
    parts.sort_by_key(|p| p.media_type().to_owned());
    assert_eq!(parts[0].filename(), Some("report.csv"));
    assert_eq!(
        &*parts[1].body().unwrap().get::<Vec<u8>>().unwrap(),
        b"first"
    );
}

#[test]
fn reads_an_empty_main_part() {
    let ctx = setup();
    let body = "--b\r\nContent-Type: application/json\r\n\r\n\r\n--b--\r\n";
    let read = block_on(read_multipart(
        "multipart/mixed; boundary=b",
        body.as_bytes().to_vec(),
        &Json::new(&ctx),
    ))
    .unwrap();
    assert!(read.main_part().is_some());
    assert!(read.body().is_none());
}

#[test]
fn read_errors() {
    let ctx = setup();
    let json = Json::new(&ctx);
    let err = block_on(read_multipart("multipart/mixed", Vec::new(), &json)).unwrap_err();
    assert_eq!(err.to_string(), "multipart: missing \"boundary\" parameter");

    let err = block_on(read_multipart("text/plain", Vec::new(), &json)).unwrap_err();
    assert!(matches!(err, Error::Content(_)));

    let err = block_on(read_multipart(
        "multipart/mixed; boundary=b",
        b"--b\r\nContent-Type: text/plain\r\n\r\nno end".to_vec(),
        &json,
    ))
    .unwrap_err();
    assert!(matches!(err, Error::Content(_)));

    // A json main part with an unknown discriminator fails like json does.
    let body = "--b\r\nContent-Type: application/json\r\n\r\n{\"@type\":\"nope\"}\r\n--b--\r\n";
    let err = block_on(read_multipart(
        "multipart/mixed; boundary=b",
        body.as_bytes().to_vec(),
        &json,
    ))
    .unwrap_err();
    assert!(matches!(err, Error::Json(_)));
}

// ================================================================ map formats

#[test]
fn multipart_formats_are_mapped() {
    use miruken::api::content::media_type_format;
    use miruken::api::Message;
    use miruken::maps::{Direction, Format};

    let ctx = Setup::new().install(json::Feature::new()).build();
    let part = Part::builder()
        .media_type("image/png")
        .body(vec![1u8, 2])
        .build()
        .unwrap();
    let container = PartContainer::write_builder()
        .add_part("photo", part)
        .build()
        .unwrap();
    let to = media_type_format("multipart/mixed; boundary=xyz", Direction::To).unwrap();

    // The format decides the subtype and the boundary, for a container or a message of it.
    let body: Vec<u8> = block_on(ctx.map_to(&container, to.clone())).unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(text.starts_with("--xyz\r\n"), "{text}");
    assert!(text.contains("Content-Id: photo\r\n"), "{text}");
    let same: Vec<u8> = block_on(ctx.map_to(&Message::new(container), to.clone())).unwrap();
    assert_eq!(same, body);

    let message: Message = block_on(ctx.map_from(&body, to.flip_direction())).unwrap();
    let read = message.get::<PartContainer>().unwrap();
    // Without a `start`, the first part is the main one.
    let photo = read.body().unwrap();
    assert_eq!(*photo.get::<Vec<u8>>().unwrap(), [1, 2]);

    // No boundary, other messages, and wildcards.
    let bare = Format::to("multipart/mixed");
    let error = block_on(ctx.map_to::<Vec<u8>>(read, bare)).unwrap_err();
    assert!(matches!(error, Error::Content(_)), "{error}");
    for (message, format) in [
        (Message::new(1u32), to),
        (Message::new(read.clone()), Format::to("*")),
    ] {
        let result = block_on(ctx.map_to::<Vec<u8>>(&message, format));
        assert!(result.is_err());
    }
}

/// Go's `MultipartMapper` maps the bodies of parts by their media type.
#[test]
fn part_bodies_are_mapped_by_their_media_type() {
    use miruken::api::Message;
    use miruken::handler;

    #[derive(Debug, PartialEq)]
    struct Pair(String, String);

    #[derive(Default)]
    struct PairText;

    #[handler]
    impl PairText {
        #[maps(to = "text/plain")]
        fn write(message: &Message) -> Option<Vec<u8>> {
            let Pair(a, b) = message.get()?;
            Some(format!("{a}={b}").into_bytes())
        }

        #[allow(clippy::ptr_arg)]
        #[maps(from = "text/plain")]
        fn read(body: &Vec<u8>) -> Result<Message, Error> {
            let text = String::from_utf8(body.clone()).map_err(Error::failed)?;
            let (a, b) = text
                .split_once('=')
                .ok_or_else(|| Error::Invalid("not a pair".into()))?;
            Ok(Message::new(Pair(a.into(), b.into())))
        }
    }

    let ctx = Setup::new()
        .install(json::Feature::new())
        .handler::<PairText>()
        .build();
    let json = Json::new(&ctx);
    let part = |body: Pair| {
        Part::builder()
            .media_type("text/plain; charset=utf-8")
            .body(body)
            .build()
            .unwrap()
    };
    let container = PartContainer::write_builder()
        .media_type("mixed")
        .main_part(part(Pair("a".into(), "b".into())))
        .add_part("other", part(Pair("c".into(), "d".into())))
        .build()
        .unwrap();
    let (content_type, body) = block_on(write_multipart(&container, &json)).unwrap();
    let read = block_on(read_multipart(&content_type, body, &json)).unwrap();
    assert_eq!(
        *read.body().unwrap().get::<Pair>().unwrap(),
        Pair("a".into(), "b".into())
    );
    // Only the main part is decoded.
    let other = read.parts()["other"][0].body().unwrap();
    assert_eq!(*other.get::<Vec<u8>>().unwrap(), b"c=d");

    let read = |media_type: &str, body: &str| {
        let body = format!("--b\r\nContent-Type: {media_type}\r\n\r\n{body}\r\n--b--\r\n");
        block_on(read_multipart("multipart/mixed; boundary=b", body, &json))
    };
    // A failing mapper fails the read; without a mapper the bytes are kept.
    let err = read("text/plain", "nothing").unwrap_err();
    assert_eq!(err.to_string(), "not a pair");
    for media_type in ["text/csv", "multipart/mixed; boundary=c"] {
        let read = read(media_type, "x").unwrap();
        let body = read.body().unwrap().get::<Vec<u8>>().unwrap();
        assert_eq!(*body, b"x", "{media_type}");
    }
}
