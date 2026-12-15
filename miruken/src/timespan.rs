use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use crate::Error;

/// A duration written as a clock reading (Go's `miruken.Timespan`), such as
/// `00:01:30.250000`.
///
/// `Display` writes `[d.]hh:mm:ss.ffffff`. Up to a day that is what Go's `logs` package
/// writes (the layout `15:04:05.000000`); Go's layout starts over after 24 hours, while
/// this puts the days in front, the way .NET's `TimeSpan` does. Six digits cut the time
/// to the microsecond; a precision from 0 to 9 changes that: `{:.0}` writes whole seconds
/// and `{:.9}` loses nothing.
///
/// `FromStr` reads `[d.]hh:mm[:ss[.f]]` with up to nine fraction digits, and fails with
/// [`Error::InvalidTimespan`] on anything else. There are no negative timespans, since a
/// [`Duration`] has none. With the `json` feature it serializes as that string, to the
/// microsecond.
///
/// ```
/// use std::time::Duration;
/// use miruken::Timespan;
///
/// let span = Timespan(Duration::from_millis(90_250));
/// assert_eq!(span.to_string(), "00:01:30.250000");
/// assert_eq!(format!("{span:.0}"), "00:01:30");
/// assert_eq!("1.02:00:00".parse::<Timespan>()?.0, Duration::from_secs(26 * 60 * 60));
/// # Ok::<(), miruken::Error>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timespan(pub Duration);

const DAY: u64 = 24 * 60 * 60;

impl From<Duration> for Timespan {
    fn from(duration: Duration) -> Self {
        Timespan(duration)
    }
}

impl From<Timespan> for Duration {
    fn from(span: Timespan) -> Self {
        span.0
    }
}

impl fmt::Display for Timespan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let total = self.0.as_secs();
        let (days, secs) = (total / DAY, total % DAY);
        if days > 0 {
            write!(f, "{days}.")?;
        }
        let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
        write!(f, "{hours:02}:{minutes:02}:{seconds:02}")?;
        let digits = f.precision().unwrap_or(6).min(9);
        if digits > 0 {
            let nanos = format!("{:09}", self.0.subsec_nanos());
            write!(f, ".{}", &nanos[..digits])?;
        }
        Ok(())
    }
}

impl FromStr for Timespan {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Error> {
        parse(text)
            .map(Timespan)
            .ok_or_else(|| Error::InvalidTimespan(text.into()))
    }
}

fn parse(text: &str) -> Option<Duration> {
    let mut parts = text.split(':');
    let (hours, minutes) = (parts.next()?, parts.next()?);
    let seconds = parts.next().unwrap_or("00");
    if parts.next().is_some() {
        return None;
    }
    let (days, hours) = match hours.split_once('.') {
        Some((days, hours)) => (digits(days)?, hours),
        None => (0, hours),
    };
    let (seconds, nanos) = match seconds.split_once('.') {
        Some((seconds, fraction)) => (seconds, fraction_nanos(fraction)?),
        None => (seconds, 0),
    };
    let time = two_digits(hours, 24)? * 3600 + two_digits(minutes, 60)? * 60;
    let secs = days
        .checked_mul(DAY)?
        .checked_add(time + two_digits(seconds, 60)?)?;
    Some(Duration::new(secs, nanos))
}

/// Digits only: `u64::from_str` would also take a `+`.
fn digits(text: &str) -> Option<u64> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn two_digits(text: &str, below: u64) -> Option<u64> {
    (text.len() == 2)
        .then(|| digits(text))?
        .filter(|n| *n < below)
}

fn fraction_nanos(fraction: &str) -> Option<u32> {
    if fraction.len() > 9 {
        return None;
    }
    digits(fraction)?;
    format!("{fraction:0<9}").parse().ok()
}

#[cfg(feature = "json")]
impl serde::Serialize for Timespan {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(feature = "json")]
impl<'de> serde::Deserialize<'de> for Timespan {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}
