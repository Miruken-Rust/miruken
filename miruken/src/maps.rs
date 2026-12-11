//! Map formats (Go's `maps/format.go`): a [`Format`] is a [`Constraint`] that picks
//! `#[maps]` bindings by the format a value is mapped *to* or *from*, such as
//! `"application/json"`.
//!
//! A binding declares its format with `#[maps(to = "..")]` or `#[maps(from = "..")]`;
//! a call requires one with [`Composer::map_to`](crate::Composer::map_to) and
//! [`Composer::map_from`](crate::Composer::map_from) (or
//! [`with_constraint`](crate::Composer::with_constraint) and a [`Format`]). The key is
//! still the (source type, target type) pair, so `map_to::<String>(&data, "x")` only
//! reaches bindings that map the source to a `String`.
//!
//! A format string is matched by a rule (Go's `FormatRule`):
//!
//! | Format | Rule | On a binding, matches a call for |
//! |---|---|---|
//! | `application/json` | [`Equals`](FormatRule::Equals) | `application/json` |
//! | `/hello` | [`StartsWith`](FormatRule::StartsWith) | `hello`, `hellohello` |
//! | `world/` | [`EndsWith`](FormatRule::EndsWith) | `world`, `theworld` |
//! | `/J\d+!/` | [`Pattern`](FormatRule::Pattern) (`regex` feature) | `J9!` |
//! | `*` | [`All`](FormatRule::All) | any format |
//!
//! A call may use the rules too: `map_to(&v, "/app")` reaches a binding for
//! `"application/json"` or for `"/app"`, and `"*"` any binding with a format in that
//! direction. `//x//` escapes the slashes: it is the plain name `/x/`.
//!
//! ```
//! use miruken::{block_on, handler, Setup};
//!
//! struct Player { id: u32, name: &'static str }
//!
//! #[derive(Default)]
//! struct PlayerFormats;
//!
//! #[handler]
//! impl PlayerFormats {
//!     #[maps(to = "application/json")]
//!     fn to_json(player: &Player) -> String {
//!         format!(r#"{{"id":{},"name":"{}"}}"#, player.id, player.name)
//!     }
//!
//!     #[maps(to = "/text")]   // any format starting with "text"
//!     fn to_text(player: &Player) -> String {
//!         format!("{} {}", player.id, player.name)
//!     }
//! }
//!
//! let ctx = Setup::new().handler::<PlayerFormats>().build();
//! let player = Player { id: 1, name: "Tim" };
//! let json: String = block_on(ctx.map_to(&player, "application/json"))?;
//! assert_eq!(json, r#"{"id":1,"name":"Tim"}"#);
//! assert_eq!(block_on(ctx.map_to::<String>(&player, "text/plain"))?, "1 Tim");
//! assert!(block_on(ctx.map_to::<String>(&player, "application/xml")).is_err());
//! # Ok::<(), miruken::Error>(())
//! ```

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use crate::constraint::{self, Constraint};
use crate::{Error, HandleContext};

/// Which way a [`Format`] maps (Go's `maps.Direction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Direction {
    /// Into the format: `#[maps(to = "..")]`, [`Composer::map_to`](crate::Composer::map_to).
    To,
    /// Out of the format: `#[maps(from = "..")]`,
    /// [`Composer::map_from`](crate::Composer::map_from).
    From,
}

/// How a [`Format`]'s name is matched (Go's `maps.FormatRule`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FormatRule {
    /// `name`: the same name.
    Equals,
    /// `/name`: names starting with `name`.
    StartsWith,
    /// `name/`: names ending with `name`.
    EndsWith,
    /// `/regex/`: names the regular expression matches (`regex` feature).
    Pattern,
    /// `*`: every name.
    All,
}

