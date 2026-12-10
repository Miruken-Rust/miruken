//! The `security` login context (TASKS.md S5) and a port of miruken-go
//! `security/login/test/login_test.go` (S6).
#![cfg(feature = "security")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use miruken::security::login::{
    self, AnyModule, Flow, Module, ModuleEntry, ModuleOptions, NameCallback, PasswordCallback,
};
use miruken::security::{Subject, User};
use miruken::{block_on, handler, Composer, Context, Error, Setup};
use serde_json::Value;

/// Go's `MyCallbackHandler`: answers both the name and the password callbacks.
#[derive(Debug)]
struct MyCallbackHandler {
    name: String,
    password: Vec<u8>,
}

impl MyCallbackHandler {
    fn new(name: &str, password: &str) -> Self {
        MyCallbackHandler {
            name: name.into(),
            password: password.into(),
        }
    }
}

#[handler(no_constructor)]
impl MyCallbackHandler {
    #[handles]
    fn name(&self, cb: &NameCallback) {
        cb.set_name(self.name.clone());
    }

    #[handles]
    fn password(&self, cb: &PasswordCallback) {
        cb.set_password(self.password.clone());
    }
}

/// Go's `MyLoginModule`: asks for a user name and password, with a `debug` option
/// given as a bool or a string.
struct MyLoginModule {
    user: Mutex<Option<User>>,
    debug: bool,
}

impl Module for MyLoginModule {
    async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        let name = NameCallback::new("user name: ", "");
        composer
            .command(&name)
            .await
            .map_err(|_| Error::Invalid("username unavailable".into()))?;
        let name = name.name().unwrap_or_default();
        if name != "test" {
            return Err(Error::Invalid("incorrect username".into()));
        }
        let password = PasswordCallback::new("password: ", false);
        composer
            .command(&password)
            .await
            .map_err(|_| Error::Invalid("password unavailable".into()))?;
        let correct = password.password().as_deref() == Some(&b"password"[..]);
        password.clear_password();
        if !correct {
            return Err(Error::Invalid("incorrect password".into()));
        }
        if self.debug {
            println!("\t[MyLoginModule] username: {name}");
        }
        let user = User::new(name);
        subject.add_principal(user.clone());
        *self.user.lock().unwrap() = Some(user);
        Ok(())
    }

    async fn logout(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
        if let Some(user) = self.user.lock().unwrap().take() {
            subject.remove_principals(&[&user]);
        }
        Ok(())
    }
}

/// Go's `FailLoginModule`.
struct FailLoginModule;

impl Module for FailLoginModule {
    async fn login(&self, _: &Subject, _: &Composer) -> Result<(), Error> {
        Err(Error::Invalid("idp not responding".into()))
    }

    async fn logout(&self, _: &Subject, _: &Composer) -> Result<(), Error> {
        Ok(())
    }
}

/// Records the order of logins and logouts.
struct Recorder {
    name: &'static str,
    log: Arc<Mutex<Vec<String>>>,
}

impl Module for Recorder {
    async fn login(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
        self.log
            .lock()
            .unwrap()
            .push(format!("login {}", self.name));
        subject.add_principal(User::new(self.name));
        Ok(())
    }

    async fn logout(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
        self.log
            .lock()
            .unwrap()
            .push(format!("logout {}", self.name));
        subject.remove_principals(&[&User::new(self.name)]);
        Ok(())
    }
}

static CREATED: AtomicUsize = AtomicUsize::new(0);

/// The module factories: Go's `creates.It `key:"my"`` constructors.
#[derive(Default)]
struct Modules {
    log: Arc<Mutex<Vec<String>>>,
}

#[handler]
impl Modules {
    #[creates(key = "my")]
    fn my(options: Arc<ModuleOptions>) -> Result<AnyModule, Error> {
        CREATED.fetch_add(1, Ordering::SeqCst);
        let debug = match options.get_ignore_case("debug") {
            None => false,
            Some(Value::Bool(debug)) => *debug,
            Some(Value::String(debug)) => debug
                .parse()
                .map_err(|_| Error::Invalid(format!("invalid \"debug\" option: {debug}")))?,
            Some(other) => {
                return Err(Error::Invalid(format!(
                    "unrecognized \"debug\" option: {other}"
                )))
            }
        };
        Ok(AnyModule::new(MyLoginModule {
            user: Mutex::new(None),
            debug,
        }))
    }

    #[creates(key = "fail")]
    fn fail() -> AnyModule {
        AnyModule::new(FailLoginModule)
    }

    #[creates(key = "first")]
    fn first(&self) -> AnyModule {
        AnyModule::new(Recorder {
            name: "first",
            log: self.log.clone(),
        })
    }

