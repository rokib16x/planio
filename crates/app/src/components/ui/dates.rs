//! Date labels ("Today", "Tomorrow", weekday, date), in the viewer's timezone.
//!
//! The server renders with UTC; the browser switches to its local offset right
//! after hydration (see [`provide_timezone`]), so labels never mismatch while
//! hydrating and end up local.

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveTime, Timelike, Utc};
use leptos::prelude::*;
pub use planio_core::models::{DateFormat, TimeFormat, WeekStart};

/// The viewer's date preferences (week start, date format, clock). Every date
/// label and picker in the app formats through these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatePrefs {
    pub week_start: WeekStart,
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
}

/// Context provided by the settings feature (`features::settings`).
#[derive(Clone, Copy)]
pub struct DatePrefsCtx(pub Signal<DatePrefs>);

/// The current date preferences (defaults outside the app). Tracked.
pub fn date_prefs() -> DatePrefs {
    use_context::<DatePrefsCtx>()
        .map(|c| c.0.get())
        .unwrap_or_default()
}

const WEEKDAYS_SUN: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

impl DatePrefs {
    /// Days since the start of `d`'s week.
    pub fn weekday_index(&self, d: NaiveDate) -> i64 {
        match self.week_start {
            WeekStart::Sunday => d.weekday().num_days_from_sunday() as i64,
            WeekStart::Monday => d.weekday().num_days_from_monday() as i64,
        }
    }

    /// The first day of `d`'s week.
    pub fn week_start_of(&self, d: NaiveDate) -> NaiveDate {
        d - Duration::days(self.weekday_index(d))
    }

    /// Whether `d` is in the same week as `today`.
    pub fn same_week(&self, d: NaiveDate, today: NaiveDate) -> bool {
        let start = self.week_start_of(today);
        d >= start && d < start + Duration::days(7)
    }

    /// Weekday names (`Sun`…) in display order.
    pub fn weekday_names(&self) -> [&'static str; 7] {
        let mut out = WEEKDAYS_SUN;
        if self.week_start == WeekStart::Monday {
            out.rotate_left(1);
        }
        out
    }

    /// Short date: `Mar 5`, `5 Mar` or `2026-03-05`.
    pub fn short_date(&self, d: NaiveDate) -> String {
        match self.date_format {
            DateFormat::MonthDay => d.format("%b %-d").to_string(),
            DateFormat::DayMonth => d.format("%-d %b").to_string(),
            DateFormat::Iso => d.format("%Y-%m-%d").to_string(),
        }
    }

    /// Long date without year: `March 5`, `5 March` or `03-05`.
    pub fn long_date(&self, d: NaiveDate) -> String {
        match self.date_format {
            DateFormat::MonthDay => d.format("%B %-d").to_string(),
            DateFormat::DayMonth => d.format("%-d %B").to_string(),
            DateFormat::Iso => d.format("%m-%d").to_string(),
        }
    }

    /// Full date for labels: `Saturday, November 21, 2026`, `Saturday, 21 November
    /// 2026` or `2026-11-21`.
    pub fn full_date(&self, d: NaiveDate) -> String {
        match self.date_format {
            DateFormat::MonthDay => d.format("%A, %B %-d, %Y").to_string(),
            DateFormat::DayMonth => d.format("%A, %-d %B %Y").to_string(),
            DateFormat::Iso => d.format("%Y-%m-%d").to_string(),
        }
    }

    /// Time of day: `5:30 pm` or `17:30`.
    pub fn time(&self, t: NaiveTime) -> String {
        match self.time_format {
            TimeFormat::TwelveHour => {
                let h = t.hour() % 12;
                let h = if h == 0 { 12 } else { h };
                format!(
                    "{h}:{:02} {}",
                    t.minute(),
                    if t.hour() < 12 { "am" } else { "pm" }
                )
            }
            TimeFormat::TwentyFourHour => format!("{:02}:{:02}", t.hour(), t.minute()),
        }
    }
}

/// The viewer's UTC offset in minutes (0 during SSR and until mounted).
#[derive(Clone, Copy)]
pub struct Timezone(pub RwSignal<i32>);

/// Provide the timezone signal (once, in the app shell).
pub fn provide_timezone() {
    let tz = RwSignal::new(0);
    provide_context(Timezone(tz));
    Effect::new(move |_| {
        #[cfg(feature = "hydrate")]
        tz.set(-(js_sys::Date::new_0().get_timezone_offset() as i32));
    });
}

