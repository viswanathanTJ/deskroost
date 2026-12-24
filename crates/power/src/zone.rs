//! Clock time of the PC, with daylight saving.

use std::sync::Arc;

use deskroost_proto::Millis;
use time::{Date, Month, PrimitiveDateTime, Time, UtcDateTime};

const DAY: Millis = 86_400_000;

/// Seconds east of UTC at a moment.
#[derive(Clone)]
pub struct Zone(Arc<dyn Fn(Millis) -> i64 + Send + Sync>);

impl Zone {
    /// The zone set on this PC, also after it changes.
    pub fn system() -> Self {
        Self(Arc::new(system_offset))
    }

    #[cfg(test)]
    pub fn of(offset: impl Fn(Millis) -> i64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(offset))
    }

    pub fn local(&self, at: Millis) -> PrimitiveDateTime {
        plain((self.0)(at) * 1000 + at)
    }

    /// A time that happens twice means the first one. A time that is left out means the same span
    /// after the change, so 02:30 becomes 03:30.
    pub fn instant(&self, date: Date, time: Time) -> Millis {
        let wall = Millis::try_from(
            PrimitiveDateTime::new(date, time)
                .assume_utc()
                .unix_timestamp_nanos()
                / 1_000_000,
        )
        .unwrap_or(Millis::MAX / 2);
        let before = (self.0)(wall - DAY);
        let after = (self.0)(wall + DAY);
        let fits = |offset: i64| (self.0)(wall - offset * 1000) == offset;
        let offset = if !fits(before) && fits(after) {
            after
        } else {
            before
        };
        wall - offset * 1000
    }

    /// The first moment after `after` with this time, on one of `days` (0 is Monday).
    pub fn next(&self, after: Millis, time: Time, days: &[u8]) -> Option<Millis> {
        let mut date = self.local(after).date().previous_day()?;
        for _ in 0..10 {
            if days.contains(&date.weekday().number_days_from_monday()) {
                let at = self.instant(date, time);
                if at > after {
                    return Some(at);
                }
            }
            date = date.next_day()?;
        }
        None
    }
}

fn plain(millis: Millis) -> PrimitiveDateTime {
    let utc = UtcDateTime::from_unix_timestamp(millis.div_euclid(1000))
        .unwrap_or(UtcDateTime::UNIX_EPOCH);
    PrimitiveDateTime::new(utc.date(), utc.time())
}

fn system_offset(at: Millis) -> i64 {
    let seconds: libc::time_t = at.div_euclid(1000);
    // SAFETY: an all-zero `tm` is valid, and both pointers live through the call.
    unsafe {
        let mut out: libc::tm = std::mem::zeroed();
        // `localtime_r` alone keeps using the zone that was set when the program started.
        libc::tzset();
        if libc::localtime_r(&seconds, &mut out).is_null() {
            return 0;
        }
        out.tm_gmtoff
    }
}

