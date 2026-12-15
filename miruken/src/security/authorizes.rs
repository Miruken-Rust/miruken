//! Go's `security/authorizes`: the [`Authorizes`] policy and the [`Required`] filter.

use std::any::{type_name, Any};
use std::str::FromStr;
use std::sync::Arc;

use super::{parse_principals, Principal, Role, Subject, System};
use crate::{
    Callback, Composer, Error, Filter, FilterSpec, HandleContext, Handles, Key, Next, Outcome,
    Policy, PolicyRef, Variance,
};

/// The authorization policy (Go's `authorizes.It`): "may the subject perform this
/// action?". Contravariant on the action. Methods are written
/// `#[policy(Authorizes)] fn can_x(action: &DoX, subject: Arc<Subject>) -> bool` (or
/// `async fn`); the first one that answers decides.
#[derive(Debug)]
pub struct Authorizes;

impl Policy for Authorizes {
    const VARIANCE: Variance = Variance::Contravariant;
}

/// Where the [`Required`] filter runs: outside validation
/// ([`validates::FILTER_ORDER`](crate::validates::FILTER_ORDER)), so unauthorized
/// commands are rejected before they are validated, and inside logging.
pub const FILTER_ORDER: i32 = crate::filter::stage::AUTHORIZATION;

/// Controls [`Composer::authorize_with`] (Go's `authorizes.Options`). Add it as
/// [`Options`](crate::Options) (`ctx.with_options(AuthorizeOptions { require_policy:
/// true })`, or `Setup::with_options`) to change what [`Composer::authorize`] and the
/// [`Required`] filter do.
///
/// Options stored in a context (`ctx.store(..)`) are still read, after every layer's,
/// for one release; prefer `with_options`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::Options)]
pub struct AuthorizeOptions {
    /// Deny actions no `#[policy(Authorizes)]` method answers. By default they are
    /// granted.
    pub require_policy: bool,
}

impl Composer {
    /// Whether the subject may perform `action` (Go's `authorizes.Access`): the
    /// answer of the first `#[policy(Authorizes)]` method for it. When none answers,
    /// the action is granted unless the composer's [`AuthorizeOptions`] require a
    /// policy.
    ///
    /// Go's `Access(h, action, constraints...)` is
    /// `ctx.with_constraint(c).authorize(&action)`: only policy methods declaring a
    /// matching constraint (`#[policy(Authorizes, named = "fast")]`) answer.
    pub async fn authorize<A: Any + Send + Sync>(&self, action: &A) -> Result<bool, Error> {
        let options = self.authorize_options().await?;
        self.authorize_any(Key::of::<A>(), action, options).await
    }

    /// Like [`authorize`](Composer::authorize) with explicit options.
    pub async fn authorize_with<A: Any + Send + Sync>(
        &self,
        action: &A,
        options: AuthorizeOptions,
    ) -> Result<bool, Error> {
        self.authorize_any(Key::of::<A>(), action, options).await
    }

    /// Like [`authorize_with`](Composer::authorize_with) for an action whose type is
    /// erased; `key` describes its concrete type.
    pub async fn authorize_any(
        &self,
        key: Key,
        action: &(dyn Any + Send + Sync),
        options: AuthorizeOptions,
    ) -> Result<bool, Error> {
        let mut cb = Callback::with_input_any(PolicyRef::of::<Authorizes>(), key, action);
        let result = self.handle(&mut cb, false).await;
        if let Some(e) = result.error() {
            return Err(e.clone());
        }
        if !result.is_handled() {
            return Ok(!options.require_policy);
        }
        let answer = cb
            .into_results()
            .into_iter()
            .next()
            .ok_or(Error::NoResponse)?;
        answer
            .get::<bool>()
            .map(|granted| *granted)
            .ok_or_else(|| Error::TypeMismatch {
                context: "authorization".into(),
                expected: type_name::<bool>().into(),
                found: answer.type_name().into(),
            })
    }

    /// The composer's [`AuthorizeOptions`], then those stored in the context (the
    /// fallback kept for one release), or the defaults.
    async fn authorize_options(&self) -> Result<AuthorizeOptions, Error> {
        let mut options = self.options::<AuthorizeOptions>().unwrap_or_default();
        // The caller's constraints are for the action, not for this lookup.
        if let Some(stored) = self.inherited().resolve::<AuthorizeOptions>().await? {
            crate::Options::merge(&mut options, &stored);
        }
        Ok(options)
    }
}

/// Authorizes each command before its handler runs (Go's `authorizes.Required`).
///
/// For a `#[handles]` callback it resolves the `Arc<Subject>`:
/// - without one the binding is not handled;
/// - a subject with the [`System`] principal skips every check;
/// - the subject must have every principal listed on the filter, and every one a
///   [`Requires`] in the binding's metadata (`#[meta(Requires::roles([..]))]`) names;
/// - then [`Composer::authorize`] must grant the command.
///
/// Otherwise it fails with [`Error::AccessDenied`] and the handler is not called.
/// Use it per method with `#[filter(instance = Required::new())]`, or for every
/// handler through [`filter`]. It is required, so it also runs on `skip_filters`
/// bindings.
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, handles, Error, Setup};
/// use miruken::security::{Required, Role, Subject};
///
/// struct Shutdown;
///
/// #[handles]
/// #[filter(instance = Required::principals([Role::new("admin")]))]
/// fn shutdown(_cmd: &Shutdown) {}
///
/// let ctx = Setup::new().handler::<shutdown>().build();
/// ctx.store_shared(Arc::new(Subject::new()));
/// assert!(matches!(block_on(ctx.command(&Shutdown)), Err(Error::AccessDenied { .. })));
///
/// let admin = ctx.child();
/// admin.store_shared(Arc::new(Subject::new().with_principal(Role::new("admin"))));
/// assert!(block_on(admin.command(&Shutdown)).is_ok());
/// ```
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct Required {
    principals: Vec<Arc<dyn Principal>>,
    require_policy: bool,
}

