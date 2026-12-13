//! pt-BR formatting of dates and numbers (no locale/timezone database: the
//! workshop's fixed UTC offset is used; Brazil has no daylight saving time).

use crate::model::TimestampMs;

/// Civil date (year, month, day) from days since 1970-01-01 (proleptic
/// Gregorian calendar, H. Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Days since 1970-01-01 of a civil date (inverse of [`civil_from_days`]).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses an ISO-8601 UTC timestamp as written by the diagnostic core:
/// `YYYY-MM-DDTHH:MM:SS[.fff](Z|±HH:MM)`. Returns Unix milliseconds.
#[must_use]
pub fn parse_iso8601(text: &str) -> Option<TimestampMs> {
    let t = text.trim();
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = t.get(range)?;
        if part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let sep = |i: usize, c: &[u8]| t.as_bytes().get(i).is_some_and(|b| c.contains(b));
    if !(sep(4, b"-") && sep(7, b"-") && sep(10, b"Tt ") && sep(13, b":") && sep(16, b":")) {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut rest = t.get(19..)?;
    let mut millis = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let ms: String = frac.get(..digits)?.chars().take(3).collect::<String>();
        let ms = format!("{ms:0<3}");
        millis = ms.parse::<i64>().ok()?;
        rest = frac.get(digits..)?;
    }
    let offset_minutes = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let hh: i64 = rest.get(1..3)?.parse().ok()?;
            let mm: i64 = rest.get(4..6)?.parse().ok()?;
            if rest.len() != 6 || rest.as_bytes().get(3) != Some(&b':') {
                return None;
            }
            sign * (hh * 60 + mm)
        }
    };
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second - offset_minutes * 60;
    Some(secs * 1000 + millis)
}

/// Local date and time parts: (year, month, day, hour, minute, second).
fn local_parts(ts: TimestampMs, utc_offset_minutes: i32) -> (i64, i64, i64, i64, i64, i64) {
    let secs = ts
        .div_euclid(1000)
        .saturating_add(i64::from(utc_offset_minutes) * 60);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, sod / 3600, sod % 3600 / 60, sod % 60)
}

/// `dd/mm/aaaa hh:mm` in local time.
#[must_use]
pub fn format_datetime_pt(ts: TimestampMs, utc_offset_minutes: i32) -> String {
    let (y, mo, d, h, mi, _) = local_parts(ts, utc_offset_minutes);
    format!("{d:02}/{mo:02}/{y:04} {h:02}:{mi:02}")
}

/// `hh:mm:ss` in local time.
#[must_use]
pub fn format_time_pt(ts: TimestampMs, utc_offset_minutes: i32) -> String {
    let (_, _, _, h, mi, s) = local_parts(ts, utc_offset_minutes);
    format!("{h:02}:{mi:02}:{s:02}")
}

/// `UTC−03:00` style label of an offset.
#[must_use]
pub fn format_utc_offset(utc_offset_minutes: i32) -> String {
    let sign = if utc_offset_minutes < 0 {
        '\u{2212}'
    } else {
        '+'
    };
    let abs = utc_offset_minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
}

/// Integer with `.` thousands separators (`123.456`).
#[must_use]
pub fn format_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Decimal number with `,` as decimal separator and at most 2 decimals,
/// trailing zeros removed (`12,5`, `-3`, `0,25`).
#[must_use]
pub fn format_decimal_pt(value: f64) -> String {
    if !value.is_finite() {
        return "\u{2014}".to_owned();
    }
    let mut s = format!("{value:.2}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".to_owned();
    }
    s.replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        // 2026-12-13T17:05:09Z
        let ts = 1_797_181_509_000;
        assert_eq!(format_datetime_pt(ts, 0), "13/12/2026 17:05");
        assert_eq!(format_datetime_pt(ts, -180), "13/12/2026 14:05");
        assert_eq!(format_time_pt(ts, -180), "14:05:09");
        // Crossing midnight backwards.
        assert_eq!(
            format_datetime_pt(1_767_225_600_000, -180),
            "31/12/2025 21:00"
        );
        assert_eq!(format_datetime_pt(0, 0), "01/01/1970 00:00");
        assert_eq!(format_datetime_pt(951_782_400_000, 0), "29/02/2000 00:00");
    }

    #[test]
    fn iso8601() {
        assert_eq!(
            parse_iso8601("2026-12-13T17:05:09Z"),
            Some(1_797_181_509_000)
        );
        assert_eq!(
            parse_iso8601("2026-12-13T14:05:09-03:00"),
            Some(1_797_181_509_000)
        );
        assert_eq!(
            parse_iso8601("2026-12-13T17:05:09.25Z"),
            Some(1_797_181_509_250)
        );
        assert_eq!(parse_iso8601("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso8601("2000-02-29T00:00:00Z"), Some(951_782_400_000));
        for bad in [
            "",
            "2026-12-13",
            "2026-13-01T00:00:00Z",
            "2026-12-13T17:05:09",
            "x026-12-13T17:05:09Z",
            "2026-12-13T17:05:09+3",
        ] {
            assert_eq!(parse_iso8601(bad), None, "{bad}");
        }
    }

    #[test]
    fn offsets() {
        assert_eq!(format_utc_offset(-180), "UTC\u{2212}03:00");
        assert_eq!(format_utc_offset(330), "UTC+05:30");
    }

    #[test]
    fn numbers() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(123_456), "123.456");
        assert_eq!(format_thousands(1_234_567), "1.234.567");
        assert_eq!(format_decimal_pt(12.5), "12,5");
        assert_eq!(format_decimal_pt(800.0), "800");
        assert_eq!(format_decimal_pt(-0.001), "0");
        assert_eq!(format_decimal_pt(0.256), "0,26");
    }
}
