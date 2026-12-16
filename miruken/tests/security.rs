//! The `security` feature: subjects, principals, authorization and login modules. Ports
//! miruken-go `security/test/subject_test.go` and
//! `security/authorizes/test/authorizes_test.go`; the latter's `feature_test.go` is a
//! generated handler list without cases.
#![cfg(feature = "security")]

use std::sync::{Arc, Mutex};

use miruken::constraint::Named;
use miruken::security::login::{
    Configuration, Flow, Module, ModuleEntry, NameCallback, NameHandler, PasswordCallback,
    PasswordHandler,
};
use miruken::security::{
    self, parse_principal, parse_principals, AuthorizeOptions, Authorizes, Email, Entitlement,
    Group, Id, Principal, Required, Requires, Role, Subject, System, User,
};
use miruken::{block_on, handler, Composer, Context, Error, FilterSpec, Setup};

// --- Subject (Go's security/test/subject_test.go) ---------------------------------

#[derive(Debug, PartialEq)]
struct UserId(u32);

impl Principal for UserId {
    fn name(&self) -> &str {
        "user-id"
    }
}

#[derive(Debug, PartialEq)]
struct Password(&'static str);

fn standard() -> Vec<Arc<dyn Principal>> {
    vec![
        Arc::new(UserId(2)),
        Arc::new(Group::new("Users")),
        Arc::new(Role::new("Billing")),
    ]
}

fn names(subject: &Subject) -> Vec<String> {
    subject
        .principals()
        .iter()
        .map(|p| p.name().to_string())
        .collect()
}

#[test]
fn new_subject_is_empty() {
    let sub = Subject::new();
    assert!(sub.principals().is_empty());
    assert!(sub.credentials().is_empty());
    assert!(!sub.authenticated());
}

#[test]
fn adds_principals() {
    let sub = Subject::new();
    sub.add_principals(standard());
    assert_eq!(names(&sub), ["user-id", "Users", "Billing"]);
    assert!(sub.authenticated());
}

#[test]
fn principals_are_distinct() {
    let sub = Subject::new();
    sub.add_principals(standard());
    sub.add_principals(standard());
    assert_eq!(sub.principals().len(), 3);
}

#[test]
fn principals_differ_by_type() {
    let sub = Subject::new()
        .with_principal(Role::new("admin"))
        .with_principal(Group::new("admin"));
    assert_eq!(sub.principals().len(), 2);
    assert!(sub.has_all(&[&Role::new("admin"), &Group::new("admin")]));
    assert!(!sub.has_any(&[&User::new("admin")]));
}

#[test]
fn removes_principals() {
    let sub = Subject::new();
    sub.add_principals(standard());
    sub.remove_principals(&[&Role::new("Billing")]);
    assert_eq!(names(&sub), ["user-id", "Users"]);
}

#[test]
fn adds_distinct_credentials() {
    let sub = Subject::new().with_credential(Password("1234"));
    sub.add_credential(Password("1234"));
    assert_eq!(sub.credentials().len(), 1);
    assert_eq!(
        sub.credential::<Password>().as_deref(),
        Some(&Password("1234"))
    );
    sub.add_credentials([Password("5678")]);
    assert_eq!(sub.credentials().len(), 2);
    assert!(sub.authenticated());
}

#[test]
fn removes_credentials() {
    let sub = Subject::new().with_credential(Password("1234"));
    sub.add_credential(7_u32);
    sub.remove_credential(&Password("1234"));
    assert_eq!(sub.credentials().len(), 1);
    sub.remove_credentials::<u32>();
    assert!(sub.credentials().is_empty());
}

#[test]
fn has_all_and_any() {
    let sub = Subject::new();
    sub.add_principals(standard());
    assert!(sub.has_all(&[&UserId(2), &Role::new("Billing")]));
    assert!(!sub.has_all(&[&UserId(2), &Role::new("Admin")]));
    assert!(sub.has_any(&[&Role::new("Admin"), &Group::new("Users")]));
    assert!(!sub.has_any(&[&Role::new("Admin")]));
    assert!(sub.has_all(&[]));
}

#[test]
fn first_and_find_by_type() {
    let sub = Subject::new()
        .with_principal(Role::new("a"))
        .with_principal(UserId(2))
        .with_principal(Role::new("b"));
    assert_eq!(sub.first::<UserId>().map(|id| id.0), Some(2));
    let roles: Vec<String> = sub
        .find::<Role>()
        .iter()
        .map(|r| r.name().to_string())
        .collect();
    assert_eq!(roles, ["a", "b"]);
    assert!(sub.first::<Group>().is_none());
}

#[test]
fn system_subject() {
    let sys = Subject::system();
    assert!(sys.is_system());
    assert!(!sys.authenticated());
    assert!(sys.credentials().is_empty());
    assert!(sys.has_all(&[&System]));
    assert_eq!(names(&sys), ["system"]);
    assert!(Arc::ptr_eq(&sys, &Subject::system()));
}

#[test]
#[should_panic(expected = "system subject is immutable")]
fn system_principals_are_immutable() {
    Subject::system().add_principal(Role::new("Admin"));
}

#[test]
#[should_panic(expected = "system subject is immutable")]
fn system_credentials_are_immutable() {
    Subject::system().add_credential(Password("1234"));
}

// --- Authorizes (Go's security/authorizes/test) -----------------------------------

struct TransferFunds {
    amount: u64,
}

struct CloseAccount;

#[derive(Default)]
struct TransferFundsAccessPolicy;

#[handler]
impl TransferFundsAccessPolicy {
    #[policy(Authorizes)]
    fn authorize_transfer(transfer: &TransferFunds, subject: Arc<Subject>) -> bool {
        transfer.amount < 10_000 || subject.has_all(&[&Role::new("manager")])
    }

    /// Go's `AuthorizeTransferFast` (`constraint.Named `name:"fast"``): after
    /// `authorize_transfer`, so unconstrained calls never reach it.
    #[policy(Authorizes, named = "fast")]
    async fn authorize_transfer_fast(transfer: &TransferFunds, subject: Arc<Subject>) -> bool {
        transfer.amount < 1000 && subject.has_all(&[&Role::new("owner")])
    }

    #[policy(Authorizes)]
    async fn authorize_close(_close: &CloseAccount, subject: Arc<Subject>) -> bool {
        subject.has_all(&[&Role::new("owner")])
    }
}

#[derive(Default)]
struct Account {
    balance: Mutex<u64>,
}

#[handler]
impl Account {
    #[handles]
    #[filter(instance = Required::new())]
    fn transfer(&self, transfer: &TransferFunds) -> u64 {
        let mut balance = self.balance.lock().unwrap();
        *balance += transfer.amount;
        *balance
    }

    #[handles]
    #[filter(instance = Required::principals([Role::new("owner"), Role::new("manager")]))]
    fn close(&self, _close: &CloseAccount) -> &'static str {
        "closed"
    }
}

