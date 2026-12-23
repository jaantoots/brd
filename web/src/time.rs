//! Times as the API gives them (RFC 3339, UTC) and as the list shows them.

const DAY: f64 = 86_400_000.0;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970-01-01.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + i64::from(m <= 2),
        m,
        doy - (153 * mp + 2) / 5 + 1,
    )
}

/// Milliseconds since the epoch, from `2026-12-18T21:27:30.000Z` or a bare date.
pub fn parse(s: &str) -> Option<f64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let day = days(n(0, 4)?, n(5, 7)?, n(8, 10)?) as f64 * DAY;
    if s.len() < 19 {
        return Some(day);
    }
    let secs = n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    Some(day + secs as f64 * 1000.0)
}

/// `5h`: how long ago, in one unit.
pub fn ago(now: f64, then: &str) -> String {
    let Some(t) = parse(then) else {
        return String::new();
    };
    let m = ((now - t) / 60_000.0).max(0.0) as i64;
    match m {
        0 => "now".into(),
        1..60 => format!("{m}m"),
        60..1440 => format!("{}h", m / 60),
        _ => format!("{}d", m / 1440),
    }
}

/// `18 Dec 21:27`, in UTC as Sentry and the logs say it.
pub fn stamp(ms: f64) -> String {
    let (_, m, d) = civil((ms / DAY).floor() as i64);
    let mins = (ms.rem_euclid(DAY) / 60_000.0) as i64;
    format!(
        "{d} {} {:02}:{:02}",
        MONTHS[m as usize - 1],
        mins / 60,
        mins % 60
    )
}

pub fn stamp_of(s: &str) -> String {
    parse(s).map_or_else(|| s.to_string(), stamp)
}

fn date(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A date as typed: `2026-12-28`, `12-28`, `+3`, `+3d`, `tomorrow`, `mon`. Always today or later.
pub fn until(now: f64, typed: &str) -> Option<String> {
    let today = (now / DAY).floor() as i64;
    let t = typed.trim().to_lowercase();
    let day = if let Some(n) = t.strip_prefix('+') {
        today + n.trim_end_matches('d').parse::<i64>().ok()?
    } else if t == "today" {
        today
    } else if t == "tomorrow" {
        today + 1
    } else if let Some(i) = (t.len() >= 3).then(|| {
        ["thu", "fri", "sat", "sun", "mon", "tue", "wed"]
            .iter()
            .position(|d| t.starts_with(d))
    })? {
        // The epoch was a Thursday.
        let ahead = (i as i64 - today).rem_euclid(7);
        today + if ahead == 0 { 7 } else { ahead }
    } else {
        let parts: Vec<i64> = t
            .split('-')
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        let (y, m, d) = match parts[..] {
            [y, m, d] => (y, m, d),
            [m, d] => {
                let y = civil(today).0;
                (if days(y, m, d) < today { y + 1 } else { y }, m, d)
            }
            _ => return None,
        };
        let day = days(y, m, d);
        // Refuse 02-31 rather than hold until 3 March.
        (civil(day) == (y, m, d)).then_some(day)?
    };
    (day >= today && day < today + 3660).then(|| date(day))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-12-23T02:00:00.000Z"; // a Wednesday

    #[test]
    fn round_trips() {
        let t = parse("2026-12-18T21:27:30.000Z").unwrap();
        assert_eq!(t, 1_797_629_250_000.0);
        assert_eq!(stamp(t), "18 Dec 21:27");
        assert_eq!(date((t / DAY) as i64), "2026-12-18");
        assert_eq!(parse("soon"), None);
    }

    #[test]
    fn ages() {
        let now = parse(NOW).unwrap();
        for (t, want) in [
            ("2026-12-23T02:00:30Z", "now"),
            ("2026-12-23T01:31:00Z", "29m"),
            ("2026-12-22T21:00:00Z", "5h"),
            ("2026-12-01T21:00:00Z", "21d"),
        ] {
            assert_eq!(ago(now, t), want);
        }
    }

    #[test]
    fn dates_as_typed() {
        let now = parse(NOW).unwrap();
        for (typed, want) in [
            ("+3", Some("2026-12-26")),
            ("+3d", Some("2026-12-26")),
            ("tomorrow", Some("2026-12-24")),
            ("mon", Some("2026-12-28")),
            ("wednesday", Some("2026-12-30")),
            ("01-05", Some("2027-01-05")),
            ("2026-12-28", Some("2026-12-28")),
            ("2026-12-01", None),
            ("02-31", None),
            ("x", None),
            ("", None),
        ] {
            assert_eq!(until(now, typed).as_deref(), want, "{typed}");
        }
    }
}
