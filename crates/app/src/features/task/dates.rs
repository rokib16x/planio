//! Date formatting helpers for the task views.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc, Weekday};

use crate::{
    components::ui::dates::{date_prefs, relative_day},
    state::entities::parse_time,
};

/// Today's local date.
pub fn today() -> NaiveDate {
    crate::components::ui::date_picker::today()
}

/// An API timestamp as a local calendar date.
pub fn local_date(s: &str) -> Option<NaiveDate> {
    parse_time(s).map(|t| t.with_timezone(&Local).date_naive())
}

/// `formatDueDate`: "Yesterday", short date (past), "Today", "Tomorrow",
/// weekday name (this week, per the week-start preference), else short date.
/// Tracked (date preferences).
pub fn format_due_date_on(d: NaiveDate, today: NaiveDate) -> String {
    relative_day(d, today, &date_prefs())
}

pub fn format_due_date(s: &str) -> String {
    local_date(s)
        .map(|d| format_due_date_on(d, today()))
        .unwrap_or_default()
}

/// `isBeforeDay(dueDate, now)`.
pub fn is_overdue(s: &str) -> bool {
    local_date(s).is_some_and(|d| d < today())
}

/// `formatDueTimeToServerTimezone`: end of the local day (ms dropped) as UTC RFC 3339.
pub fn due_date_to_server(d: NaiveDate) -> String {
    let end = d.and_hms_opt(23, 59, 59).unwrap_or_default();
    match Local.from_local_datetime(&end).single() {
        Some(t) => t
            .with_timezone(&Utc)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        None => DateTime::<Utc>::from_naive_utc_and_offset(end, Utc).to_rfc3339(),
    }
}

/// Whole days since a timestamp.
pub fn days_since(s: &str) -> Option<i64> {
    parse_time(s).map(|t| (Utc::now() - t).num_days())
}

pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// The first day of `d`'s week (week-start preference). Tracked.
pub fn week_start(d: NaiveDate) -> NaiveDate {
    date_prefs().week_start_of(d)
}

pub fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let m0 = d.year() * 12 + d.month0() as i32 + n;
    NaiveDate::from_ymd_opt(m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
}

pub fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

pub fn is_last_day_of_month(d: NaiveDate) -> bool {
    (d + Duration::days(1)).month() != d.month()
}

pub fn is_weekend(d: NaiveDate) -> bool {
    matches!(d.weekday(), Weekday::Sat | Weekday::Sun)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_date_labels() {
        // 2026-11-21 is a Saturday.
        let today = NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(); // Wednesday
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        assert_eq!(format_due_date_on(d(11, 17), today), "Yesterday");
        assert_eq!(format_due_date_on(d(11, 2), today), "Nov 2");
        assert_eq!(format_due_date_on(d(11, 18), today), "Today");
        assert_eq!(format_due_date_on(d(11, 19), today), "Tomorrow");
        assert_eq!(format_due_date_on(d(11, 21), today), "Saturday");
        assert_eq!(format_due_date_on(d(11, 22), today), "Nov 22");
    }
}