fn setup() -> Context {
    Setup::new()
        .handler::<Account>()
        .handler::<TransferFundsAccessPolicy>()
        .build()
}

fn with_subject(ctx: &Context, subject: Subject) -> Context {
    let child = ctx.child();
    child.store_shared(Arc::new(subject));
    child
}

#[test]
fn authorize_grants_without_policy() {
    let ctx = with_subject(&Setup::new().build(), Subject::new());
    assert!(block_on(ctx.authorize(&TransferFunds { amount: 1000 })).unwrap());
}

#[test]
fn authorize_requires_policy() {
    let ctx = with_subject(&Setup::new().build(), Subject::new());
    let options = AuthorizeOptions {
        require_policy: true,
    };
    let action = TransferFunds { amount: 1000 };
    assert!(!block_on(ctx.authorize_with(&action, options)).unwrap());
    // Options stored in the context apply to `authorize`.
    ctx.store(options);
    assert!(!block_on(ctx.authorize(&action)).unwrap());
}

#[test]
fn authorize_requires_policy_per_call() {
    let ctx = with_subject(&Setup::new().build(), Subject::new());
    let action = TransferFunds { amount: 1000 };
    let strict = ctx.with_options(AuthorizeOptions {
        require_policy: true,
    });
    assert!(!block_on(strict.authorize(&action)).unwrap());
    // Only for calls through that composer.
    assert!(block_on(ctx.authorize(&action)).unwrap());
    // Root options apply to every call.
    let root = Setup::new()
        .with_options(AuthorizeOptions {
            require_policy: true,
        })
        .build();
    let root = with_subject(&root, Subject::new());
    assert!(!block_on(root.authorize(&action)).unwrap());
}