/// A format to map to or from, with optional params (Go's `maps.Format`): a required
/// [`Constraint`], declared by `#[maps(to = "..")]`/`#[maps(from = "..")]` bindings and
/// required by [`Composer::map_to`](crate::Composer::map_to) and
/// [`map_from`](crate::Composer::map_from). See the [module docs](self) for the rules.
///
/// A binding reads the call's format, and its params, from its
/// [`HandleContext`]: [`Format::requested`].
#[derive(Clone)]
pub struct Format {
    name: String,
    direction: Direction,
    rule: FormatRule,
    #[cfg(feature = "regex")]
    pattern: Option<regex::Regex>,
    params: BTreeMap<String, String>,
}

impl Format {
    /// A format to map to.
    ///
    /// # Panics
    ///
    /// When `format` is invalid (see [`parse`](Format::parse)); use `parse` for a
    /// format that isn't a literal.
    pub fn to(format: &str) -> Self {
        Self::or_panic(Self::parse(Direction::To, format))
    }

    /// A format to map from.
    ///
    /// # Panics
    ///
    /// When `format` is invalid (see [`parse`](Format::parse)).
    pub fn from(format: &str) -> Self {
        Self::or_panic(Self::parse(Direction::From, format))
    }

    #[allow(clippy::panic)]
    fn or_panic(format: Result<Format, Error>) -> Format {
        match format {
            Ok(format) => format,
            Err(e) => panic!("{e}"),
        }
    }

    /// Parses `format` (Go's `Format.parse`). Fails with [`Error::InvalidFormat`] when
    /// the name is empty, or a pattern is invalid or the `regex` feature is off.
    pub fn parse(direction: Direction, format: &str) -> Result<Self, Error> {
        let invalid = |reason: &str| Error::InvalidFormat {
            format: format.into(),
            reason: reason.into(),
        };
        let mut f = Format {
            name: String::new(),
            direction,
            rule: FormatRule::Equals,
            #[cfg(feature = "regex")]
            pattern: None,
            params: BTreeMap::new(),
        };
        let trimmed = format.trim();
        if trimmed == "*" {
            f.rule = FormatRule::All;
            f.name = "*".into();
            return Ok(f);
        }
        let (mut start, mut end) = (0, 0);
        let (mut starts_with, mut ends_with) = (false, false);
        if trimmed.starts_with("//") {
            start = 1;
        } else if trimmed.starts_with('/') {
            start = 1;
            starts_with = true;
        }
        if trimmed.ends_with("//") {
            end = 1;
        } else if trimmed.ends_with('/') {
            end = 1;
            ends_with = true;
        }
        let name = trimmed
            .get(start..trimmed.len().saturating_sub(end))
            .unwrap_or_default()
            .trim();
        if name.is_empty() {
            return Err(invalid("empty format name"));
        }
        f.rule = match (starts_with, ends_with) {
            (true, true) => {
                #[cfg(feature = "regex")]
                {
                    f.pattern = Some(regex::Regex::new(name).map_err(|e| invalid(&e.to_string()))?);
                    FormatRule::Pattern
                }
                #[cfg(not(feature = "regex"))]
                return Err(invalid("pattern formats need the `regex` feature"));
            }
            (true, false) => FormatRule::StartsWith,
            (false, true) => FormatRule::EndsWith,
            (false, false) => FormatRule::Equals,
        };
        f.name = name.into();
        Ok(f)
    }

    /// This format with param `key` set to `value` (Go's `params`).
    #[must_use]
    pub fn param(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.params.insert(key.into(), value.into());
        self
    }

    /// The name, without the rule's slashes (`"*"` for [`FormatRule::All`]).
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    pub fn rule(&self) -> FormatRule {
        self.rule
    }

    /// Every param, ordered by key.
    pub fn params(&self) -> &BTreeMap<String, String> {
        &self.params
    }

    /// The value of param `key`.
    pub fn get_param(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(String::as_str)
    }

    /// The same format in the other direction (Go's `FlipDirection`).
    #[must_use]
    pub fn flip_direction(&self) -> Self {
        let mut flip = self.clone();
        flip.direction = match self.direction {
            Direction::To => Direction::From,
            Direction::From => Direction::To,
        };
        flip
    }

