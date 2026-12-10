//! Pluggable authentication (Go's `security/login`): login [`Module`]s, the
//! [`Flow`]s that list them, and the callbacks modules send to ask for input.
//!
//! A module asks for what it needs by sending a callback such as [`NameCallback`]
//! through the composer it is given; whatever handles it (a console prompt, an http
//! header reader, or [`NameHandler`] in tests) fills it in.
//!
//! ```
//! use miruken::{block_on, Setup};
//! use miruken::security::login::{NameCallback, NameHandler};
//!
//! let ctx = Setup::new().instance(NameHandler::new("alice")).build();
//! let name = NameCallback::new("user name: ", "");
//! block_on(ctx.command(&name))?;
//! assert_eq!(name.name().as_deref(), Some("alice"));
//! # Ok::<(), miruken::Error>(())
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::Subject;
use crate::{handler, BoxFuture, Composer, Error};

/// An authentication strategy, such as user name and password or an oauth token
/// (Go's `login.Module`).
pub trait Module: Send + Sync + 'static {
    /// Authenticates `subject`, usually by adding principals or credentials. It can
    /// send callbacks such as [`NameCallback`] through `composer` to ask for input.
    fn login(
        &self,
        subject: &Subject,
        composer: &Composer,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// Logs `subject` out, removing what [`login`](Module::login) added.
    fn logout(
        &self,
        subject: &Subject,
        composer: &Composer,
    ) -> impl Future<Output = Result<(), Error>> + Send;
}

/// The object-safe form of [`Module`], for running a flow's modules.
#[allow(dead_code)] // Used by the login context (TASKS.md S5).
pub(crate) trait DynModule: Send + Sync {
    fn dyn_login<'a>(
        &'a self,
        subject: &'a Subject,
        composer: &'a Composer,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn dyn_logout<'a>(
        &'a self,
        subject: &'a Subject,
        composer: &'a Composer,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

impl<M: Module> DynModule for M {
    fn dyn_login<'a>(
        &'a self,
        subject: &'a Subject,
        composer: &'a Composer,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.login(subject, composer))
    }

    fn dyn_logout<'a>(
        &'a self,
        subject: &'a Subject,
        composer: &'a Composer,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.logout(subject, composer))
    }
}

/// One module of a [`Flow`] and its options (Go's `login.ModuleEntry`), e.g.
/// `{"module": "password", "options": {"debug": true}}`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ModuleEntry {
    /// The module's name.
    #[serde(alias = "Module")]
    pub module: String,
    /// Settings passed to the module.
    #[serde(default, alias = "Options")]
    pub options: Map<String, Value>,
}

impl ModuleEntry {
    /// An entry for `module` without options.
    pub fn new(module: impl Into<String>) -> Self {
        ModuleEntry {
            module: module.into(),
            options: Map::new(),
        }
    }

    /// This entry with an option set.
    #[must_use]
    pub fn option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.options.insert(name.into(), value.into());
        self
    }

    /// Fails with [`Error::Login`] when the module name is empty.
    pub fn validate(&self) -> Result<(), Error> {
        if self.module.is_empty() {
            return Err(Error::Login("module is required".into()));
        }
        Ok(())
    }
}

/// The modules of one authentication process, run in order (Go's `login.Flow`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Flow(pub Vec<ModuleEntry>);

impl Flow {
    /// Fails with [`Error::Login`] when the flow has no modules or an entry is
    /// invalid.
    pub fn validate(&self) -> Result<(), Error> {
        if self.0.is_empty() {
            return Err(Error::Login("flow requires at least one module".into()));
        }
        self.0.iter().try_for_each(ModuleEntry::validate)
    }
}

impl FromIterator<ModuleEntry> for Flow {
    fn from_iter<I: IntoIterator<Item = ModuleEntry>>(entries: I) -> Self {
        Flow(entries.into_iter().collect())
    }
}

/// The available flows by name (Go's `login.Configuration`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Configuration(pub BTreeMap<String, Flow>);