#[test]
fn authorize_granted() {
    let ctx = with_subject(&setup(), Subject::new());
    assert!(block_on(ctx.authorize(&TransferFunds { amount: 1000 })).unwrap());
}

#[test]
fn authorize_denied_without_role() {
    let ctx = with_subject(&setup(), Subject::new());
    assert!(!block_on(ctx.authorize(&TransferFunds { amount: 1_000_000 })).unwrap());
}

#[test]
fn authorize_granted_with_role() {
    let ctx = with_subject(
        &setup(),
        Subject::new().with_principal(Role::new("manager")),
    );
    assert!(block_on(ctx.authorize(&TransferFunds { amount: 1_000_000 })).unwrap());
}

#[test]
fn authorize_async_policy() {
    let subject = Arc::new(Subject::new());
    let ctx = setup().child();
    ctx.store_shared(subject.clone());
    assert!(!block_on(ctx.authorize(&CloseAccount)).unwrap());
    subject.add_principal(Role::new("owner"));
    assert!(block_on(ctx.authorize(&CloseAccount)).unwrap());
}

#[test]
fn authorize_constrained_policy() {
    // Go's "ConstrainedPolicy": `authorizes.Access(handler, transfer, "fast")`.
    let subject = Arc::new(Subject::new());
    let ctx = setup().child();
    ctx.store_shared(subject.clone());
    let transfer = TransferFunds { amount: 500 };
    let fast = ctx.with_constraint(Named::new("fast"));
    assert!(!block_on(fast.authorize(&transfer)).unwrap());
    subject.add_principal(Role::new("owner"));
    assert!(block_on(fast.authorize(&transfer)).unwrap());
    // Over the fast limit only the constrained policy is asked: denied.
    assert!(!block_on(fast.authorize(&TransferFunds { amount: 5000 })).unwrap());
    // Unconstrained calls use the first policy.
    assert!(block_on(ctx.authorize(&TransferFunds { amount: 5000 })).unwrap());
}

#[test]
fn authorize_constraint_without_policy_reads_options() {
    let ctx = with_subject(&setup(), Subject::new());
    let transfer = TransferFunds { amount: 500 };
    // No policy is named "slow": granted, unless the options require a policy.
    let slow = ctx.with_constraint(Named::new("slow"));
    assert!(block_on(slow.authorize(&transfer)).unwrap());
    // Options stored in the context are still found under the constraint.
    ctx.store(AuthorizeOptions {
        require_policy: true,
    });
    assert!(!block_on(slow.authorize(&transfer)).unwrap());
}

#[test]
fn authorize_without_subject_falls_back() {
    // The policy method can't resolve a subject, so it doesn't apply.
    let ctx = setup();
    let action = TransferFunds { amount: 1000 };
    assert!(block_on(ctx.authorize(&action)).unwrap());
    let options = AuthorizeOptions {
        require_policy: true,
    };
    assert!(!block_on(ctx.authorize_with(&action, options)).unwrap());
}

// --- Required filter --------------------------------------------------------------

#[test]
fn filter_not_handled_without_subject() {
    let ctx = setup();
    let result = block_on(ctx.request::<u64>(&TransferFunds { amount: 1000 }));
    assert!(
        matches!(result, Err(Error::NotHandled { .. })),
        "{result:?}"
    );
}

