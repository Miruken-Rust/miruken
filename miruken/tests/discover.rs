//! Link-time discovery replaces miruken-go's `go:generate miruken` registration.

#![cfg(feature = "discover")]

use std::sync::Arc;

use miruken::{block_on, handler, Setup};

struct Hello(&'static str);

#[derive(Default)]
struct Greeter;

#[handler]
impl Greeter {
    #[handles]
    fn hello(&self, msg: &Hello, punctuation: Arc<char>) -> String {
        format!("hello {}{}", msg.0, punctuation)
    }
}

#[derive(Default)]
struct Punctuation;

#[handler]
impl Punctuation {
    #[provides]
    fn bang(&self) -> char {
        '!'
    }
}

#[test]
fn discovers_annotated_handlers() {
    block_on(async {
        let ctx = Setup::new().discover().build();
        assert_eq!(
            ctx.request::<String>(&Hello("rust")).await.unwrap(),
            "hello rust!"
        );
    })
}
