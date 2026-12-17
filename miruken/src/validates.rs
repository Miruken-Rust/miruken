//! Validation (Go's `validates` package): a [`Validates`] policy, structured
//! [`Outcome`]s, validation groups, and a [`filter`] that rejects invalid commands.
//!
//! Types that derive their rules can be validated too: the `validator` module (feature
//! `validator`) adapts the `validator` crate and the `garde` module (feature `garde`)
//! the `garde` crate. Register the adapter per type, e.g.
//! `Setup::new().install(validates::validator::register::<Player>())`.
//!
//! ```
//! use miruken::{block_on, handler, Setup};
//! use miruken::validates::{self, Validation};
//!
//! struct Player { first_name: String, age: u32 }
//!
//! #[derive(Default)]
//! struct PlayerValidator;
//!
//! #[handler]
//! impl PlayerValidator {
//!     #[validates]
//!     fn must_have_name(player: &Player, it: &Validation) {
//!         if player.first_name.is_empty() {
//!             it.add_error("FirstName", "\"First Name\" is required");
//!         }
//!     }
//!
//!     /// Runs only when the "Recreational" group is requested.
//!     #[validates(group = "Recreational")]
//!     fn ten_or_under(player: &Player, it: &Validation) {
//!         if player.age > 10 {
//!             it.add_error("Age", "player must be 10 years old or younger");
//!         }
//!     }
//! }
//!
//! let ctx = Setup::new().handler::<PlayerValidator>().build();
//! let player = Player { first_name: "".into(), age: 12 };
//! let outcome = block_on(ctx.validate(&player))?;
//! assert_eq!(outcome.to_string(), r#"FirstName: "First Name" is required"#);
//! let outcome = block_on(ctx.validate_groups(&player, ["Recreational"]))?;
//! assert_eq!(outcome.fields(), ["Age"]); // only the group's validators
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#[cfg(feature = "garde")]
pub mod garde;
#[cfg(feature = "validator")]
pub mod validator;

use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::{Mutex, MutexGuard};

use crate::{
    Callback, Composer, Error, Filter, FilterSpec, HandleContext, HandleResult, Handler, Handles,
    Key, Next, Outcome as BindingOutcome, Policy, PolicyRef, Variance,
};

/// The validation policy (Go's `validates.It`): contravariant on the validated
/// source; every matching validator runs. Methods: `#[validates]`.
#[derive(Debug)]
pub struct Validates;

impl Policy for Validates {
    const VARIANCE: Variance = Variance::Contravariant;
}

/// Requests every validation group. Validators without a group don't run then either.
pub const ALL_GROUPS: &str = "*";

/// Order of the validation [`filter`]: before filters with the default order.
pub const FILTER_ORDER: i32 = crate::filter::stage::VALIDATION;

/// The validation in progress, given to `#[validates]` methods as a `&Validation`
/// parameter (Go passes the `*validates.It` callback).
#[derive(Debug)]
pub struct Validation {
    groups: Vec<Cow<'static, str>>,
    outcome: Mutex<Outcome>,
}

impl Validation {
    fn new(groups: Vec<Cow<'static, str>>) -> Self {
        Validation {
            groups,
            outcome: Mutex::new(Outcome::default()),
        }
    }

    /// Records an error for a field path such as `"Name"`, `"Coach.License"` or
    /// `"Players[0]"` (`""` for the source itself).
    pub fn add_error(&self, path: &str, message: impl fmt::Display) {
        self.outcome().add_error(path, message);
    }

    /// The outcome so far, for richer edits.
    pub fn outcome(&self) -> MutexGuard<'_, Outcome> {
        self.outcome
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `group` was requested (`false` when no groups were).
    pub fn in_group(&self, group: &str) -> bool {
        self.groups.iter().any(|g| g == group || g == ALL_GROUPS)
    }

    pub fn groups(&self) -> &[Cow<'static, str>] {
        &self.groups
    }

