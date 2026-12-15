//! Security (Go's `security` packages): [`Subject`]s and their [`Principal`]s, the
//! [`Authorizes`] policy with [`Composer::authorize`](crate::Composer::authorize), the
//! [`Required`] authorization filter, pluggable [`login`] modules run by a
//! [`login::Context`], and the [`password`] and `jwt` (`jwt` feature) modules.
//!
//! A subject is usually stored in the context of a request (`ctx.store_shared(subject)`),
//! from where `#[policy(Authorizes)]` methods and the [`Required`] filter resolve it as
//! `Arc<Subject>`.
//!
//! ```
//! use std::sync::Arc;
//! use miruken::{block_on, handler, Setup};
//! use miruken::security::{Authorizes, Role, Subject};
//!
//! struct TransferFunds { amount: u64 }
//!
//! #[derive(Default)]
//! struct TransferPolicy;
//!
//! #[handler]
//! impl TransferPolicy {
//!     #[policy(Authorizes)]
//!     fn can_transfer(transfer: &TransferFunds, subject: Arc<Subject>) -> bool {
//!         transfer.amount < 10_000 || subject.has_all(&[&Role::new("manager")])
//!     }
//! }
//!
//! let ctx = Setup::new().handler::<TransferPolicy>().build();
//! ctx.store_shared(Arc::new(Subject::new()));
//! assert!(block_on(ctx.authorize(&TransferFunds { amount: 100 }))?);
//! assert!(!block_on(ctx.authorize(&TransferFunds { amount: 100_000 }))?);
//! # Ok::<(), miruken::Error>(())
//! ```

mod authorizes;
#[cfg(feature = "jwt")]
pub mod jwt;
pub mod login;
pub mod password;

pub use authorizes::{filter, AuthorizeOptions, Authorizes, Required, Requires, FILTER_ORDER};

use std::any::Any;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use crate::{Error, Instance};

/// Identifies a [`Subject`]: a user id, user name, role, group, ... (Go's
/// `security.Principal`).
///
/// Two principals are equal when they have the same concrete type and the same
/// [`name`](Principal::name), so `Role::new("admin") != Group::new("admin")`.
///
/// ```
/// use miruken::security::{Principal, Subject};
///
/// #[derive(Debug)]
/// struct UserId(u32);
///
/// impl Principal for UserId {
///     fn name(&self) -> &str {
///         "user-id"
///     }
/// }
///
/// let subject = Subject::new().with_principal(UserId(2));
/// assert_eq!(subject.first::<UserId>().map(|id| id.0), Some(2));
/// ```
pub trait Principal: Any + Send + Sync + fmt::Debug {
    fn name(&self) -> &str;
}

impl dyn Principal {
    /// This principal as `&dyn Any`, to downcast to its concrete type.
    pub fn as_any(&self) -> &dyn Any {
        self
    }

    /// Whether this principal is a `P`.
    pub fn is<P: Principal>(&self) -> bool {
        self.as_any().is::<P>()
    }

    /// This principal as a `P`, if it is one.
    pub fn downcast_ref<P: Principal>(&self) -> Option<&P> {
        self.as_any().downcast_ref()
    }
}

impl PartialEq for dyn Principal {
    fn eq(&self, other: &Self) -> bool {
        self.as_any().type_id() == other.as_any().type_id() && self.name() == other.name()
    }
}

impl Eq for dyn Principal {}

macro_rules! string_principal {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            pub fn new(name: impl Into<String>) -> Self {
                $name(name.into())
            }
        }

        impl Principal for $name {
            fn name(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )*};
}

string_principal! {
    /// The identity of a subject, e.g. a user id.
    Id;
    /// A user or account name, e.g. `test1`.
    User;
    /// The subject's email address.
    Email;
    /// A level of authorization, e.g. `operator`.
    Role;
    /// Users with common capabilities, e.g. `admin`.
    Group;
    /// A right granted to a user or group, e.g. `createWidget`.
    Entitlement;
}

