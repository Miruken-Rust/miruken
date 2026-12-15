//! `Timespan`. Go has no tests for it; its one use is the `logs` package's layout
//! `15:04:05.000000`.

use std::time::Duration;

use miruken::{Error, Timespan};

const HOUR: u64 = 60 * 60;

#[test]
fn writes_and_reads_gos_log_format() {
    for (duration, text) in [
        (Duration::ZERO, "00:00:00.000000"),
        (Duration::from_micros(1), "00:00:00.000001"),
        (Duration::from_millis(90_250), "00:01:30.250000"),
        (Duration::new(24 * HOUR - 1, 999_999_000), "23:59:59.999999"),
    ] {
        assert_eq!(Timespan(duration).to_string(), text);
        assert_eq!(text.parse::<Timespan>().unwrap(), Timespan(duration));
    }
}

#[test]
fn days_go_in_front() {
    // Go's clock layout would start over at 00:00:00.
    let span = Timespan(Duration::from_secs(24 * HOUR));
    assert_eq!(span.to_string(), "1.00:00:00.000000");
    for duration in [
        Duration::from_secs(24 * HOUR),
        Duration::new(400 * 24 * HOUR + 3 * HOUR + 4 * 60 + 5, 6_000),
        Duration::new(u64::MAX, 999_999_000),
    ] {
        let text = Timespan(duration).to_string();
        assert_eq!(text.parse::<Timespan>().unwrap().0, duration, "{text}");
    }
}

#[test]
fn precision_sets_the_fraction_digits() {
    let span = Timespan(Duration::new(5, 123_456_789));
    assert_eq!(span.to_string(), "00:00:05.123456", "cut, not rounded");
    assert_eq!(format!("{span:.0}"), "00:00:05");
    assert_eq!(format!("{span:.3}"), "00:00:05.123");
    let exact = format!("{span:.9}");
    assert_eq!(exact, "00:00:05.123456789");
    assert_eq!(exact.parse::<Timespan>().unwrap(), span);
    assert_eq!(format!("{span:.12}"), exact);
}

#[test]
fn reads_shorter_forms() {
    for (text, duration) in [
        ("01:30", Duration::from_secs(90 * 60)),
        ("00:00:07", Duration::from_secs(7)),
        ("00:00:07.5", Duration::from_millis(7_500)),
        // .NET writes seven digits.
        ("2.00:00:00.0000001", Duration::new(48 * HOUR, 100)),
    ] {
        assert_eq!(text.parse::<Timespan>().unwrap().0, duration, "{text}");
    }
}

#[test]
fn rejects_anything_else() {
    for text in [
        "",
        "7",
        "24:00:00",
        "00:60:00",
        "00:00:60",
        "1:00:00",
        "00:00:00:00",
        "-00:00:01",
        "+1.00:00:00",
        "00:+1:00",
        ".01:00:00",
        "00:00:00.",
        "00:00:00.1234567890",
        "00:00:00.+1",
        " 00:00:00",
        "99999999999999999.00:00:00",
        "\u{661}\u{661}:00:00",
    ] {
        match text.parse::<Timespan>() {
            Err(Error::InvalidTimespan(found)) => assert_eq!(found, text),
            other => panic!("{text:?}: {other:?}"),
        }
    }
}

#[cfg(feature = "json")]
#[test]
fn json_is_a_string() {
    use miruken::api::json::{self, Json};
    use miruken::{block_on, Setup};

    #[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq)]
    struct Job {
        timeout: Timespan,
    }

    let ctx = Setup::new().install(json::Feature::new()).build();
    let job = Job {
        timeout: Duration::from_millis(90_250).into(),
    };
    let text = block_on(json::to_string(&ctx, &job)).unwrap();
    assert_eq!(text, r#"{"timeout":"00:01:30.250000"}"#);
    let back: Job = block_on(Json::new(&ctx).decode_slice(text.as_bytes())).unwrap();
    assert_eq!(back, job);

    let err = block_on(json::from_slice::<Job>(&ctx, br#"{"timeout":"soon"}"#)).unwrap_err();
    assert!(err.to_string().contains("invalid timespan"), "{err}");
}
