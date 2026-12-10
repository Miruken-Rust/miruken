//! User name and password authentication (Go's `security/password`).
//!
//! [`Feature`] registers the `login.pwd` module. It asks for a user name and
//! password with [`NameCallback`] and [`PasswordCallback`], checks them against
//! every [`Verifier`] (those provided as `Arc<dyn Verifier>` and the module's
//! `credentials` option), and on success adds a [`User`] principal and a
//! [`Password`] credential. Wrong credentials are not an error: the subject just
//! stays unauthenticated, as in Go.
//!
//! ```
//! use miruken::{block_on, Setup};
//! use miruken::security::login::{self, Flow, ModuleEntry, NameHandler, PasswordHandler};
//! use miruken::security::{password, User};
//! use serde_json::json;
//!
//! let ctx = Setup::new()
//!     .install(password::Feature)
//!     .instance(NameHandler::new("user"))
//!     .instance(PasswordHandler::new("password"))
//!     .build();
//! let entry = ModuleEntry::new(password::MODULE)
//!     .option("credentials", json!({ "user": "password" }));
//! let login = login::Context::new(Flow(vec![entry]))?;
//! let subject = block_on(login.login(&ctx))?;
//! assert!(subject.has_all(&[&User::new("user")]));
//! # Ok::<(), miruken::Error>(())
//! ```

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;

use super::login::{AnyModule, Module, ModuleOptions, NameCallback, PasswordCallback};
use super::{Subject, User};
use crate::{handler, Composer, Error, Setup};

/// The module's name in a flow (Go's `creates.It `key:"login.pwd"``).
pub const MODULE: &str = "login.pwd";

/// Checks the password for a user name (Go's `password.Verifier`). Provide one as
/// `Arc<dyn Verifier>` (a `#[provides]` method or a stored value) for the module to
/// use it.
pub trait Verifier: Send + Sync {
    fn verify(&self, username: &str, password: &[u8]) -> bool;
}

/// A [`Verifier`] over a map of user names to passwords (Go's `password.Map`).
///
/// Passwords are compared in constant time for equal lengths (an XOR fold); a length
/// mismatch returns early, so the comparison leaks a password's length.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Credentials(pub HashMap<String, Vec<u8>>);

impl Credentials {
    pub fn new() -> Self {
        Credentials::default()
    }

    /// These credentials with `username` and `password` added.
    #[must_use]
    pub fn with(mut self, username: impl Into<String>, password: impl Into<Vec<u8>>) -> Self {
        self.0.insert(username.into(), password.into());
        self
    }
}