    /// The format the callback in `ctx` requires, if any: how a `#[maps]` binding
    /// declared for a rule reads the call's exact format and params.
    pub fn requested<'a>(ctx: &HandleContext<'a>) -> Option<&'a Format> {
        constraint::first::<Format>(ctx.callback().constraints())
    }

    fn matches_pattern(&self, _name: &str) -> bool {
        #[cfg(feature = "regex")]
        if let Some(pattern) = &self.pattern {
            return pattern.is_match(_name);
        }
        false
    }

    /// Go's `Format.Satisfies`, with `self` the binding's format and `required` the
    /// call's.
    fn satisfies_format(&self, required: &Format) -> bool {
        use FormatRule::*;
        if self.direction != required.direction {
            return false;
        }
        if self.rule == All || required.rule == All {
            return true;
        }
        let (name, rname) = (self.name.as_str(), required.name.as_str());
        match (required.rule, self.rule) {
            (Equals, Equals) => rname == name,
            (Equals, StartsWith) => rname.starts_with(name),
            (Equals, EndsWith) => rname.ends_with(name),
            (Equals, Pattern) => self.matches_pattern(rname),
            (StartsWith, Equals) | (StartsWith, StartsWith) => name.starts_with(rname),
            (StartsWith, Pattern) => self.matches_pattern(rname),
            (EndsWith, Equals) | (EndsWith, EndsWith) => name.ends_with(rname),
            (EndsWith, Pattern) => self.matches_pattern(rname),
            (Pattern, Equals) | (Pattern, StartsWith) | (Pattern, EndsWith) => {
                required.matches_pattern(name)
            }
            _ => false,
        }
    }
}

impl Constraint for Format {
    fn required(&self) -> bool {
        true
    }

    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required
            .and_then(|r| r.downcast_ref::<Format>())
            .is_some_and(|r| self.satisfies_format(r))
    }
}

impl PartialEq for Format {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.direction == other.direction
            && self.rule == other.rule
            && self.params == other.params
    }
}

impl fmt::Debug for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let dir = match self.direction {
            Direction::To => "to",
            Direction::From => "from",
        };
        let name = match self.rule {
            FormatRule::Equals | FormatRule::All => Cow::Borrowed(self.name.as_str()),
            FormatRule::StartsWith => Cow::Owned(format!("/{}", self.name)),
            FormatRule::EndsWith => Cow::Owned(format!("{}/", self.name)),
            FormatRule::Pattern => Cow::Owned(format!("/{}/", self.name)),
        };
        write!(f, "Format({dir} {name:?}")?;
        if !self.params.is_empty() {
            write!(f, " {:?}", self.params)?;
        }
        f.write_str(")")
    }
}

/// What [`Composer::map_to`](crate::Composer::map_to) and
/// [`map_from`](crate::Composer::map_from) accept as a format: a string, parsed in the
/// method's direction, or a [`Format`], used as it is.
pub trait IntoFormat {
    fn into_format(self, direction: Direction) -> Result<Format, Error>;
}

impl IntoFormat for Format {
    fn into_format(self, _direction: Direction) -> Result<Format, Error> {
        Ok(self)
    }
}

impl IntoFormat for &str {
    fn into_format(self, direction: Direction) -> Result<Format, Error> {
        Format::parse(direction, self)
    }
}

impl IntoFormat for String {
    fn into_format(self, direction: Direction) -> Result<Format, Error> {
        Format::parse(direction, &self)
    }
}

impl IntoFormat for &String {
    fn into_format(self, direction: Direction) -> Result<Format, Error> {
        Format::parse(direction, self)
    }
}

impl IntoFormat for Cow<'_, str> {
    fn into_format(self, direction: Direction) -> Result<Format, Error> {
        Format::parse(direction, &self)
    }
}
