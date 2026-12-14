//! Date helpers in the viewer's local time zone (the browser's when
//! hydrated, the server's during SSR).

use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc};
#[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
use chrono::{Datelike, Duration};

use crate::{
    components::ui::dates::{DatePrefs, date_prefs, relative_day},
    state::entities::parse_time,
};

/// UTC → local wall-clock time.
pub fn to_local(t: DateTime<Utc>) -> NaiveDateTime {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(t.timestamp_millis() as f64));
        let offset_min = -(d.get_timezone_offset() as i64);
        t.naive_utc() + Duration::minutes(offset_min)
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    {
        t.with_timezone(&chrono::Local).naive_local()
    }
}

pub fn now() -> DateTime<Utc> {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        DateTime::from_timestamp_millis(js_sys::Date::now() as i64).unwrap_or_else(Utc::now)
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    {
        Utc::now()
    }
}

pub fn today() -> NaiveDate {
    to_local(now()).date()
}

/// Local date of an API timestamp.
pub fn local_date(s: &str) -> Option<NaiveDate> {
    parse_time(s).map(|t| to_local(t).date())
}

/// Local wall time → UTC ISO string (`toISOString()`, milliseconds zeroed).
pub fn local_to_iso(dt: NaiveDateTime) -> String {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        let d = js_sys::Date::new_with_year_month_day_hr_min_sec(
            dt.year() as u32,
            dt.month0() as i32,
            dt.day() as i32,
            dt.time().format("%H").to_string().parse().unwrap_or(0),
            dt.time().format("%M").to_string().parse().unwrap_or(0),
            dt.time().format("%S").to_string().parse().unwrap_or(0),
        );
        String::from(d.to_iso_string())
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    {
        use chrono::TimeZone;
        chrono::Local
            .from_local_datetime(&dt)
            .earliest()
            .map(|t| {
                t.with_timezone(&Utc)
                    .format("%Y-%m-%dT%H:%M:%S%.3fZ")
                    .to_string()
            })
            .unwrap_or_default()
    }
}

/// A due date as the end of the local day, in UTC ISO format.
pub fn due_date_iso(date: NaiveDate) -> String {
    local_to_iso(date.and_time(NaiveTime::from_hms_opt(23, 59, 59).unwrap_or_default()))
}

/// Whether the due date's day is before today.
pub fn is_before_today(s: &str) -> bool {
    local_date(s).is_some_and(|d| d < today())
}

/// Due date label: Yesterday / Today / Tomorrow / weekday (this week) / short
/// date, per the date preferences.
pub fn format_due_date(s: &str) -> String {
    let Some(d) = local_date(s) else {
        return String::new();
    };
    relative_day(d, today(), &date_prefs())
}

/// Due time label: "5:30 pm" or "17:30" (clock preference).
pub fn format_due_time(s: &str) -> String {
    let p = date_prefs();
    parse_time(s)
        .map(|t| p.time(to_local(t).time()))
        .unwrap_or_default()
}

/// The time-of-day choices of the due time select, every 30 minutes, labelled
/// with the clock preference (12:00 am … 11:30 pm, or 00:00 … 23:30).
pub fn time_choices() -> Vec<(String, NaiveTime)> {
    time_choices_with(&date_prefs())
}

pub fn time_choices_with(p: &DatePrefs) -> Vec<(String, NaiveTime)> {
    (0..48)
        .map(|i| {
            let t = NaiveTime::from_hms_opt(i / 2, (i % 2) * 30, 0).unwrap_or_default();
            (p.time(t), t)
        })
        .collect()
}

/// Days from today until the date of `s` (negative when past).
pub fn days_until(s: &str) -> i64 {
    local_date(s).map(|d| (d - today()).num_days()).unwrap_or(0)
}

/// Timestamp label of a feed entry.
pub fn format_feed_created_at(s: &str) -> String {
    let Some(t) = parse_time(s) else {
        return String::new();
    };
    let secs = (now() - t).num_seconds().max(0);
    let days = secs / 86_400;
    if days >= 1 {
        if days == 1 {
            return format!("Yesterday at {}", date_prefs().time(to_local(t).time()));
        }
        return format!("{days} days ago");
    }
    let hours = secs / 3600;
    if hours >= 1 {
        return format!("{hours} {} ago", if hours == 1 { "hour" } else { "hours" });
    }
    let minutes = secs / 60;
    if minutes >= 1 {
        return format!(
            "{minutes} {} ago",
            if minutes == 1 { "minute" } else { "minutes" }
        );
    }
    if secs > 30 {
        return format!("{secs} seconds ago");
    }
    "Just now".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices() {
        let c = time_choices();
        assert_eq!(c.len(), 48);
        assert_eq!(c[0].0, "12:00 am");
        assert_eq!(c[3].0, "1:30 am");
        assert_eq!(c[24].0, "12:00 pm");
        assert_eq!(c[47].0, "11:30 pm");
        let h24 = time_choices_with(&DatePrefs {
            time_format: crate::components::ui::dates::TimeFormat::TwentyFourHour,
            ..Default::default()
        });
        assert_eq!(h24[0].0, "00:00");
        assert_eq!(h24[27].0, "13:30");
    }

    #[test]
    fn feed_created_at() {
        let t = (now() - chrono::Duration::minutes(5)).to_rfc3339();
        assert_eq!(format_feed_created_at(&t), "5 minutes ago");
        assert_eq!(format_feed_created_at(&now().to_rfc3339()), "Just now");
    }
}