#[test]
fn filter_granted() {
    let ctx = with_subject(&setup(), Subject::new());
    let balance: u64 = block_on(ctx.request(&TransferFunds { amount: 1000 })).unwrap();
    assert_eq!(balance, 1000);
}

#[test]
fn filter_denied_by_policy() {
    let ctx = with_subject(&setup(), Subject::new());
    let result = block_on(ctx.request::<u64>(&TransferFunds { amount: 20_000 }));
    match result {
        Err(Error::AccessDenied { action }) => assert!(action.contains("TransferFunds")),
        other => panic!("expected access denied, got {other:?}"),
    }
}

#[test]
fn filter_granted_by_policy_with_role() {
    let ctx = with_subject(
        &setup(),
        Subject::new().with_principal(Role::new("manager")),
    );
    let balance: u64 = block_on(ctx.request(&TransferFunds { amount: 20_000 })).unwrap();
    assert_eq!(balance, 20_000);
}

#[test]
fn filter_requires_every_principal() {
    let owner = with_subject(&setup(), Subject::new().with_principal(Role::new("owner")));
    let result = block_on(owner.request::<&str>(&CloseAccount));
    assert!(
        matches!(result, Err(Error::AccessDenied { .. })),
        "{result:?}"
    );

    let both = with_subject(
        &setup(),
        Subject::new()
            .with_principal(Role::new("owner"))
            .with_principal(Role::new("manager")),
    );
    assert_eq!(
        block_on(both.request::<&str>(&CloseAccount)).unwrap(),
        "closed"
    );
}

#[test]
fn filter_lets_system_through() {
    let ctx = setup().child();
    ctx.store_shared(Subject::system());
    let balance: u64 = block_on(ctx.request(&TransferFunds { amount: 1_000_000 })).unwrap();
    assert_eq!(balance, 1_000_000);
    assert_eq!(
        block_on(ctx.request::<&str>(&CloseAccount)).unwrap(),
        "closed"
    );
}

struct Ping;

#[derive(Default)]
struct Pinger;

#[handler]
impl Pinger {
    #[handles]
    fn ping(_ping: &Ping) -> &'static str {
        "pong"
    }
}

#[test]
fn global_filter_requires_policy() {
    let ctx = Setup::new()
        .handler::<Pinger>()
        .filter_spec(security::filter())
        .build();
    // Every command now needs a subject.
    let result = block_on(ctx.request::<&str>(&Ping));
    assert!(
        matches!(result, Err(Error::NotHandled { .. })),
        "{result:?}"
    );

    let ctx = with_subject(&ctx, Subject::new());
    assert_eq!(block_on(ctx.request::<&str>(&Ping)).unwrap(), "pong");
    let strict = ctx.with_options(AuthorizeOptions {
        require_policy: true,
    });
    let result = block_on(strict.request::<&str>(&Ping));
    assert!(
        matches!(result, Err(Error::AccessDenied { .. })),
        "{result:?}"
    );
    assert_eq!(block_on(ctx.request::<&str>(&Ping)).unwrap(), "pong");
    ctx.store(AuthorizeOptions {
        require_policy: true,
    });
    let result = block_on(ctx.request::<&str>(&Ping));
    assert!(
        matches!(result, Err(Error::AccessDenied { .. })),
        "{result:?}"
    );
}

#[test]
fn required_filter_can_require_policy() {
    struct Unchecked;

    #[derive(Default)]
    struct Strict;

    #[handler]
    impl Strict {
        #[handles]
        #[filter(instance = Required::new().require_policy())]
        fn unchecked(_cmd: &Unchecked) {}
    }

    let ctx = with_subject(&Setup::new().handler::<Strict>().build(), Subject::new());
    let result = block_on(ctx.command(&Unchecked));
    assert!(
        matches!(result, Err(Error::AccessDenied { .. })),
        "{result:?}"
    );
}

// --- Login (Go's security/login) ----------------------------------------------------