    fn into_outcome(self) -> Outcome {
        self.outcome
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The errors recorded for one field: its own messages and, for paths such as
/// `Coach.License`, the outcome of the nested fields.
#[derive(Clone, Debug, Default, PartialEq)]
struct Field {
    messages: Vec<String>,
    nested: Option<Box<Outcome>>,
}

/// Structured validation errors keyed by field path (Go's `validates.Outcome`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    errors: BTreeMap<String, Field>,
}

/// A parsed field path: `Company.Name` → parents `[Company]`, last `Name`;
/// `Players[0]` and `Players.0` → parents `[Players]`, last `0`; `""` → last `""`.
struct Path {
    parents: Vec<String>,
    last: String,
}

impl Path {
    /// # Panics
    ///
    /// On an empty indexer such as `Players[]` (Go panics too): paths are written by
    /// validators, so this is a programming error.
    fn parse(path: &str) -> Path {
        let mut segments = Vec::new();
        let mut current = String::new();
        let mut chars = path.chars();
        while let Some(c) = chars.next() {
            match c {
                '.' => {
                    if !current.is_empty() {
                        segments.push(std::mem::take(&mut current));
                    }
                }
                '[' => {
                    if !current.is_empty() {
                        segments.push(std::mem::take(&mut current));
                    }
                    let index: String = chars.by_ref().take_while(|&c| c != ']').collect();
                    assert!(!index.is_empty(), "missing property index in {path:?}");
                    segments.push(index);
                }
                _ => current.push(c),
            }
        }
        match (current.is_empty(), segments.pop()) {
            // A trailing indexer (`Players[0]`) is the last segment.
            (true, Some(last)) => Path {
                parents: segments,
                last,
            },
            (_, popped) => {
                segments.extend(popped);
                Path {
                    parents: segments,
                    last: current,
                }
            }
        }
    }

    fn all(self) -> impl Iterator<Item = String> {
        self.parents.into_iter().chain(std::iter::once(self.last))
    }
}

impl Outcome {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// The top-level fields with errors, sorted.
    pub fn fields(&self) -> Vec<&str> {
        self.errors.keys().map(String::as_str).collect()
    }

    /// Adds an error at `path`, creating nested outcomes for `a.b` / `a[0]`.
    ///
    /// # Panics
    ///
    /// On a malformed path such as `Players[]`.
    pub fn add_error(&mut self, path: &str, message: impl fmt::Display) {
        let Path { parents, last } = Path::parse(path);
        let mut target = self;
        for segment in &parents {
            target = target.require_child(segment);
        }
        target
            .errors
            .entry(last)
            .or_default()
            .messages
            .push(message.to_string());
    }

    /// The error messages at `path` (not including nested ones).
    pub fn field_errors(&self, path: &str) -> Vec<&str> {
        let Path { parents, last } = Path::parse(path);
        let mut target = self;
        for segment in &parents {
            match target.child(segment) {
                Some(child) => target = child,
                None => return Vec::new(),
            }
        }
        match target.errors.get(&last) {
            Some(field) => field.messages.iter().map(String::as_str).collect(),
            None => Vec::new(),
        }
    }

    /// The nested outcome at `path`, if it has errors.
    pub fn path(&self, path: &str) -> Option<&Outcome> {
        let mut target = self;
        for segment in Path::parse(path).all() {
            target = target.child(&segment)?;
        }
        Some(target)
    }

    /// The nested outcome at `path`, created if needed.
    pub fn require_path(&mut self, path: &str) -> &mut Outcome {
        let mut target = self;
        for segment in Path::parse(path).all() {
            target = target.require_child(&segment);
        }
        target
    }

    /// Adds every error of `other` to this outcome.
    pub fn merge(&mut self, other: Outcome) {
        for (key, field) in other.errors {
            let target = self.errors.entry(key).or_default();
            target.messages.extend(field.messages);
            if let Some(nested) = field.nested {
                target
                    .nested
                    .get_or_insert_with(Box::default)
                    .merge(*nested);
            }
        }
    }

    fn child(&self, key: &str) -> Option<&Outcome> {
        self.errors.get(key)?.nested.as_deref()
    }

