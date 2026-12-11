//! Ports of miruken-go `test/options_test.go`: options merged across layers
//! (`Composer::with_options`, `Setup::with_options`), read with `Composer::options`
//! and injected with `FromOptions`.

#![allow(clippy::disallowed_names)]

mod common;

use common::*;
use miruken::{block_on, handler, FromOptions, Options, Setup};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Header {
    key: &'static str,
    value: &'static str,
}

fn header(key: &'static str, value: &'static str) -> Header {
    Header { key, value }
}

/// Go's `ServerOptions`. Go's `Url string` and `Timeout int` fill when zero; Rust
/// does the same for fields that equal their `Default`. `KeepAlive Option[bool]` is
/// an `Option<bool>` and `Headers []Header` a `Vec`, which appends.
#[derive(Clone, Debug, Default, PartialEq, Options)]
struct ServerOptions {
    url: String,
    timeout: u32,
    keep_alive: Option<bool>,
    headers: Vec<Header>,
}

fn sorted(mut headers: Vec<Header>) -> Vec<Header> {
    headers.sort_by_key(|h| h.key);
    headers
}

#[test]
fn inline() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://playsoccer.com".into(),
            timeout: 30,
            headers: vec![
                header("Content-Key", "application/json"),
                header("Content-Encoding", "compress"),
            ],
            ..Default::default()
        })
        .build();
    let options = ctx.options::<ServerOptions>().unwrap();
    assert_eq!(options.url, "https://playsoccer.com");
    assert_eq!(options.timeout, 30);
    assert_eq!(
        sorted(options.headers),
        sorted(vec![
            header("Content-Key", "application/json"),
            header("Content-Encoding", "compress"),
        ])
    );
}

/// Go's `InlineWithOptionsPtr` and `Creates`: Go accepts options by value or
/// pointer and can allocate the target; Rust options are values, and `options`
/// creates the merged value.
#[test]
fn creates() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://playsoccer.com".into(),
            timeout: 30,
            ..Default::default()
        })
        .build();
    let options: Option<ServerOptions> = ctx.options();
    let options = options.unwrap();
    assert_eq!(options.url, "https://playsoccer.com");
    assert_eq!(options.timeout, 30);
}

#[test]
fn merges_inline() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://playsoccer.com".into(),
            timeout: 30,
            ..Default::default()
        })
        .build();
    let mut options = ServerOptions {
        timeout: 60,
        ..Default::default()
    };
    assert!(ctx.options_into(&mut options));
    assert_eq!(options.url, "https://playsoccer.com");
    assert_eq!(options.timeout, 60);
}

#[test]
fn merges_create() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://playsoccer.com".into(),
            timeout: 30,
            ..Default::default()
        })
        .build();
    let mut options = ServerOptions {
        url: "https://improving.com".into(),
        ..Default::default()
    };
    assert!(ctx.options_into(&mut options));
    assert_eq!(options.url, "https://improving.com");
    assert_eq!(options.timeout, 30);
}

#[test]
fn combines() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://directv.com".into(),
            keep_alive: Some(true),
            ..Default::default()
        })
        .with_options(ServerOptions {
            timeout: 60,
            keep_alive: Some(false),
            ..Default::default()
        })
        .build();
    let options = ctx.options::<ServerOptions>().unwrap();
    assert_eq!(options.url, "https://directv.com");
    assert_eq!(options.timeout, 60);
    assert_eq!(options.keep_alive, Some(false));
}

#[test]
fn appends_slice() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://netflix.com".into(),
            headers: vec![
                header("Content-Key", "application/json"),
                header("Authorization", "Bearer j23j2eh323"),
            ],
            ..Default::default()
        })
        .with_options(ServerOptions {
            timeout: 100,
            headers: vec![header("Content-Encoding", "compress")],
            ..Default::default()
        })
        .build();
    let options = ctx.options::<ServerOptions>().unwrap();
    assert_eq!(options.url, "https://netflix.com");
    assert_eq!(options.timeout, 100);
    assert_eq!(
        sorted(options.headers),
        sorted(vec![
            header("Content-Key", "application/json"),
            header("Authorization", "Bearer j23j2eh323"),
            header("Content-Encoding", "compress"),
        ])
    );
}