#[test]
fn flow_validation() {
    let flow: Flow = [ModuleEntry::new("password")].into_iter().collect();
    assert!(flow.validate().is_ok());

    let err = Flow::default().validate().unwrap_err();
    assert!(matches!(&err, Error::Login(_)));
    assert_eq!(err.to_string(), "login: flow requires at least one module");

    let err = Flow(vec![ModuleEntry::new("password"), ModuleEntry::default()])
        .validate()
        .unwrap_err();
    assert_eq!(err.to_string(), "login: module is required");
}

#[test]
fn flow_from_json() {
    let json = r#"{
        "flow1": [{ "module": "module1", "options": { "debug": true } }],
        "flow2": [{ "Module": "module2" }]
    }"#;
    let config: Configuration = serde_json::from_str(json).unwrap();
    assert!(config.validate().is_ok());
    assert_eq!(
        config.flow("flow1"),
        Some(&Flow(vec![
            ModuleEntry::new("module1").option("debug", true)
        ]))
    );
    assert_eq!(
        config.flow("flow2"),
        Some(&Flow(vec![ModuleEntry::new("module2")]))
    );
}

#[test]
fn name_and_password_handlers() {
    let ctx = Setup::new()
        .instance(NameHandler::new("test"))
        .instance(PasswordHandler::new("password"))
        .build();
    let name = NameCallback::new("user name: ", "guest");
    assert_eq!(name.prompt(), "user name: ");
    assert_eq!(name.default_name(), "guest");
    assert_eq!(name.name(), None);
    block_on(ctx.command(&name)).unwrap();
    assert_eq!(name.name().as_deref(), Some("test"));

    let password = PasswordCallback::new("password: ", false);
    assert!(!password.display());
    block_on(ctx.command(&password)).unwrap();
    assert_eq!(password.password().as_deref(), Some(&b"password"[..]));
    password.clear_password();
    assert_eq!(password.password(), None);
}

/// Go's `MyLoginModule`: asks for a user name and password.
#[derive(Default)]
struct MyLoginModule {
    user: Mutex<Option<User>>,
}

impl Module for MyLoginModule {
    async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        let name = NameCallback::new("user name: ", "");
        composer
            .command(&name)
            .await
            .map_err(|_| Error::Login("username unavailable".into()))?;
        let name = name.name().unwrap_or_default();
        if name != "test" {
            return Err(Error::Login("incorrect username".into()));
        }
        let password = PasswordCallback::new("password: ", false);
        composer
            .command(&password)
            .await
            .map_err(|_| Error::Login("password unavailable".into()))?;
        let correct = password.password().as_deref() == Some(&b"password"[..]);
        password.clear_password();
        if !correct {
            return Err(Error::Login("incorrect password".into()));
        }
        let user = User::new(name);
        subject.add_principal(user.clone());
        *self.user.lock().unwrap() = Some(user);
        Ok(())
    }

    async fn logout(&self, subject: &Subject, _composer: &Composer) -> Result<(), Error> {
        if let Some(user) = self.user.lock().unwrap().take() {
            subject.remove_principals(&[&user]);
        }
        Ok(())
    }
}

#[test]
fn module_prompts_through_composer() {
    let ctx = Setup::new()
        .instance(NameHandler::new("test"))
        .instance(PasswordHandler::new("password"))
        .build();
    let module = MyLoginModule::default();
    let subject = Subject::new();
    block_on(module.login(&subject, &ctx)).unwrap();
    assert!(subject.has_all(&[&User::new("test")]));
    block_on(module.logout(&subject, &ctx)).unwrap();
    assert!(!subject.authenticated());
}

#[test]
fn module_fails_on_bad_input() {
    let module = MyLoginModule::default();
    let subject = Subject::new();

    let none = Setup::new().build();
    let err = block_on(module.login(&subject, &none)).unwrap_err();
    assert_eq!(err.to_string(), "login: username unavailable");

    let wrong = Setup::new()
        .instance(NameHandler::new("test"))
        .instance(PasswordHandler::new("nope"))
        .build();
    let err = block_on(module.login(&subject, &wrong)).unwrap_err();
    assert_eq!(err.to_string(), "login: incorrect password");
    assert!(!subject.authenticated());
}