/// Parses a principal written `kind:name`, such as `role:admin`.
///
/// The kinds are `id`, `user`, `email`, `role`, `group` and `entitlement`, and `scope`
/// (`jwt::Scope`) with the `jwt` feature, in any ASCII case. The name is everything
/// after the first colon, so `scope:orders:read` is the scope `orders:read`. Whitespace
/// around either part is ignored.
///
/// Fails with [`Error::InvalidPrincipal`] for anything else, including an empty name.
/// [`System`] has no kind, so text can't name the principal that bypasses security.
///
/// ```
/// use miruken::security::{parse_principal, Role};
///
/// let admin = parse_principal("role:admin")?;
/// assert_eq!(admin.downcast_ref::<Role>(), Some(&Role::new("admin")));
/// assert!(parse_principal("admin").is_err());
/// # Ok::<(), miruken::Error>(())
/// ```
pub fn parse_principal(text: &str) -> Result<Arc<dyn Principal>, Error> {
    let invalid = |reason: String| Error::InvalidPrincipal {
        principal: text.to_owned(),
        reason,
    };
    let Some((kind, name)) = text.split_once(':') else {
        return Err(invalid("expected `kind:name`".into()));
    };
    let (kind, name) = (kind.trim(), name.trim());
    if name.is_empty() {
        return Err(invalid("the name is required".into()));
    }
    Ok(match kind.to_ascii_lowercase().as_str() {
        "id" => Arc::new(Id::new(name)),
        "user" => Arc::new(User::new(name)),
        "email" => Arc::new(Email::new(name)),
        "role" => Arc::new(Role::new(name)),
        "group" => Arc::new(Group::new(name)),
        "entitlement" => Arc::new(Entitlement::new(name)),
        #[cfg(feature = "jwt")]
        "scope" => Arc::new(jwt::Scope::new(name)),
        _ => return Err(invalid(format!("unknown kind {kind:?}"))),
    })
}

/// Parses a comma-separated list of principals, such as `role:admin, group:ops`; see
/// [`parse_principal`]. Names in a list can't contain commas.
///
/// Every item must be a principal: an empty list or a stray comma is an error, so that
/// a mistake never reads as "nothing is required".
///
/// ```
/// use miruken::security::{parse_principals, Group, Role, Subject};
///
/// let subject = Subject::new();
/// subject.add_principals(parse_principals("role:admin, group:ops")?);
/// assert!(subject.has_all(&[&Role::new("admin"), &Group::new("ops")]));
/// # Ok::<(), miruken::Error>(())
/// ```
pub fn parse_principals(text: &str) -> Result<Vec<Arc<dyn Principal>>, Error> {
    text.split(',')
        .map(|item| parse_principal(item.trim()))
        .collect()
}

/// The principal of [`Subject::system`]: a subject that has it bypasses security
/// checks, e.g. for internal service-to-service calls (Go's `security.System`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct System;

impl Principal for System {
    fn name(&self) -> &str {
        "system"
    }
}

#[derive(Default)]
struct State {
    principals: Vec<Arc<dyn Principal>>,
    credentials: Vec<Instance>,
}

/// An entity that requests access to a resource: a process, machine, service or
/// user (Go's `security.Subject`).
///
/// It holds distinct principals (identities such as a user id, role or group) and
/// distinct credentials (security attributes such as passwords, certificates or
/// claims). Subjects are shared as `Arc<Subject>`, so every method takes `&self`.
pub struct Subject {
    state: Mutex<State>,
    system: bool,
}

/// Credentials compare by type and `PartialEq`, so they are stored with their
/// comparison.
fn same_credential<C: PartialEq + Send + Sync + 'static>(instance: &Instance, c: &C) -> bool {
    instance
        .value_any()
        .and_then(|v| v.downcast_ref::<C>())
        .is_some_and(|v| v == c)
}

impl Subject {
    /// A subject with no principals or credentials.
    pub fn new() -> Self {
        Subject {
            state: Mutex::new(State::default()),
            system: false,
        }
    }

    /// The immutable system subject, whose only principal is [`System`]. Security
    /// checks let it through.
    pub fn system() -> Arc<Subject> {
        static SYSTEM: OnceLock<Arc<Subject>> = OnceLock::new();
        SYSTEM
            .get_or_init(|| {
                Arc::new(Subject {
                    state: Mutex::new(State {
                        principals: vec![Arc::new(System)],
                        credentials: Vec::new(),
                    }),
                    system: true,
                })
            })
            .clone()
    }

    /// Whether this is [`Subject::system`].
    pub fn is_system(&self) -> bool {
        self.system
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// # Panics
    ///
    /// For the system subject, which is immutable.
    fn state_mut(&self) -> MutexGuard<'_, State> {
        assert!(!self.system, "system subject is immutable");
        self.state()
    }