/// The viewer's UTC offset in minutes. Tracked.
pub fn tz_offset() -> i32 {
    use_context::<Timezone>().map(|t| t.0.get()).unwrap_or(0)
}

fn offset(minutes: i32) -> FixedOffset {
    FixedOffset::east_opt(minutes * 60).unwrap_or_else(|| FixedOffset::east_opt(0).expect("utc"))
}

/// Parse an API timestamp into the viewer's timezone.
pub fn parse_local(s: &str, tz_minutes: i32) -> Option<DateTime<FixedOffset>> {
    if s.is_empty() {
        return None;
    }
    let t = DateTime::parse_from_rfc3339(s).ok()?.with_timezone(&Utc);
    Some(t.with_timezone(&offset(tz_minutes)))
}

/// Today in the viewer's timezone.
pub fn today_local(tz_minutes: i32) -> NaiveDate {
    Utc::now().with_timezone(&offset(tz_minutes)).date_naive()
}

/// Relative day label: Yesterday / Today / Tomorrow / weekday (this week) /
/// short date, for `d` seen on `today`.
pub fn relative_day(d: NaiveDate, today: NaiveDate, p: &DatePrefs) -> String {
    if d == today - Duration::days(1) {
        return "Yesterday".into();
    }
    if d < today {
        return p.short_date(d);
    }
    if d == today {
        return "Today".into();
    }
    if d == today + Duration::days(1) {
        return "Tomorrow".into();
    }
    if p.same_week(d, today) {
        return d.format("%A").to_string();
    }
    p.short_date(d)
}

/// `formatDueDate`: Yesterday / Today / Tomorrow / weekday (this week) / short date.
pub fn format_due_date(s: &str, tz_minutes: i32) -> String {
    format_due_date_with(s, tz_minutes, &date_prefs())
}

pub fn format_due_date_with(s: &str, tz_minutes: i32, p: &DatePrefs) -> String {
    let Some(t) = parse_local(s, tz_minutes) else {
        return String::new();
    };
    relative_day(t.date_naive(), today_local(tz_minutes), p)
}

/// `formatCreatedAt`: the short date.
pub fn format_created_at(s: &str, tz_minutes: i32) -> String {
    let p = date_prefs();
    parse_local(s, tz_minutes)
        .map(|t| p.short_date(t.date_naive()))
        .unwrap_or_default()
}

/// `formatDueTime`: `5:30 pm` or `17:30`.
pub fn format_due_time(s: &str, tz_minutes: i32) -> String {
    let p = date_prefs();
    parse_local(s, tz_minutes)
        .map(|t| p.time(t.time()))
        .unwrap_or_default()
}

/// Whether a due date is before today (shown in red).
pub fn is_overdue(s: &str, tz_minutes: i32) -> bool {
    parse_local(s, tz_minutes).is_some_and(|t| t.date_naive() < today_local(tz_minutes))
}

/// Whether a due date is today or tomorrow (shown in green).
pub fn is_due_soon(s: &str, tz_minutes: i32) -> bool {
    let today = today_local(tz_minutes);
    parse_local(s, tz_minutes).is_some_and(|t| {
        let d = t.date_naive();
        d == today || d == today + Duration::days(1)
    })
}

/// The Inbox day groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayBucket {
    Today,
    Yesterday,
    PastSevenDays,
    Earlier,
}

/// Group a timestamp like the Inbox (`activityIdsSortByUpdatedAtState`).
pub fn day_bucket(s: &str, tz_minutes: i32) -> DayBucket {
    let Some(t) = parse_local(s, tz_minutes) else {
        return DayBucket::Earlier;
    };
    let d = t.date_naive();
    let today = today_local(tz_minutes);
    if d >= today {
        DayBucket::Today
    } else if d == today - Duration::days(1) {
        DayBucket::Yesterday
    } else if (today - d).num_days() <= 7 {
        DayBucket::PastSevenDays
    } else {
        DayBucket::Earlier
    }
}