// --- `Required` driven by binding metadata (task D3) ---------------------------------

struct MetaShutdown;
struct MetaRestart;
struct MetaStatus;

#[derive(Default)]
struct MetaAdmin;

#[handler(meta(Requires::principals([User::new("root")])))]
impl MetaAdmin {
    #[handles]
    #[meta(Requires::roles(["admin"]))]
    fn shutdown(_cmd: &MetaShutdown) {}

    #[handles]
    #[meta(Requires::roles(["admin", "ops"]))]
    fn restart(_cmd: &MetaRestart) {}

    #[handles]
    fn status(_cmd: &MetaStatus) {}
}

fn secured(subject: Subject) -> miruken::Context {
    let ctx = Setup::new()
        .handler::<MetaAdmin>()
        .filter_spec(miruken::security::filter())
        .build();
    ctx.store_shared(Arc::new(subject));
    ctx
}

fn denied<T>(r: Result<T, Error>) -> bool {
    matches!(r, Err(Error::AccessDenied { .. }))
}

#[test]
fn required_reads_principals_from_metadata() {
    block_on(async {
        // Missing the handler's `User("root")`.
        let ctx = secured(Subject::new().with_principal(Role::new("admin")));
        assert!(denied(ctx.command(&MetaShutdown).await));
        assert!(denied(ctx.command(&MetaStatus).await));

        let root = || Subject::new().with_principal(User::new("root"));
        let ctx = secured(root());
        assert!(denied(ctx.command(&MetaShutdown).await));
        ctx.command(&MetaStatus).await.unwrap();

        let ctx = secured(root().with_principal(Role::new("admin")));
        ctx.command(&MetaShutdown).await.unwrap();
        // Every principal of the `Requires` is needed.
        assert!(denied(ctx.command(&MetaRestart).await));

        let ctx = secured(
            root()
                .with_principal(Role::new("admin"))
                .with_principal(Role::new("ops")),
        );
        ctx.command(&MetaRestart).await.unwrap();
    })
}

#[test]
fn system_subject_skips_metadata_checks() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<MetaAdmin>()
            .filter_spec(miruken::security::filter())
            .build();
        ctx.store_shared(Subject::system());
        ctx.command(&MetaRestart).await.unwrap();
    })
}

#[test]
fn filter_principals_and_metadata_both_apply() {
    block_on(async {
        // `Required::principals` on the filter adds to the metadata.
        let ctx = Setup::new()
            .handler::<MetaAdmin>()
            .filter_spec(FilterSpec::instance(Required::principals([Role::new(
                "auditor",
            )])))
            .build();
        ctx.store_shared(Arc::new(
            Subject::new()
                .with_principal(User::new("root"))
                .with_principal(Role::new("admin")),
        ));
        assert!(denied(ctx.command(&MetaShutdown).await));

        let ctx = Setup::new()
            .handler::<MetaAdmin>()
            .filter_spec(FilterSpec::instance(Required::principals([Role::new(
                "auditor",
            )])))
            .build();
        ctx.store_shared(Arc::new(
            Subject::new()
                .with_principal(User::new("root"))
                .with_principal(Role::new("admin"))
                .with_principal(Role::new("auditor")),
        ));
        ctx.command(&MetaShutdown).await.unwrap();
    })
}

// --- Parsing principals (task S10) ---------------------------------------------------

#[test]
fn parses_each_standard_kind() {
    let cases: [(&str, &dyn Principal); 6] = [
        ("id:42", &Id::new("42")),
        ("user:test1", &User::new("test1")),
        ("email:jo@domain.com", &Email::new("jo@domain.com")),
        ("role:operator", &Role::new("operator")),
        ("group:admin", &Group::new("admin")),
        (
            "entitlement:createWidget",
            &Entitlement::new("createWidget"),
        ),
    ];
    for (text, expected) in cases {
        let principal = parse_principal(text).unwrap();
        assert!(*principal == *expected, "{text} gave {principal:?}");
    }
}