impl<U: Into<String>, P: Into<Vec<u8>>> FromIterator<(U, P)> for Credentials {
    fn from_iter<I: IntoIterator<Item = (U, P)>>(iter: I) -> Self {
        Credentials(
            iter.into_iter()
                .map(|(u, p)| (u.into(), p.into()))
                .collect(),
        )
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Verifier for Credentials {
    fn verify(&self, username: &str, password: &[u8]) -> bool {
        self.0
            .get(username)
            .is_some_and(|expected| constant_time_eq(expected, password))
    }
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("users", &self.0.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// The verified password, added to the subject as a credential on login (Go adds
/// the `*callback.Password`). Its bytes are zeroed when it is dropped, and `Debug`
/// hides them.
#[derive(PartialEq, Eq)]
pub struct Password(Vec<u8>);

impl Password {
    pub fn new(password: impl Into<Vec<u8>>) -> Self {
        Password(password.into())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(***)")
    }
}

/// Authenticates a subject with a user name and password (Go's
/// `password.LoginModule`). Created by the `login.pwd` factory that [`Feature`]
/// installs.
pub struct LoginModule {
    verifiers: Vec<Arc<dyn Verifier>>,
    user: Mutex<Option<User>>,
}

impl LoginModule {
    /// A module checking passwords with `verifiers`.
    pub fn new(verifiers: Vec<Arc<dyn Verifier>>) -> Self {
        LoginModule {
            verifiers,
            user: Mutex::new(None),
        }
    }

    /// A module using `verifiers` plus the `credentials` option, either an object of
    /// user names to passwords (`{"user": "password"}`) or an array of
    /// `{"username": .., "password": ..}` objects. Option names ignore ASCII case.
    /// User names and passwords are trimmed and must not be empty.
    pub fn from_options(
        options: &ModuleOptions,
        mut verifiers: Vec<Arc<dyn Verifier>>,
    ) -> Result<Self, Error> {
        if let Some(credentials) = options.get_ignore_case("credentials") {
            verifiers.push(Arc::new(parse_credentials(credentials)?));
        }
        Ok(LoginModule::new(verifiers))
    }

    fn user(&self) -> MutexGuard<'_, Option<User>> {
        self.user.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for LoginModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginModule")
            .field("verifiers", &self.verifiers.len())
            .field("user", &*self.user())
            .finish()
    }
}

fn invalid(what: &str) -> Error {
    Error::Login(format!("invalid {what} option"))
}

fn trimmed<'v>(value: Option<&'v Value>, what: &str) -> Result<&'v str, Error> {
    match value.and_then(Value::as_str).map(str::trim) {
        Some(s) if !s.is_empty() => Ok(s),
        _ => Err(invalid(what)),
    }
}

fn parse_credentials(option: &Value) -> Result<Credentials, Error> {
    let mut credentials = Credentials::new();
    match option {
        Value::Object(users) => {
            for (username, password) in users {
                let username = username.trim();
                if username.is_empty() {
                    return Err(invalid("username"));
                }
                let password = trimmed(Some(password), "password")?;
                credentials.0.insert(username.into(), password.into());
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                let Value::Object(entry) = entry else {
                    return Err(invalid("credentials"));
                };
                let field = |name: &str| {
                    entry
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(name))
                        .map(|(_, v)| v)
                };
                let username = trimmed(field("username"), "username")?;
                let password = trimmed(field("password"), "password")?;
                credentials.0.insert(username.into(), password.into());
            }
        }
        _ => return Err(invalid("credentials")),
    }
    Ok(credentials)
}

/// Sends `cb`, telling "nobody answered" apart from a handler's failure.
async fn ask<C: std::any::Any + Send + Sync>(
    composer: &Composer,
    cb: &C,
    missing: &str,
) -> Result<(), Error> {
    match composer.command(cb).await {
        Err(Error::NotHandled { .. }) => Err(Error::Login(missing.into())),
        other => other,
    }
}

impl Module for LoginModule {
    /// Fails with [`Error::Login`] ("missing username" / "missing password") when no
    /// handler answers the callbacks.
    async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        let username = NameCallback::new("prompt", "");
        ask(composer, &username, "missing username").await?;
        let password = PasswordCallback::new("prompt", false);
        ask(composer, &password, "missing password").await?;

        let (Some(user), Some(pwd)) = (username.name(), password.password()) else {
            password.clear_password();
            return Ok(());
        };
        password.clear_password();
        let pwd = Password(pwd);
        if self
            .verifiers
            .iter()
            .any(|v| v.verify(&user, pwd.as_bytes()))
        {
            let user = User::new(user);
            subject.add_principal(user.clone());
            subject.add_credential(pwd);
            *self.user() = Some(user);
        }
        Ok(())
    }

    async fn logout(&self, subject: &Subject, _composer: &Composer) -> Result<(), Error> {
        if let Some(user) = self.user().take() {
            subject.remove_principals(&[&user]);
        }
        subject.remove_credentials::<Password>();
        Ok(())
    }
}

/// Creates the `login.pwd` module.
#[derive(Debug, Default)]
struct Factory;

#[handler]
impl Factory {
    #[creates(key = "login.pwd")]
    fn create(
        options: Arc<ModuleOptions>,
        verifiers: Vec<Arc<dyn Verifier>>,
    ) -> Result<AnyModule, Error> {
        LoginModule::from_options(&options, verifiers).map(AnyModule::new)
    }
}

/// Enables user name and password authentication: the `login.pwd` module (Go's
/// `password.Feature()`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Feature;

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.handler::<Factory>()
    }
}