impl Configuration {
    /// The flow called `name`.
    pub fn flow(&self, name: &str) -> Option<&Flow> {
        self.0.get(name)
    }

    /// Validates every flow.
    pub fn validate(&self) -> Result<(), Error> {
        self.0.values().try_for_each(Flow::validate)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Asks for a name, such as a user name (Go's `callback.Name`). Send it as a
/// command; the handler fills it in with [`set_name`](NameCallback::set_name).
pub struct NameCallback {
    prompt: String,
    default: String,
    name: Mutex<Option<String>>,
}

impl NameCallback {
    pub fn new(prompt: impl Into<String>, default: impl Into<String>) -> Self {
        NameCallback {
            prompt: prompt.into(),
            default: default.into(),
            name: Mutex::new(None),
        }
    }

    /// The text to show when asking.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// The name to suggest.
    pub fn default_name(&self) -> &str {
        &self.default
    }

    /// The name given, if any.
    pub fn name(&self) -> Option<String> {
        lock(&self.name).clone()
    }

    pub fn set_name(&self, name: impl Into<String>) {
        *lock(&self.name) = Some(name.into());
    }
}

impl fmt::Debug for NameCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NameCallback")
            .field("prompt", &self.prompt)
            .field("default", &self.default)
            .field("name", &*lock(&self.name))
            .finish()
    }
}

/// Asks for a password (Go's `callback.Password`). Send it as a command; the
/// handler fills it in with [`set_password`](PasswordCallback::set_password).
/// Call [`clear_password`](PasswordCallback::clear_password) once it is checked.
pub struct PasswordCallback {
    prompt: String,
    display: bool,
    password: Mutex<Option<Vec<u8>>>,
}

impl PasswordCallback {
    pub fn new(prompt: impl Into<String>, display: bool) -> Self {
        PasswordCallback {
            prompt: prompt.into(),
            display,
            password: Mutex::new(None),
        }
    }

    /// The text to show when asking.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Whether the password may be echoed while typed.
    pub fn display(&self) -> bool {
        self.display
    }

    /// The password given, if any.
    pub fn password(&self) -> Option<Vec<u8>> {
        lock(&self.password).clone()
    }

    pub fn set_password(&self, password: impl Into<Vec<u8>>) {
        *lock(&self.password) = Some(password.into());
    }

    /// Overwrites the stored password with zeros and forgets it.
    pub fn clear_password(&self) {
        if let Some(mut password) = lock(&self.password).take() {
            password.fill(0);
        }
    }
}

impl fmt::Debug for PasswordCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordCallback")
            .field("prompt", &self.prompt)
            .field("display", &self.display)
            .field("password", &lock(&self.password).as_ref().map(|_| "***"))
            .finish()
    }
}

/// Answers every [`NameCallback`] with a fixed name (Go's `callback.NameHandler`).
/// Register it with `Setup::instance` or `Context::add_handler`.
#[derive(Clone, Debug)]
pub struct NameHandler(pub String);

impl NameHandler {
    pub fn new(name: impl Into<String>) -> Self {
        NameHandler(name.into())
    }
}

#[handler(no_constructor)]
impl NameHandler {
    #[handles]
    fn name(&self, cb: &NameCallback) {
        cb.set_name(self.0.clone());
    }
}

/// Answers every [`PasswordCallback`] with a fixed password (Go's
/// `callback.PasswordHandler`). Register it with `Setup::instance` or
/// `Context::add_handler`.
#[derive(Clone)]
pub struct PasswordHandler(pub Vec<u8>);

impl PasswordHandler {
    pub fn new(password: impl Into<Vec<u8>>) -> Self {
        PasswordHandler(password.into())
    }
}

impl fmt::Debug for PasswordHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordHandler(***)")
    }
}

#[handler(no_constructor)]
impl PasswordHandler {
    #[handles]
    fn password(&self, cb: &PasswordCallback) {
        cb.set_password(self.0.clone());
    }
}