/// `Europe/Berlin`, for the browser.
pub fn name() -> Option<String> {
    let name = match std::env::var("TZ") {
        Ok(tz) if !tz.is_empty() => tz.trim_start_matches(':').to_owned(),
        _ => {
            let link = std::fs::read_link("/etc/localtime").ok()?;
            link.to_str()?.split_once("zoneinfo/")?.1.to_owned()
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || "/_+-".contains(c);
    (!name.is_empty() && name.len() < 64 && name.chars().all(plain)).then_some(name)
}

pub fn parse_time(text: &str) -> Option<Time> {
    let (h, m) = text.split_once(':')?;
    let two = |s: &str| (s.len() == 2).then(|| s.parse::<u8>().ok()).flatten();
    Time::from_hms(two(h)?, two(m)?, 0).ok()
}

pub fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let year = parts.next().filter(|y| y.len() == 4)?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Date::from_calendar_date(year, Month::try_from(month).ok()?, day).ok()
}

#[cfg(test)]
pub mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    pub const HOUR: Millis = 3_600_000;
    pub const DAILY: [u8; 7] = [0, 1, 2, 3, 4, 5, 6];

    pub fn utc(text: &str) -> Millis {
        let (date, time) = text.split_once(' ').unwrap();
        let at = PrimitiveDateTime::new(parse_date(date).unwrap(), parse_time(time).unwrap());
        at.assume_utc().unix_timestamp() * 1000
    }

    /// Central Europe in 2026: summer time from 29 March to 25 October, both at 01:00 UTC.
    pub fn berlin() -> Zone {
        let (from, to) = (utc("2026-03-29 01:00"), utc("2026-10-25 01:00"));
        Zone::of(move |at| if at >= from && at < to { 7200 } else { 3600 })
    }

    #[test]
    fn a_daily_time_keeps_its_clock_time_over_both_changes() {
        let z = berlin();
        let t = parse_time("23:30").unwrap();
        let mut at = utc("2026-03-27 12:00");
        let mut seen = Vec::new();
        for _ in 0..4 {
            at = z.next(at, t, &DAILY).unwrap();
            seen.push(at);
        }
        assert_eq!(
            seen,
            [
                "2026-03-27 22:30",
                "2026-03-28 22:30",
                "2026-03-29 21:30",
                "2026-03-30 21:30"
            ]
            .map(utc)
        );
        assert_eq!(
            z.next(utc("2026-10-24 22:00"), t, &DAILY),
            Some(utc("2026-10-25 22:30"))
        );
    }

    #[test]
    fn a_time_that_is_left_out_runs_after_the_change() {
        let t = parse_time("02:30").unwrap();
        let z = berlin();
        let at = z.next(utc("2026-03-28 12:00"), t, &DAILY).unwrap();
        assert_eq!(at, utc("2026-03-29 01:30"));
        assert_eq!(z.local(at).time(), parse_time("03:30").unwrap());
        assert_eq!(z.next(at, t, &DAILY), Some(utc("2026-03-30 00:30")));
    }

    #[test]
    fn a_time_that_happens_twice_runs_once() {
        let t = parse_time("02:30").unwrap();
        let z = berlin();
        let at = z.next(utc("2026-10-24 12:00"), t, &DAILY).unwrap();
        assert_eq!(at, utc("2026-10-25 00:30"));
        assert_eq!(z.next(at, t, &DAILY), Some(utc("2026-10-26 01:30")));
    }

    #[test]
    fn weekdays_are_those_of_the_pc() {
        // Sunday 23:30 in Kolkata is still Sunday 18:00 in UTC; Monday 00:15 is too.
        let z = Zone::of(|_| 19_800);
        let from = utc("2026-12-23 11:00");
        let next = |t: &str, d: &[u8]| z.next(from, parse_time(t).unwrap(), d);
        assert_eq!(next("23:30", &[6]), Some(utc("2026-12-27 18:00")));
        assert_eq!(next("00:15", &[0]), Some(utc("2026-12-27 18:45")));
        assert_eq!(next("00:15", &[]), None);
    }

    #[test]
    fn the_system_zone_knows_daylight_saving() {
        let me = std::env::current_exe().unwrap();
        let run = |tz: &str| {
            std::process::Command::new(&me)
                .args([
                    "--ignored",
                    "--exact",
                    "zone::tests::in_new_york",
                    "--nocapture",
                ])
                .env("TZ", tz)
                .output()
                .unwrap()
        };
        let out = run("America/New_York");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    #[test]
    #[ignore = "run by the_system_zone_knows_daylight_saving with TZ set"]
    fn in_new_york() {
        let z = Zone::system();
        let t = parse_time("02:30").unwrap();
        assert_eq!(name().as_deref(), Some("America/New_York"));
        assert_eq!(
            z.next(utc("2026-03-08 01:00"), t, &DAILY),
            Some(utc("2026-03-08 07:30"))
        );
        assert_eq!(
            z.next(
                utc("2026-11-01 01:00"),
                parse_time("01:30").unwrap(),
                &DAILY
            ),
            Some(utc("2026-11-01 05:30"))
        );
    }

    #[test]
    fn only_real_dates_and_times() {
        for bad in ["24:00", "7:30", "12:60", "", "12", "-1:00"] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
        for bad in ["2026-02-29", "26-01-01", "2026-13-01", "2026-1", ""] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
        assert!(parse_date("2028-02-29").is_some());
    }
}
