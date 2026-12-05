//! The package clock: UTC, whole seconds (the PHP twin stores `Y-m-d H:i:s`).

use laravel::time::Timestamp;

/// Now, cut to the second.
pub(crate) fn now() -> Timestamp {
    whole(laravel::now().timestamp())
}

/// `at`, cut to the second.
pub(crate) fn whole(at: Timestamp) -> Timestamp {
    Timestamp::from_second(at.as_second()).unwrap_or(at)
}

/// `at` plus `seconds` (saturating at the calendar's ends).
pub(crate) fn plus(at: Timestamp, seconds: i64) -> Timestamp {
    Timestamp::from_second(at.as_second().saturating_add(seconds)).unwrap_or(if seconds < 0 {
        Timestamp::MIN
    } else {
        Timestamp::MAX
    })
}

/// `2026-11-08T12:00:00Z` (PHP's `Y-m-d\TH:i:s\Z`).
pub(crate) fn zulu(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}
