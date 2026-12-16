//! W4: the `MessageSchema` metadata `#[handler]` attaches to `#[handles]` bindings.
#![cfg(feature = "openapi")]

use miruken::api::schema::{MessageSchema, ResponseSchema};
use miruken::{handler, handles, Describe, Effects, Error, HandleResult, Instance};
use schemars::JsonSchema;

#[derive(JsonSchema)]
struct Ask {}
#[derive(JsonSchema)]
struct Answer {}
/// Has no schema.
struct Opaque;

#[derive(Default)]
struct Handlers;

#[handler]
impl Handlers {
    #[handles]
    fn plain(_: &Ask) -> Answer {
        Answer {}
    }
    #[handles]
    async fn wrapped(_: &Ask) -> Result<Option<Answer>, Error> {
        Ok(None)
    }
    #[handles]
    fn effects(_: &Ask) -> Effects<Answer> {
        Effects::new(Answer {})
    }
    #[handles]
    fn list(_: &Ask) -> Vec<Answer> {
        Vec::new()
    }
    #[handles]
    fn command(_: &Ask) {}
    #[handles]
    fn result(_: &Ask) -> HandleResult {
        HandleResult::HANDLED
    }
    #[handles]
    fn fallible(_: &Ask) -> Result<(), Error> {
        Ok(())
    }
    #[handles]
    fn opaque_response(_: &Ask) -> Opaque {
        Opaque
    }
    #[handles]
    fn opaque_list(_: &Ask) -> Vec<Opaque> {
        Vec::new()
    }
    #[handles]
    fn instance(_: &Ask) -> Instance {
        Instance::new(Answer {})
    }
    #[handles]
    fn opaque_request(_: &Opaque) -> Answer {
        Answer {}
    }
    #[handles]
    fn anything(_: &dyn std::any::Any) -> HandleResult {
        HandleResult::NOT_HANDLED
    }
    #[provides]
    fn answer() -> Answer {
        Answer {}
    }
}

#[test]
fn handles_bindings_carry_their_schemas() {
    let handler = Handlers::describe();
    let describe = |name: &str| {
        let binding = handler
            .bindings()
            .iter()
            .find(|b| b.name() == name)
            .unwrap();
        binding.metadata::<MessageSchema>().map(|schema| {
            assert!(schema.request().is::<Ask>(), "{name}");
            match schema.response() {
                ResponseSchema::None => "none",
                ResponseSchema::Type(t) if t.is::<Answer>() => "answer",
                ResponseSchema::Type(t) if t.is::<Vec<Answer>>() => "answers",
                ResponseSchema::Unknown(_) => "unknown",
                other => panic!("{name}: {other:?}"),
            }
        })
    };
    for (name, expected) in [
        ("plain", Some("answer")),
        ("wrapped", Some("answer")),
        ("effects", Some("answer")),
        ("list", Some("answers")),
        ("command", Some("none")),
        ("result", Some("none")),
        ("fallible", Some("none")),
        ("opaque_response", Some("unknown")),
        ("opaque_list", Some("unknown")),
        ("instance", Some("unknown")),
        ("opaque_request", None),
        ("anything", None),
        ("answer", None),
        ("constructor", None),
    ] {
        assert_eq!(describe(name), expected, "{name}");
    }
}

#[handles]
fn free(_: &Ask) -> Answer {
    Answer {}
}

#[test]
fn free_functions_too() {
    let handler = free::describe();
    let schema = handler.bindings()[0].metadata::<MessageSchema>().unwrap();
    assert!(schema.request().type_name().ends_with("::Ask"));
    let mut generator = schemars::SchemaGenerator::default();
    let reference = schema.request().schema(&mut generator).to_value();
    assert!(reference["$ref"].as_str().unwrap().ends_with("/Ask"));
}