    fn require_child(&mut self, key: &str) -> &mut Outcome {
        self.errors
            .entry(key.to_string())
            .or_default()
            .nested
            .get_or_insert_with(Box::default)
    }
}

/// Formats like Go: `Company: (Name: "Name" can't be empty); Name: ...`. A field's
/// own messages come before its nested ones.
impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (key, field)) in self.errors.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            write!(f, "{key}: ")?;
            let nested = field.nested.as_deref().map(|o| format!("({o})"));
            let parts = field.messages.iter().cloned().chain(nested);
            for (j, part) in parts.enumerate() {
                if j > 0 {
                    f.write_str(", ")?;
                }
                f.write_str(&part)?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for Outcome {}

/// A source that keeps the [`Outcome`] of its validation (Go's
/// `SetValidationOutcome`).
///
/// Declare it with `#[implements(dyn ValidationAware)]` (see
/// [`Upcast`](crate::Upcast)) and register the type with
/// [`Setup::implements`](crate::Setup::implements): without the declaration the
/// outcome is not set. Every validation then sets it, valid or not:
/// [`Composer::validate`], [`Composer::validate_groups`] and the [`filter`], before
/// the handler runs. A validation that fails with an [`Error`] doesn't.
///
/// ```
/// use std::sync::Mutex;
/// use miruken::{block_on, validates, Implements, Setup};
/// use miruken::validates::{Outcome, Validation, ValidationAware};
///
/// #[derive(Default, Implements)]
/// #[implements(dyn ValidationAware)]
/// struct Player {
///     name: String,
///     outcome: Mutex<Option<Outcome>>,
/// }
///
/// impl ValidationAware for Player {
///     fn set_validation_outcome(&self, outcome: Outcome) {
///         *self.outcome.lock().unwrap() = Some(outcome);
///     }
/// }
///
/// #[validates]
/// fn must_have_name(player: &Player, it: &Validation) {
///     if player.name.is_empty() {
///         it.add_error("Name", "required");
///     }
/// }
///
/// let ctx = Setup::new()
///     .implements::<Player>()
///     .handler::<must_have_name>()
///     .build();
/// let player = Player::default();
/// let outcome = block_on(ctx.validate(&player))?;
/// assert_eq!(player.outcome.lock().unwrap().as_ref(), Some(&outcome));
/// # Ok::<(), miruken::Error>(())
/// ```
pub trait ValidationAware: Send + Sync {
    /// Receives the outcome, replacing that of an earlier validation. Sources are
    /// shared while they are validated and handled, so store it behind a `Mutex`.
    fn set_validation_outcome(&self, outcome: Outcome);
}

/// A type that validates itself (Go's `ValidateMe`), registered with
/// [`Setup::validate_me`](crate::Setup::validate_me).
///
/// Registered that way it has no group, so it runs only when no groups are requested. For
/// rules that belong to a group, call [`validate`](ValidateMe::validate) from a
/// `#[validates(group = "..")]` method, and check [`Validation::in_group`].
///
/// ```
/// use miruken::{block_on, Setup};
/// use miruken::validates::{ValidateMe, Validation};
///
/// struct CreateTeam { name: String }
///
/// impl ValidateMe for CreateTeam {
///     fn validate(&self, it: &Validation) {
///         if self.name == "Breakaway" {
///             it.add_error("Name", "\"Breakaway\" is a reserved name");
///         }
///     }
/// }
///
/// let ctx = Setup::new().validate_me::<CreateTeam>().build();
/// let outcome = block_on(ctx.validate(&CreateTeam { name: "Breakaway".into() }))?;
/// assert_eq!(outcome.to_string(), r#"Name: "Breakaway" is a reserved name"#);
/// # Ok::<(), miruken::Error>(())
/// ```
pub trait ValidateMe: Send + Sync {
    /// Records the errors of `self` in `it`.
    fn validate(&self, it: &Validation);
}

/// What a raw validator of `T` validates: the source and the validation in progress.
/// `None` if `cb` isn't a validation of a `T`, or if it requests groups: a raw handler has
/// no binding to declare one, so it is skipped like any validator without a group.
fn ungrouped<'a, T: Any>(cb: &Callback<'a>) -> Option<(&'a T, &'a Validation)> {
    if !cb.policy().is::<Validates>() || !cb.groups().is_empty() {
        return None;
    }
    Some((cb.input::<T>()?, cb.attachment::<Validation>()?))
}