/// Go's `NoMatch` and `NoMatchCreate`.
#[test]
fn no_match() {
    let ctx = Setup::new().build();
    assert_eq!(ctx.options::<ServerOptions>(), None);
    let mut options = ServerOptions::default();
    assert!(!ctx.options_into(&mut options));
    assert_eq!(options, ServerOptions::default());
}

#[derive(Clone, Debug, Default, Options)]
struct FooOptions {
    increment: u32,
}

/// Go's `FooOptionsHandler`.
#[derive(Default)]
struct FooOptionsHandler;

#[handler]
impl FooOptionsHandler {
    #[handles]
    fn foo(foo: &Foo, options: FromOptions<FooOptions>) {
        for _ in 0..options.increment {
            foo.inc();
        }
    }
}

#[test]
fn from_options() {
    let ctx = Setup::new()
        .handler::<FooOptionsHandler>()
        .with_options(FooOptions { increment: 2 })
        .build();
    let foo = Foo::default();
    block_on(ctx.command(&foo)).unwrap();
    assert_eq!(foo.count(), 2);
}

#[test]
fn from_options_per_call() {
    let ctx = Setup::new().handler::<FooOptionsHandler>().build();
    let foo = Foo::default();
    // No options: the binding does not apply.
    assert!(block_on(ctx.command(&foo)).is_err());
    block_on(ctx.with_options(FooOptions { increment: 3 }).command(&foo)).unwrap();
    assert_eq!(foo.count(), 3);
}

#[test]
fn optional_from_options() {
    #[derive(Default)]
    struct Optional;

    #[handler]
    impl Optional {
        #[handles]
        fn foo(foo: &Foo, options: Option<FromOptions<FooOptions>>) {
            let by = options.map_or(1, |o| o.increment);
            for _ in 0..by {
                foo.inc();
            }
        }
    }

    let ctx = Setup::new().handler::<Optional>().build();
    let foo = Foo::default();
    block_on(ctx.command(&foo)).unwrap();
    assert_eq!(foo.count(), 1);
    block_on(ctx.with_options(FooOptions { increment: 4 }).command(&foo)).unwrap();
    assert_eq!(foo.count(), 5);
}

#[test]
fn per_call_options_come_before_root_options() {
    let ctx = Setup::new()
        .with_options(ServerOptions {
            url: "https://root.com".into(),
            timeout: 10,
            ..Default::default()
        })
        .build();
    let options = ctx
        .with_options(ServerOptions {
            url: "https://call.com".into(),
            ..Default::default()
        })
        .options::<ServerOptions>()
        .unwrap();
    assert_eq!(options.url, "https://call.com");
    assert_eq!(options.timeout, 10);
    // The root context is unchanged.
    assert_eq!(
        ctx.options::<ServerOptions>().unwrap().url,
        "https://root.com"
    );
}

#[derive(Clone, Debug, Default, PartialEq, Options)]
struct Outer {
    #[options(nested)]
    server: ServerOptions,
    #[options(skip)]
    ignored: u32,
    name: Option<String>,
}

#[test]
fn nested_and_skipped_fields() {
    let mut into = Outer {
        server: ServerOptions {
            timeout: 5,
            ..Default::default()
        },
        ..Default::default()
    };
    into.merge(&Outer {
        server: ServerOptions {
            url: "https://nested.com".into(),
            timeout: 99,
            ..Default::default()
        },
        ignored: 7,
        name: Some("outer".into()),
    });
    assert_eq!(into.server.url, "https://nested.com");
    assert_eq!(into.server.timeout, 5);
    assert_eq!(into.ignored, 0);
    assert_eq!(into.name.as_deref(), Some("outer"));
}

#[derive(Clone, Debug, Default, PartialEq, Options)]
struct Tuple(Option<u8>, Vec<u8>);

#[test]
fn tuple_structs() {
    let mut into = Tuple(None, vec![1]);
    into.merge(&Tuple(Some(2), vec![3]));
    assert_eq!(into, Tuple(Some(2), vec![1, 3]));
}

// Go's `Errors/Nil Options` and `Errors/Not Struct Options` panic at runtime. In Rust
// they don't compile: `with_options(1)` fails the `Options` bound, and
// `#[derive(Options)]` on an enum is an error (`tests/ui/options_derive_enum.rs`).
