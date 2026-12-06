use crate::error::{Result, invalid};
use jiff::{Timestamp, tz::TimeZone};

pub fn now() -> i64 {
    Timestamp::now().as_second()
}

fn ts(s: i64) -> Timestamp {
    // Out-of-range values clamp to the epoch instead of panicking.
    Timestamp::from_second(s).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub fn to_rfc3339(t: i64) -> String {
    ts(t).to_string()
}

pub fn parse_rfc3339(s: &str) -> Result<i64> {
    s.trim()
        .parse::<Timestamp>()
        .map(|t| t.as_second())
        .map_err(|_| invalid("", "invalid_time", "expected an RFC 3339 timestamp"))
}

/// Unix seconds of 00:00:00 UTC on the first day of the month containing `t`.
pub fn month_start_utc(t: i64) -> i64 {
    let first = TimeZone::UTC.to_datetime(ts(t)).date().first_of_month();
    TimeZone::UTC
        .to_timestamp(first.at(0, 0, 0, 0))
        .map(|z| z.as_second())
        .unwrap_or(t)
}

/// `YYYY-MM-DD` in UTC.
pub fn day_key(t: i64) -> String {
    TimeZone::UTC.to_datetime(ts(t)).date().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_roundtrip() {
        let t = 1_765_000_000;
        assert_eq!(parse_rfc3339(&to_rfc3339(t)).unwrap(), t);
        assert_eq!(
            parse_rfc3339("2026-12-06T07:00:00+07:00").unwrap(),
            parse_rfc3339("2026-12-06T00:00:00Z").unwrap()
        );
    }

    #[test]
    fn rfc3339_rejects_garbage() {
        assert!(parse_rfc3339("nope").is_err());
    }

    #[test]
    fn month_and_day() {
        let t = parse_rfc3339("2026-12-06T10:11:12Z").unwrap();
        assert_eq!(day_key(t), "2026-12-06");
        assert_eq!(to_rfc3339(month_start_utc(t)), "2026-12-01T00:00:00Z");
    }
}
