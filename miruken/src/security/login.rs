//! Pluggable authentication (Go's `security/login`): login [`Module`]s, the
//! [`Flow`]s that list them, the [`Context`] that runs a flow, and the callbacks
//! modules send to ask for input.
//!
//! A flow names its modules; each name is a `#[creates(key = "..")]` factory
//! returning an [`AnyModule`]. The factory receives the entry's options as an
//! `Arc<ModuleOptions>` parameter:
//!
//! ```
//! use std::sync::Arc;
//! use miruken::{block_on, handler, Composer, Error, Setup};
//! use miruken::security::login::{self, AnyModule, Flow, ModuleEntry, ModuleOptions};
//! use miruken::security::{Subject, User};
//!
//! struct Guest;
//!
//! impl login::Module for Guest {
//!     async fn login(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
//!         subject.add_principal(User::new("guest"));
//!         Ok(())
//!     }
//!
//!     async fn logout(&self, subject: &Subject, _: &Composer) -> Result<(), Error> {
//!         subject.remove_principals(&[&User::new("guest")]);
//!         Ok(())
//!     }
//! }
//!
//! #[derive(Default)]
//! struct Modules;
//!
//! #[handler]
//! impl Modules {
//!     #[creates(key = "guest")]
//!     fn guest(_options: Arc<ModuleOptions>) -> AnyModule {
//!         AnyModule::new(Guest)
//!     }
//! }
//!
//! let ctx = Setup::new().handler::<Modules>().build();
//! let login = login::Context::new(Flow::from_iter([ModuleEntry::new("guest")]))?;
//! let subject = block_on(login.login(&ctx))?;
//! assert!(subject.has_all(&[&User::new("guest")]));
//! # Ok::<(), miruken::Error>(())
//! ```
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
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

use super::Subject;
use crate::{handler, BoxFuture, Composer, Creates, Error, Key};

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
trait DynModule: Send + Sync {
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
///
/// It deserializes from a json array of entries; `null` (a missing configuration
/// path) is an empty flow, which [`validate`](Flow::validate) rejects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flow(pub Vec<ModuleEntry>);

impl Flow {
    /// Fails with [`Error::Login`] when the flow has no modules or an entry is
    /// invalid.
    pub fn validate(&self) -> Result<(), Error> {
        self.check().map_err(Error::Login)
    }

    fn check(&self) -> Result<(), String> {
        if self.0.is_empty() {
            return Err("flow requires at least one module".into());
        }
        if self.0.iter().any(|entry| entry.module.is_empty()) {
            return Err("module is required".into());
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Flow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Option::<Vec<ModuleEntry>>::deserialize(deserializer).map(|e| Flow(e.unwrap_or_default()))
    }
}

/// A flow loads from configuration (`composer.config::<Flow>("login.flow1")`) and
/// is validated as it loads, failing with [`Error::Config`].
#[cfg(feature = "config")]
impl crate::config::Settings for Flow {
    fn validate(&self) -> Result<(), String> {
        self.check()
    }
}

/// Configurations load like flows.
#[cfg(feature = "config")]
impl crate::config::Settings for Configuration {
    fn validate(&self) -> Result<(), String> {
        self.0.values().try_for_each(Flow::check)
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

/// The options of a flow entry, given to the module factory as an
/// `Arc<ModuleOptions>` parameter (Go passes the `map[string]any` to the module's
/// constructor). It derefs to the json map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModuleOptions(pub Map<String, Value>);

impl ModuleOptions {
    /// The option called `name`, ignoring ASCII case (Go's modules compare option
    /// names with `strings.ToLower`, so `Debug` from an environment variable matches
    /// `debug`).
    pub fn get_ignore_case(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }
}

impl Deref for ModuleOptions {
    type Target = Map<String, Value>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A type-erased [`Module`]: what a `#[creates(key = "..")]` module factory returns.
#[derive(Clone)]
pub struct AnyModule(Arc<dyn DynModule>);

impl AnyModule {
    pub fn new(module: impl Module) -> Self {
        AnyModule(Arc::new(module))
    }

    /// Runs the module's [`login`](Module::login).
    pub async fn login(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        self.0.dyn_login(subject, composer).await
    }

    /// Runs the module's [`logout`](Module::logout).
    pub async fn logout(&self, subject: &Subject, composer: &Composer) -> Result<(), Error> {
        self.0.dyn_logout(subject, composer).await
    }
}

impl fmt::Debug for AnyModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AnyModule")
    }
}

enum Source {
    Flow(Flow),
    #[cfg(feature = "config")]
    Config(String),
}

#[derive(Default)]
struct ContextState {
    /// The flow's modules, created on the first login and kept: they remember what
    /// they added, for logout.
    modules: Option<Arc<[AnyModule]>>,
    subject: Option<Arc<Subject>>,
}

/// Runs a [`Flow`]'s modules to log a subject in and out (Go's `login.Context`).
///
/// [`login`](Context::login) creates each module by name on first use, then runs
/// them in order on a new [`Subject`]. If one fails, the modules that already
/// succeeded are logged out in reverse order and the error is returned as
/// [`Error::LoginFailed`]. A successful login is remembered: logging in again
/// returns the same subject until [`logout`](Context::logout).
pub struct Context {
    source: Source,
    state: Mutex<ContextState>,
}

impl Context {
    /// A context for `flow` (Go's `login.NewFlow`). An invalid flow fails with
    /// [`Error::Login`] (Go panics).
    pub fn new(flow: Flow) -> Result<Self, Error> {
        flow.validate()?;
        Ok(Self::with_source(Source::Flow(flow)))
    }