    #[creates(key = "second")]
    fn second(&self) -> AnyModule {
        AnyModule::new(Recorder {
            name: "second",
            log: self.log.clone(),
        })
    }
}

fn setup() -> Context {
    Setup::new().handler::<Modules>().build()
}

/// `miruken.AddHandlers(handler, ch)`: a child context with the callback handler.
fn with_callbacks(ctx: &Context, name: &str, password: &str) -> Context {
    let child = ctx.child();
    child.add_handler(MyCallbackHandler::new(name, password));
    child
}

fn flow(modules: &[&str]) -> Flow {
    modules.iter().map(|m| ModuleEntry::new(*m)).collect()
}

// --- S5: the login context -------------------------------------------------------

#[test]
fn rolls_back_succeeded_modules_in_reverse_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let ctx = Setup::new().instance(Modules { log: log.clone() }).build();
    let login = login::Context::new(flow(&["first", "second", "fail"])).unwrap();
    let err = block_on(login.login(&ctx)).unwrap_err();
    assert!(matches!(&err, Error::LoginFailed(cause) if matches!(**cause, Error::Invalid(_))));
    assert_eq!(err.to_string(), "login failed: idp not responding");
    assert_eq!(
        *log.lock().unwrap(),
        [
            "login first",
            "login second",
            "logout second",
            "logout first"
        ]
    );
    assert!(login.subject().is_none());
}

#[test]
fn logout_runs_every_module_in_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let ctx = Setup::new().instance(Modules { log: log.clone() }).build();
    let login = login::Context::new(flow(&["first", "second"])).unwrap();
    let subject = block_on(login.login(&ctx)).unwrap();
    assert!(subject.has_all(&[&User::new("first"), &User::new("second")]));
    let out = block_on(login.logout(&ctx)).unwrap();
    assert!(Arc::ptr_eq(&subject, &out));
    assert!(!out.authenticated());
    assert_eq!(
        *log.lock().unwrap(),
        [
            "login first",
            "login second",
            "logout first",
            "logout second"
        ]
    );
    assert!(login.subject().is_none());
}

#[test]
fn login_caches_the_subject_and_modules() {
    let ctx = setup();
    let login = login::Context::new(flow(&["my"])).unwrap();
    let before = CREATED.load(Ordering::SeqCst);
    let callbacks = with_callbacks(&ctx, "test", "password");
    let first = block_on(login.login(&callbacks)).unwrap();
    let again = block_on(login.login(&callbacks)).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert!(Arc::ptr_eq(&first, &login.subject().unwrap()));

    // Logging out and in again reuses the modules but makes a new subject.
    block_on(login.logout(&ctx)).unwrap();
    let next = block_on(login.login(&callbacks)).unwrap();
    assert!(!Arc::ptr_eq(&first, &next));
    assert!(next.has_all(&[&User::new("test")]));
    // Other tests create modules concurrently, so only a lower bound holds.
    assert!(CREATED.load(Ordering::SeqCst) > before);
}

#[test]
fn unknown_module_fails_login() {
    let ctx = setup();
    let login = login::Context::new(flow(&["nope"])).unwrap();
    let err = block_on(login.login(&ctx)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "login failed: login: no login module \"nope\""
    );
}

#[test]
fn module_factory_errors_fail_login() {
    let ctx = setup();
    let entry = ModuleEntry::new("my").option("debug", "maybe");
    let login = login::Context::new(Flow(vec![entry])).unwrap();
    let err = block_on(login.login(&ctx)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "login failed: invalid \"debug\" option: maybe"
    );
}

#[test]
fn invalid_flow_is_an_error() {
    let err = login::Context::new(Flow(vec![ModuleEntry::default()])).unwrap_err();
    assert_eq!(err.to_string(), "login: module is required");
}

// --- S6: port of Go's login_test.go ------------------------------------------------

#[test]
fn login_succeeds() {
    let ctx = setup();
    let login =
        login::Context::new(Flow(vec![ModuleEntry::new("my").option("debug", true)])).unwrap();
    let subject = block_on(login.login(&with_callbacks(&ctx, "test", "password"))).unwrap();
    assert!(subject.has_all(&[&User::new("test")]));
}

#[test]
fn login_fails() {
    let ctx = setup();
    let login = login::Context::new(flow(&["my"])).unwrap();
    let err = block_on(login.login(&with_callbacks(&ctx, "user", "1234"))).unwrap_err();
    assert!(matches!(err, Error::LoginFailed(_)));
    assert_eq!(err.to_string(), "login failed: incorrect username");
}