#[test]
fn parsing_ignores_kind_case_and_outer_whitespace() {
    let role = parse_principal(" Role : Head Teller ").unwrap();
    assert_eq!(role.downcast_ref(), Some(&Role::new("Head Teller")));
}

#[cfg(feature = "jwt")]
#[test]
fn parses_scopes_whose_names_have_colons() {
    let scope = parse_principal("scope:orders:read").unwrap();
    assert_eq!(
        scope.downcast_ref(),
        Some(&security::jwt::Scope::new("orders:read"))
    );
}

/// Go's `Parse` takes one name or several.
#[test]
fn parses_one_or_several_principals() {
    let subject = Subject::new();
    subject.add_principals(parse_principals("role:admin").unwrap());
    assert_eq!(names(&subject), ["admin"]);

    subject.add_principals(parse_principals("role:admin, role:ops,group:admin").unwrap());
    assert_eq!(names(&subject), ["admin", "ops", "admin"]);
    assert!(subject.has_all(&[&Role::new("ops"), &Group::new("admin")]));
}

#[test]
fn rejects_text_that_is_not_a_principal() {
    let cases = [
        (
            "admin",
            r#"invalid principal "admin": expected `kind:name`"#,
        ),
        (
            "role:",
            r#"invalid principal "role:": the name is required"#,
        ),
        (
            "role:  ",
            r#"invalid principal "role:  ": the name is required"#,
        ),
        (":admin", r#"invalid principal ":admin": unknown kind """#),
        (
            "rol:admin",
            r#"invalid principal "rol:admin": unknown kind "rol""#,
        ),
        // Text can't name the principal that bypasses security.
        (
            "system:system",
            r#"invalid principal "system:system": unknown kind "system""#,
        ),
    ];
    for (text, message) in cases {
        let err = parse_principal(text).unwrap_err();
        assert!(matches!(err, Error::InvalidPrincipal { .. }));
        assert_eq!(err.to_string(), message);
    }
}

/// A mistake in a list must not read as a weaker requirement.
#[test]
fn rejects_lists_with_empty_or_bad_items() {
    for text in [
        "",
        " ",
        "role:admin,",
        "role:admin,,role:ops",
        "role:admin, ops",
    ] {
        assert!(parse_principals(text).is_err(), "{text:?}");
        assert!(text.parse::<Requires>().is_err(), "{text:?}");
    }
}

struct ParsedShutdown;

#[derive(Default)]
struct ParsedAdmin;

#[handler(meta(Requires::parse("user:root")))]
impl ParsedAdmin {
    #[handles]
    #[meta(Requires::parse("role:admin, group:ops"))]
    fn shutdown(_cmd: &ParsedShutdown) {}
}

#[test]
fn required_reads_parsed_metadata() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<ParsedAdmin>()
            .filter_spec(security::filter())
            .build();
        let run = |principals: &'static str| {
            let request = ctx.child();
            let subject = Subject::new();
            subject.add_principals(parse_principals(principals).unwrap());
            request.store_shared(Arc::new(subject));
            async move { request.command(&ParsedShutdown).await }
        };
        assert!(denied(run("role:admin, group:ops").await));
        assert!(denied(run("user:root, role:admin").await));
        // The same name under another kind doesn't count.
        assert!(denied(run("user:root, role:admin, role:ops").await));
        run("user:root, role:admin, group:ops").await.unwrap();
    })
}

#[derive(Default)]
struct Misspelled;

#[handler]
impl Misspelled {
    #[handles]
    #[meta(Requires::parse("rol:admin"))]
    fn shutdown(_cmd: &ParsedShutdown) {}
}

/// A bad literal fails at startup instead of leaving the method unprotected.
#[test]
#[should_panic(expected = r#"invalid principal "rol:admin": unknown kind "rol""#)]
fn bad_metadata_panics_when_the_handler_is_registered() {
    let _ = Setup::new().handler::<Misspelled>().build();
}