    /// Whether the subject has any principals or credentials. The system subject is
    /// not authenticated.
    pub fn authenticated(&self) -> bool {
        if self.system {
            return false;
        }
        let state = self.state();
        !state.principals.is_empty() || !state.credentials.is_empty()
    }

    /// The subject's identities, in the order they were added.
    pub fn principals(&self) -> Vec<Arc<dyn Principal>> {
        self.state().principals.clone()
    }

    /// The subject's security attributes, in the order they were added.
    pub fn credentials(&self) -> Vec<Instance> {
        self.state().credentials.clone()
    }

    /// This subject with `principal` added.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    #[must_use]
    pub fn with_principal(self, principal: impl Principal) -> Self {
        self.add_principal(principal);
        self
    }

    /// This subject with `credential` added.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    #[must_use]
    pub fn with_credential<C: PartialEq + Send + Sync + 'static>(self, credential: C) -> Self {
        self.add_credential(credential);
        self
    }

    /// Adds `principal` unless the subject already has an equal one.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn add_principal(&self, principal: impl Principal) {
        self.add_principals([Arc::new(principal) as Arc<dyn Principal>]);
    }

    /// Adds each principal the subject doesn't already have.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn add_principals(&self, principals: impl IntoIterator<Item = Arc<dyn Principal>>) {
        let mut state = self.state_mut();
        for principal in principals {
            if !state.principals.iter().any(|p| **p == *principal) {
                state.principals.push(principal);
            }
        }
    }

    /// Removes every principal equal to one of `principals`.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn remove_principals(&self, principals: &[&dyn Principal]) {
        self.state_mut()
            .principals
            .retain(|p| !principals.iter().any(|r| **p == **r));
    }

    /// Adds `credential` unless the subject already has an equal one of the same type.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn add_credential<C: PartialEq + Send + Sync + 'static>(&self, credential: C) {
        let mut state = self.state_mut();
        if !state
            .credentials
            .iter()
            .any(|c| same_credential(c, &credential))
        {
            state.credentials.push(Instance::new(credential));
        }
    }

    /// Adds each credential the subject doesn't already have.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn add_credentials<C: PartialEq + Send + Sync + 'static>(
        &self,
        credentials: impl IntoIterator<Item = C>,
    ) {
        for credential in credentials {
            self.add_credential(credential);
        }
    }

    /// Removes the credentials of type `C` equal to `credential`.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn remove_credential<C: PartialEq + Send + Sync + 'static>(&self, credential: &C) {
        self.state_mut()
            .credentials
            .retain(|c| !same_credential(c, credential));
    }

    /// Removes every credential of type `C`.
    ///
    /// # Panics
    ///
    /// For the system subject, which is immutable.
    pub fn remove_credentials<C: Send + Sync + 'static>(&self) {
        self.state_mut().credentials.retain(|c| !c.is::<C>());
    }

    /// The first credential of type `C`.
    pub fn credential<C: Send + Sync + 'static>(&self) -> Option<Arc<C>> {
        self.state().credentials.iter().find_map(Instance::get::<C>)
    }

    /// Whether the subject has every one of `principals` (Go's `principal.All`).
    pub fn has_all(&self, principals: &[&dyn Principal]) -> bool {
        let state = self.state();
        principals
            .iter()
            .all(|r| state.principals.iter().any(|p| **p == **r))
    }

    /// Whether the subject has any of `principals` (Go's `principal.Any`).
    pub fn has_any(&self, principals: &[&dyn Principal]) -> bool {
        let state = self.state();
        principals
            .iter()
            .any(|r| state.principals.iter().any(|p| **p == **r))
    }

    /// The first principal of type `P` (Go's `principal.First`).
    pub fn first<P: Principal>(&self) -> Option<Arc<P>> {
        self.find::<P>().into_iter().next()
    }

    /// Every principal of type `P` (Go's `principal.Find`).
    pub fn find<P: Principal>(&self) -> Vec<Arc<P>> {
        self.state()
            .principals
            .iter()
            .filter_map(|p| {
                let any: Arc<dyn Any + Send + Sync> = p.clone();
                any.downcast::<P>().ok()
            })
            .collect()
    }
}

impl Default for Subject {
    fn default() -> Self {
        Subject::new()
    }
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.state();
        f.debug_struct("Subject")
            .field("system", &self.system)
            .field("principals", &state.principals)
            .field("credentials", &state.credentials)
            .finish()
    }
}