/// RFC 3339 (UTC) for a picked calendar day: the end of that day in the viewer's
/// timezone (`formatDueTimeToServerTimezone`).
pub fn end_of_day_utc(d: NaiveDate, tz_minutes: i32) -> String {
    let local = d.and_hms_opt(23, 59, 59).expect("valid time");
    let utc = local - Duration::minutes(tz_minutes as i64);
    DateTime::<Utc>::from_naive_utc_and_offset(utc, Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let now = Utc::now();
        let s = |d: Duration| (now + d).to_rfc3339();
        assert_eq!(format_due_date(&s(Duration::zero()), 0), "Today");
        assert_eq!(format_due_date(&s(Duration::days(1)), 0), "Tomorrow");
        assert_eq!(format_due_date(&s(Duration::days(-1)), 0), "Yesterday");
        assert_eq!(format_due_date("", 0), "");
        assert_eq!(format_created_at("2024-03-05T10:00:00Z", 0), "Mar 5");
        assert_eq!(day_bucket(&s(Duration::zero()), 0), DayBucket::Today);
        assert_eq!(
            day_bucket(&s(Duration::days(-3)), 0),
            DayBucket::PastSevenDays
        );
        assert_eq!(day_bucket(&s(Duration::days(-30)), 0), DayBucket::Earlier);
        assert!(is_overdue(&s(Duration::days(-2)), 0));
        let d = NaiveDate::from_ymd_opt(2024, 3, 5).unwrap();
        assert_eq!(end_of_day_utc(d, 360), "2024-03-05T17:59:59Z");
    }

    fn prefs(week_start: WeekStart, date_format: DateFormat, time_format: TimeFormat) -> DatePrefs {
        DatePrefs {
            week_start,
            date_format,
            time_format,
        }
    }

    #[test]
    fn preference_aware_formats() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 5).unwrap();
        let us = DatePrefs::default();
        let eu = prefs(
            WeekStart::Monday,
            DateFormat::DayMonth,
            TimeFormat::TwentyFourHour,
        );
        let iso = prefs(
            WeekStart::Monday,
            DateFormat::Iso,
            TimeFormat::TwentyFourHour,
        );
        assert_eq!(us.short_date(d), "Mar 5");
        assert_eq!(eu.short_date(d), "5 Mar");
        assert_eq!(iso.short_date(d), "2026-03-05");
        assert_eq!(us.long_date(d), "March 5");
        assert_eq!(eu.long_date(d), "5 March");
        assert_eq!(us.full_date(d), "Thursday, March 5, 2026");
        assert_eq!(eu.full_date(d), "Thursday, 5 March 2026");

        let t = NaiveTime::from_hms_opt(17, 5, 0).unwrap();
        assert_eq!(us.time(t), "5:05 pm");
        assert_eq!(eu.time(t), "17:05");
        assert_eq!(
            us.time(NaiveTime::from_hms_opt(0, 30, 0).unwrap()),
            "12:30 am"
        );
        assert_eq!(
            us.time(NaiveTime::from_hms_opt(12, 0, 0).unwrap()),
            "12:00 pm"
        );
        assert_eq!(eu.time(NaiveTime::from_hms_opt(9, 0, 0).unwrap()), "09:00");

        // 2026-11-22 is a Sunday.
        let sun = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        assert_eq!(us.week_start_of(sun), sun);
        assert_eq!(
            eu.week_start_of(sun),
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap()
        );
        assert_eq!(us.weekday_names()[0], "Sun");
        assert_eq!(
            eu.weekday_names(),
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        );

        // "This week" follows the week start: on Saturday the 21st, Sunday the
        // 22nd starts a new week with Sunday weeks but not with Monday weeks.
        let sat = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
        let mon = NaiveDate::from_ymd_opt(2026, 11, 23).unwrap();
        assert_eq!(relative_day(mon, sat, &us), "Nov 23");
        assert_eq!(relative_day(mon, sat, &eu), "23 Nov");
        let fri = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let thu = NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
        assert_eq!(relative_day(sun, fri, &eu), "Sunday");
        assert_eq!(relative_day(sun, fri, &us), "Nov 22");
        assert_eq!(relative_day(thu, fri, &iso), "Yesterday");
        assert_eq!(relative_day(sat, thu, &iso), "Saturday");
        assert_eq!(
            relative_day(NaiveDate::from_ymd_opt(2026, 11, 2).unwrap(), fri, &iso),
            "2026-11-02"
        );
    }
}