/// Runs [`ValidateMe`] for `T`: [`Setup::validate_me`](crate::Setup::validate_me).
pub(crate) struct SelfValidator<T>(PhantomData<fn() -> T>);

impl<T> SelfValidator<T> {
    pub(crate) fn new() -> Self {
        SelfValidator(PhantomData)
    }
}

impl<T: ValidateMe + Any> Handler for SelfValidator<T> {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        _composer: &Composer,
    ) -> HandleResult {
        let Some((source, validation)) = ungrouped::<T>(cb) else {
            return HandleResult::NOT_HANDLED;
        };
        source.validate(validation);
        HandleResult::HANDLED
    }
}

/// Validates `source` and, if it is [`ValidationAware`], gives it the outcome.
async fn run(
    composer: &Composer,
    key: Key,
    source: &(dyn Any + Send + Sync),
    groups: Vec<Cow<'static, str>>,
) -> Result<Outcome, Error> {
    let validation = Validation::new(groups.clone());
    let result = {
        let mut cb =
            Callback::with_input_any(PolicyRef::of::<Validates>(), key, source).attach(&validation);
        for group in groups {
            cb = cb.group(group);
        }
        composer.handle(&mut cb, true).await
    };
    match result.error() {
        Some(e) => Err(e.clone()),
        None => {
            let outcome = validation.into_outcome();
            if let Some(aware) = composer.upcasts().cast_ref::<dyn ValidationAware>(source) {
                aware.set_validation_outcome(outcome.clone());
            }
            Ok(outcome)
        }
    }
}

impl Composer {
    /// Runs every validator for `source` that has no group (Go's
    /// `validates.Constraints(handler, source)`). Nothing to validate means valid.
    pub async fn validate<T: Any + Send + Sync>(&self, source: &T) -> Result<Outcome, Error> {
        run(self, Key::of::<T>(), source, Vec::new()).await
    }

    /// Runs only the validators in one of the given groups (`"*"` for every group). Those
    /// without a group don't run: call [`validate`](Composer::validate) too for them.
    /// Without any groups it is the same as `validate`.
    pub async fn validate_groups<T: Any + Send + Sync, G: Into<Cow<'static, str>>>(
        &self,
        source: &T,
        groups: impl IntoIterator<Item = G>,
    ) -> Result<Outcome, Error> {
        let groups = groups.into_iter().map(Into::into).collect();
        run(self, Key::of::<T>(), source, groups).await
    }
}

/// Validates each command before its handler runs and, optionally, the result after
/// (Go's `validates.Required` installed by `validates.Feature(..)`). Invalid input
/// fails with [`Error::Validation`] and the handler is not called.
#[derive(Debug)]
pub struct Required {
    output: bool,
}

/// The validation filter for [`Setup::filter_spec`](crate::Setup::filter_spec):
/// validates `#[handles]` inputs.
pub fn filter() -> FilterSpec {
    FilterSpec::instance(Required { output: false })
}

/// Like [`filter`], also validating handler results (Go's `validates.Output`).
pub fn filter_output() -> FilterSpec {
    FilterSpec::instance(Required { output: true })
}

fn check(outcome: Outcome) -> Result<(), Error> {
    if outcome.is_valid() {
        Ok(())
    } else {
        Err(Error::Validation(Box::new(outcome)))
    }
}

impl Filter for Required {
    fn order(&self) -> i32 {
        FILTER_ORDER
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<BindingOutcome, Error> {
        let cb = ctx.callback();
        let Some(input) = cb.input_any().filter(|_| cb.policy().is::<Handles>()) else {
            return next.pipe().await;
        };
        check(run(ctx.composer(), cb.key().clone(), input, Vec::new()).await?)?;
        let out = next.pipe().await?;
        if self.output {
            if let BindingOutcome::Value(result) = &out {
                if let Some(value) = result.value_any() {
                    check(run(ctx.composer(), result.key(), value, Vec::new()).await?)?;
                }
            }
        }
        Ok(out)
    }
}