    /// A context for the flow at `path` in the application's configuration, loaded on
    /// the first login (Go's `login.New("login.flow1")`). Needs the
    /// [`config::Feature`](crate::config::Feature); a missing or invalid flow fails
    /// that login with [`Error::LoginFailed`] wrapping [`Error::Config`].
    ///
    /// # Panics
    ///
    /// When `path` is empty, like Go.
    #[cfg(feature = "config")]
    pub fn from_config(path: impl Into<String>) -> Self {
        let path = path.into();
        assert!(!path.is_empty(), "login: flow cannot be empty");
        Self::with_source(Source::Config(path))
    }

    fn with_source(source: Source) -> Self {
        Context {
            source,
            state: Mutex::new(ContextState::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, ContextState> {
        lock(&self.state)
    }

    /// The logged-in subject, if any.
    pub fn subject(&self) -> Option<Arc<Subject>> {
        self.state().subject.clone()
    }

    /// Authenticates a new subject with the flow's modules, or returns the subject
    /// already logged in.
    pub async fn login(&self, composer: &Composer) -> Result<Arc<Subject>, Error> {
        self.login_with(Arc::new(Subject::new()), composer).await
    }

    /// Like [`login`](Context::login), but authenticates `subject`, which may
    /// already carry credentials for the modules (the `jwt` module's bearer
    /// `Token`, say). A failed login leaves it as it
    /// was, apart from what the modules' logouts don't undo.
    pub async fn login_with(
        &self,
        subject: Arc<Subject>,
        composer: &Composer,
    ) -> Result<Arc<Subject>, Error> {
        if let Some(subject) = self.subject() {
            return Ok(subject);
        }
        let modules = self
            .modules(composer)
            .await
            .map_err(|e| Error::LoginFailed(Box::new(e)))?;
        for (i, module) in modules.iter().enumerate() {
            if let Err(e) = module.login(&subject, composer).await {
                // Undo the modules that succeeded; their errors are secondary.
                for done in modules[..i].iter().rev() {
                    let _ = done.logout(&subject, composer).await;
                }
                return Err(Error::LoginFailed(Box::new(e)));
            }
        }
        let mut state = self.state();
        // A concurrent login that finished first wins.
        Ok(state.subject.get_or_insert(subject).clone())
    }

    /// Logs the subject out of every module, in flow order, and forgets it. Fails
    /// with [`Error::Login`] when no one is logged in, or with the first module's
    /// error (the subject stays logged in).
    pub async fn logout(&self, composer: &Composer) -> Result<Arc<Subject>, Error> {
        let (subject, modules) = {
            let state = self.state();
            match (&state.subject, &state.modules) {
                (Some(subject), Some(modules)) => (subject.clone(), modules.clone()),
                _ => return Err(Error::Login("login must succeed first".into())),
            }
        };
        for module in modules.iter() {
            module.logout(&subject, composer).await?;
        }
        let mut state = self.state();
        if state
            .subject
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &subject))
        {
            state.subject = None;
        }
        Ok(subject)
    }

    async fn modules(&self, composer: &Composer) -> Result<Arc<[AnyModule]>, Error> {
        if let Some(modules) = self.state().modules.clone() {
            return Ok(modules);
        }
        let flow = match &self.source {
            Source::Flow(flow) => flow.clone(),
            #[cfg(feature = "config")]
            Source::Config(path) => (*composer.config::<Flow>(path).await?).clone(),
        };
        let mut modules = Vec::with_capacity(flow.0.len());
        for entry in flow.0 {
            modules.push(create_module(composer, entry).await?);
        }
        let modules: Arc<[AnyModule]> = modules.into();
        Ok(self.state().modules.get_or_insert(modules).clone())
    }
}

/// Creates the module `entry` names, giving the factory its options through a
/// stash (Go: `creates.Key[Module](miruken.BuildUp(h, miruken.With(opts)), name)`).
async fn create_module(composer: &Composer, entry: ModuleEntry) -> Result<AnyModule, Error> {
    let composer = composer.with_stash();
    composer.stash().put(ModuleOptions(entry.options));
    let module = composer
        .policy::<Creates>()
        .resolve_key::<AnyModule>(Key::name(entry.module.clone()))
        .await?
        .ok_or_else(|| Error::Login(format!("no login module \"{}\"", entry.module)))?;
    Ok((*module).clone())
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("Context");
        match &self.source {
            Source::Flow(flow) => d.field("flow", flow),
            #[cfg(feature = "config")]
            Source::Config(path) => d.field("config", path),
        };
        let state = self.state();
        d.field("subject", &state.subject).finish_non_exhaustive()
    }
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