#[test]
fn login_recovers() {
    let ctx = setup();
    let login = login::Context::new(flow(&["my", "fail"])).unwrap();
    let err = block_on(login.login(&with_callbacks(&ctx, "test", "password"))).unwrap_err();
    assert_eq!(err.to_string(), "login failed: idp not responding");
    assert!(login.subject().is_none());
}

#[test]
fn login_without_modules() {
    let err = login::Context::new(Flow::default()).unwrap_err();
    assert_eq!(err.to_string(), "login: flow requires at least one module");
}

#[test]
fn logout_succeeds() {
    let ctx = setup();
    let login =
        login::Context::new(Flow(vec![ModuleEntry::new("my").option("debug", true)])).unwrap();
    let subject = block_on(login.login(&with_callbacks(&ctx, "test", "password"))).unwrap();
    assert!(subject.has_all(&[&User::new("test")]));
    let subject = block_on(login.logout(&ctx)).unwrap();
    assert!(subject.principals().is_empty());
}

#[test]
fn logout_requires_login() {
    let ctx = setup();
    let login = login::Context::new(flow(&["my"])).unwrap();
    let err = block_on(login.logout(&ctx)).unwrap_err();
    assert!(matches!(err, Error::Login(_)));
    assert_eq!(err.to_string(), "login: login must succeed first");
}

#[cfg(feature = "config")]
mod configuration {
    use super::*;
    use miruken::config::{self, convert_slices, ValueProvider};
    use miruken::security::login::Configuration;
    use serde_json::json;

    fn file() -> Value {
        json!({
            "login": {
                "flow1": [{
                    "module": "module1",
                    "options": { "debug": true }
                }]
            }
        })
    }

    #[test]
    fn loads_from_a_file() {
        let ctx = Setup::new()
            .install(config::Feature::new(ValueProvider(file())))
            .build();
        let cfg = block_on(ctx.config::<Configuration>("login")).unwrap();
        assert_eq!(cfg.0.len(), 1);
        let flow1 = cfg.flow("flow1").unwrap();
        assert_eq!(flow1.0.len(), 1);
        assert_eq!(flow1.0[0].module, "module1");
        assert_eq!(
            flow1.0[0].options,
            *json!({ "debug": true }).as_object().unwrap()
        );

        let flow = block_on(ctx.config::<Flow>("login.flow1")).unwrap();
        assert_eq!(flow.0[0].module, "module1");
        assert_eq!(
            flow.0[0].options,
            *json!({ "debug": true }).as_object().unwrap()
        );
    }

    /// Go's `Env` case: `Login__Flow1__0__Module=module1` and
    /// `Login__Flow1__0__Options__Debug=true`, as an environment source delivers them.
    #[test]
    fn loads_from_the_environment() {
        let mut env = json!({
            "Login": {
                "Flow1": {
                    "0": { "Module": "module1", "Options": { "Debug": "true" } }
                }
            }
        });
        convert_slices(&mut env);
        let ctx = Setup::new()
            .install(config::Feature::new(ValueProvider(env)))
            .handler::<Modules>()
            .build();
        let cfg = block_on(ctx.config::<Configuration>("Login")).unwrap();
        let flow1 = cfg.flow("Flow1").unwrap();
        assert_eq!(flow1.0[0].module, "module1");
        assert_eq!(
            flow1.0[0].options,
            *json!({ "Debug": "true" }).as_object().unwrap()
        );

        let flow = block_on(ctx.config::<Flow>("Login.Flow1")).unwrap();
        assert_eq!(
            flow.0[0].options,
            *json!({ "Debug": "true" }).as_object().unwrap()
        );
    }

    #[test]
    fn logs_in_with_a_configured_flow() {
        let ctx = Setup::new()
            .install(config::Feature::new(ValueProvider(json!({
                "login": { "flow": [{ "module": "my", "options": { "Debug": "true" } }] }
            }))))
            .handler::<Modules>()
            .build();
        let login = login::Context::from_config("login.flow");
        let subject = block_on(login.login(&with_callbacks(&ctx, "test", "password"))).unwrap();
        assert!(subject.has_all(&[&User::new("test")]));
    }

    #[test]
    fn missing_flow_has_no_modules() {
        let ctx = Setup::new()
            .install(config::Feature::new(ValueProvider(json!({}))))
            .build();
        let login = login::Context::from_config("login.flow");
        let err = block_on(login.login(&ctx)).unwrap_err();
        assert!(matches!(&err, Error::LoginFailed(cause) if matches!(**cause, Error::Config(_))));
        assert_eq!(
            err.to_string(),
            "login failed: config: flow requires at least one module"
        );
    }

    #[test]
    #[should_panic(expected = "login: flow cannot be empty")]
    fn empty_flow_path_panics() {
        let _ = login::Context::from_config("");
    }
}
