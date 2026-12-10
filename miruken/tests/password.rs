//! Port of miruken-go `security/password/test/login_test.go` (TASKS.md S7).
#![cfg(all(feature = "security", feature = "config"))]

use std::sync::Arc;

use miruken::config::{self, convert_slices, ValueProvider};
use miruken::security::login::{
    self, Flow, ModuleEntry, ModuleOptions, NameHandler, PasswordHandler,
};
use miruken::security::password::{self, Credentials, LoginModule, Password, Verifier};
use miruken::security::{Subject, User};
use miruken::{block_on, handler, Context, Setup};
use serde_json::{json, Value};

fn setup(config: Value) -> Context {
    Setup::new()
        .install(config::Feature::new(ValueProvider(config)))
        .install(password::Feature)
        .build()
}

/// `miruken.AddHandlers(handler, NameHandler{..}, PasswordHandler{..})`.
fn answering(ctx: &Context, name: &str, password: &str) -> Context {
    let child = ctx.child();
    child.add_handler(NameHandler::new(name));
    child.add_handler(PasswordHandler::new(password));
    child
}

fn json_config() -> Value {
    json!({
        "login": {
            "flow1": [{
                "module": "login.pwd",
                "options": { "credentials": { "user": "password" } }
            }]
        }
    })
}

/// Go's `ENV` case: `Login__Flow1__0__Options__Credentials__0__Username=user`, ...
fn env_config() -> Value {
    let mut env = json!({
        "Login": { "Flow1": { "0": {
            "Module": "login.pwd",
            "Options": { "Credentials": { "0": { "Username": "user", "Password": "password" } } }
        } } }
    });
    convert_slices(&mut env);
    env
}

fn login_succeeds(ctx: &Context, flow: &str) {
    let login = login::Context::from_config(flow);
    let subject = block_on(login.login(&answering(ctx, "user", "password"))).unwrap();
    assert!(subject.has_all(&[&User::new("user")]));
    assert_eq!(subject.credentials().len(), 1);
    assert!(subject.credential::<Password>().is_some());

    let subject = block_on(login.logout(ctx)).unwrap();
    assert!(subject.principals().is_empty());
    assert!(subject.credentials().is_empty());
}

fn login_fails(ctx: &Context, flow: &str) {
    let login = login::Context::from_config(flow);
    let subject = block_on(login.login(&answering(ctx, "user", "foo"))).unwrap();
    assert!(subject.principals().is_empty());
    assert!(subject.credentials().is_empty());
}

#[test]
fn json_login_succeeds() {
    login_succeeds(&setup(json_config()), "login.flow1");
}

#[test]
fn json_login_fails() {
    login_fails(&setup(json_config()), "login.flow1");
}

#[test]
fn env_login_succeeds() {
    login_succeeds(&setup(env_config()), "Login.Flow1");
}

#[test]
fn env_login_fails() {
    login_fails(&setup(env_config()), "Login.Flow1");
}

#[test]
fn missing_username_and_password() {
    let ctx = setup(json_config());
    let login = login::Context::from_config("login.flow1");
    let err = block_on(login.login(&ctx)).unwrap_err();
    assert_eq!(err.to_string(), "login failed: login: missing username");

    let child = ctx.child();
    child.add_handler(NameHandler::new("user"));
    let err = block_on(login.login(&child)).unwrap_err();
    assert_eq!(err.to_string(), "login failed: login: missing password");
}

#[test]
fn invalid_credentials_options() {
    let options = |credentials: Value| {
        ModuleOptions(
            json!({ "Credentials": credentials })
                .as_object()
                .unwrap()
                .clone(),
        )
    };
    let err = |credentials: Value| {
        LoginModule::from_options(&options(credentials), Vec::new())
            .unwrap_err()
            .to_string()
    };
    assert_eq!(err(json!(42)), "login: invalid credentials option");
    assert_eq!(err(json!([1])), "login: invalid credentials option");
    assert_eq!(err(json!({ " ": "pwd" })), "login: invalid username option");
    assert_eq!(err(json!({ "user": 3 })), "login: invalid password option");
    assert_eq!(
        err(json!({ "user": "  " })),
        "login: invalid password option"
    );
    assert_eq!(
        err(json!([{ "password": "pwd" }])),
        "login: invalid username option"
    );
    assert_eq!(
        err(json!([{ "username": "user" }])),
        "login: invalid password option"
    );
    assert!(LoginModule::from_options(
        &options(json!([{ "USERNAME": " user ", "Password": " pwd " }])),
        Vec::new()
    )
    .is_ok());
}

#[test]
fn credentials_verify() {
    let credentials = Credentials::new().with("user", "password");
    assert!(credentials.verify("user", b"password"));
    assert!(!credentials.verify("user", b"passwore"));
    assert!(!credentials.verify("user", b"pass"));
    assert!(!credentials.verify("other", b"password"));
    assert!(!format!("{credentials:?}").contains("password"));
    assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
}

/// A verifier provided by the application, injected into the module.
#[derive(Default)]
struct Verifiers;

#[handler]
impl Verifiers {
    #[provides]
    fn verifier() -> Arc<dyn Verifier> {
        Arc::new(Credentials::from_iter([("admin", "secret")]))
    }
}

#[test]
fn uses_provided_verifiers() {
    let ctx = Setup::new()
        .install(password::Feature)
        .handler::<Verifiers>()
        .build();
    let login = login::Context::new(Flow(vec![ModuleEntry::new(password::MODULE)])).unwrap();
    let subject = block_on(login.login(&answering(&ctx, "admin", "secret"))).unwrap();
    assert!(subject.has_all(&[&User::new("admin")]));
}

#[test]
fn module_runs_alone() {
    use miruken::security::login::Module;
    let ctx = Setup::new()
        .instance(NameHandler::new("user"))
        .instance(PasswordHandler::new("password"))
        .build();
    let module = LoginModule::new(vec![Arc::new(Credentials::new().with("user", "password"))]);
    let subject = Subject::new();
    block_on(module.login(&subject, &ctx)).unwrap();
    assert!(subject.authenticated());
    block_on(module.logout(&subject, &ctx)).unwrap();
    assert!(!subject.authenticated());
}