impl Required {
    /// Requires only that a policy, if any, grants the command.
    pub fn new() -> Self {
        Required::default()
    }

    /// Also requires the subject to have every one of `principals`.
    pub fn principals<P: Principal>(principals: impl IntoIterator<Item = P>) -> Self {
        Required {
            principals: principals
                .into_iter()
                .map(|p| Arc::new(p) as Arc<dyn Principal>)
                .collect(),
            require_policy: false,
        }
    }

    /// Also requires the subject to have `principal`.
    pub fn principal(mut self, principal: impl Principal) -> Self {
        self.principals.push(Arc::new(principal));
        self
    }

    /// Denies commands no `#[policy(Authorizes)]` method answers, whatever the
    /// context's [`AuthorizeOptions`].
    pub fn require_policy(mut self) -> Self {
        self.require_policy = true;
        self
    }
}

/// Binding metadata naming principals a subject must have (Go's principal metadata
/// on a binding, which `authorizes.Required` checks): the [`Required`] filter denies
/// the command unless the subject has every principal of every `Requires` on the
/// binding, as well as the filter's own. [`Requires::parse`] takes them as text.
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, handles, Error, Setup};
/// use miruken::security::{self, Requires, Role, Subject};
///
/// struct Shutdown;
///
/// #[handles]
/// #[meta(Requires::roles(["admin"]))]
/// fn shutdown(_cmd: &Shutdown) {}
///
/// let ctx = Setup::new().handler::<shutdown>().filter_spec(security::filter()).build();
/// ctx.store_shared(Arc::new(Subject::new()));
/// assert!(matches!(block_on(ctx.command(&Shutdown)), Err(Error::AccessDenied { .. })));
///
/// let admin = ctx.child();
/// admin.store_shared(Arc::new(Subject::new().with_principal(Role::new("admin"))));
/// assert!(block_on(admin.command(&Shutdown)).is_ok());
/// ```
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct Requires {
    principals: Vec<Arc<dyn Principal>>,
}

impl Requires {
    /// Requires `principals`.
    pub fn principals<P: Principal>(principals: impl IntoIterator<Item = P>) -> Self {
        Requires {
            principals: principals
                .into_iter()
                .map(|p| Arc::new(p) as Arc<dyn Principal>)
                .collect(),
        }
    }

    /// Requires a [`Role`] for each of `roles`.
    pub fn roles<R: Into<String>>(roles: impl IntoIterator<Item = R>) -> Self {
        Requires::principals(roles.into_iter().map(Role::new))
    }

    /// Requires the principals listed in `text`, such as `"role:admin, group:ops"` (see
    /// [`parse_principals`]). It is meant for literals in metadata, where Go declares
    /// principals in struct tags; parse other text with [`FromStr`], which returns the
    /// error.
    ///
    /// # Panics
    ///
    /// If `text` is not a list of principals. In metadata that is when the handler is
    /// registered, not when it is called.
    ///
    /// ```
    /// use miruken::handles;
    /// use miruken::security::Requires;
    ///
    /// struct Shutdown;
    ///
    /// #[handles]
    /// #[meta(Requires::parse("role:admin, group:ops"))]
    /// fn shutdown(_cmd: &Shutdown) {}
    /// ```
    pub fn parse(text: &str) -> Self {
        match text.parse() {
            Ok(requires) => requires,
            Err(e) => panic!("{e}"),
        }
    }

    /// Also requires `principal`.
    pub fn principal(mut self, principal: impl Principal) -> Self {
        self.principals.push(Arc::new(principal));
        self
    }

    /// The required principals.
    pub fn required(&self) -> &[Arc<dyn Principal>] {
        &self.principals
    }
}

impl FromStr for Requires {
    type Err = Error;

    /// Parses a list of principals; see [`parse_principals`].
    fn from_str(text: &str) -> Result<Self, Error> {
        Ok(Requires {
            principals: parse_principals(text)?,
        })
    }
}

/// The authorization filter for [`Setup::filter_spec`](crate::Setup::filter_spec):
/// authorizes every `#[handles]` input. Every command then needs a subject.
pub fn filter() -> FilterSpec {
    FilterSpec::instance(Required::new())
}

impl Filter for Required {
    fn order(&self) -> i32 {
        FILTER_ORDER
    }

    fn required(&self) -> bool {
        true
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let cb = ctx.callback();
        let Some(input) = cb.input_any().filter(|_| cb.policy().is::<Handles>()) else {
            return next.pipe().await;
        };
        let composer = ctx.composer();
        let Some(subject) = composer.resolve::<Subject>().await? else {
            return next.abort();
        };
        if subject.has_all(&[&System]) {
            return next.pipe().await;
        }
        let denied = || Error::AccessDenied {
            action: cb.key().to_string(),
        };
        // The filter's principals, then those of the binding's `Requires` metadata
        // (Go's `checkBindingPrincipals`).
        let required: Vec<&dyn Principal> = self
            .principals
            .iter()
            .chain(
                ctx.binding()
                    .metadata_all::<Requires>()
                    .flat_map(|r| r.principals.iter()),
            )
            .map(|p| &**p)
            .collect();
        if !subject.has_all(&required) {
            return Err(denied());
        }
        let mut options = composer.authorize_options().await?;
        options.require_policy |= self.require_policy;
        if !composer
            .authorize_any(cb.key().clone(), input, options)
            .await?
        {
            return Err(denied());
        }
        next.pipe().await
    }
}
