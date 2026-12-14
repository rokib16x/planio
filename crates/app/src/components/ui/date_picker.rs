//! `components/ui/date_picker`: inline single-date calendar (Chakra DatePicker,
//! day view, teal palette, en-US week starting Sunday) and a popover variant.

use chrono::{Datelike, Duration, NaiveDate};
use leptos::prelude::*;

use super::{
    Icon, IconName,
    dates::{DatePrefs, date_prefs},
    overlay::Placement,
    popover::{Popover, PopoverTrigger, use_popover},
};

/// Today's local date (browser clock when hydrated).
pub fn today() -> NaiveDate {
    #[cfg(all(feature = "hydrate", target_arch = "wasm32"))]
    {
        let d = js_sys::Date::new_0();
        NaiveDate::from_ymd_opt(d.get_full_year() as i32, d.get_month() + 1, d.get_date())
            .unwrap_or_default()
    }
    #[cfg(not(all(feature = "hydrate", target_arch = "wasm32")))]
    {
        chrono::Local::now().date_naive()
    }
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

fn add_months(d: NaiveDate, n: i32) -> NaiveDate {
    let m0 = d.year() * 12 + d.month0() as i32 + n;
    NaiveDate::from_ymd_opt(m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
}

/// The 6x7 grid of dates shown for the month containing `month` (weeks start on
/// Sunday).
pub fn month_grid(month: NaiveDate) -> Vec<NaiveDate> {
    month_grid_with(month, &DatePrefs::default())
}

/// [`month_grid`] with the week-start preference.
pub fn month_grid_with(month: NaiveDate, prefs: &DatePrefs) -> Vec<NaiveDate> {
    let start = prefs.week_start_of(first_of_month(month));
    (0..42).map(|i| start + Duration::days(i)).collect()
}

/// Inline calendar. `on_change` fires with the clicked date.
#[component]
pub fn DatePicker(
    #[prop(into)] value: Signal<Option<NaiveDate>>,
    #[prop(into)] on_change: Callback<Option<NaiveDate>>,
    #[prop(optional)] min: Option<NaiveDate>,
    #[prop(optional)] max: Option<NaiveDate>,
) -> impl IntoView {
    let visible = RwSignal::new(first_of_month(value.get_untracked().unwrap_or_else(today)));
    let today = today();
    view! {
        <div class="pl-datepicker pl-palette-teal" data-view="day">
            <div class="pl-datepicker__control">
                <button
                    type="button"
                    class="pl-datepicker__nav"
                    aria-label="Previous month"
                    on:click=move |_| visible.update(|m| *m = add_months(*m, -1))
                >
                    <Icon icon=IconName::ChevronLeft inherit=true />
                </button>
                <span class="pl-datepicker__title">{move || visible.get().format("%B %Y").to_string()}</span>
                <button
                    type="button"
                    class="pl-datepicker__nav"
                    aria-label="Next month"
                    on:click=move |_| visible.update(|m| *m = add_months(*m, 1))
                >
                    <Icon icon=IconName::ChevronRight inherit=true />
                </button>
            </div>
            <table class="pl-datepicker__table" role="grid">
                <thead>
                    <tr>
                        {move || {
                            date_prefs()
                                .weekday_names()
                                .into_iter()
                                .map(|d| view! { <th class="pl-datepicker__th" scope="col">{&d[..2]}</th> })
                                .collect_view()
                        }}
                    </tr>
                </thead>
                <tbody>
                    {move || {
                        let month = visible.get();
                        let prefs = date_prefs();
                        month_grid_with(month, &prefs)
                            .chunks(7)
                            .map(|week| {
                                let week = week.to_vec();
                                view! {
                                    <tr>
                                        {week
                                            .into_iter()
                                            .map(|day| {
                                                let outside = day.month() != month.month();
                                                let disabled = min.is_some_and(|m| day < m)
                                                    || max.is_some_and(|m| day > m);
                                                view! {
                                                    <td class="pl-datepicker__td">
                                                        <button
                                                            type="button"
                                                            class="pl-datepicker__day"
                                                            disabled=disabled
                                                            aria-label=prefs.full_date(day)
                                                            data-outside=outside.then_some("")
                                                            data-today=(day == today).then_some("")
                                                            data-selected=move || (value.get() == Some(day)).then_some("")
                                                            on:click=move |_| on_change.run(Some(day))
                                                        >
                                                            {day.day()}
                                                        </button>
                                                    </td>
                                                }
                                            })
                                            .collect_view()}
                                    </tr>
                                }
                            })
                            .collect_view()
                    }}
                </tbody>
            </table>
        </div>
    }
}

/// A date picker in a popover; closes after a date is picked.
#[component]
pub fn DatePickerPopover(
    #[prop(into)] value: Signal<Option<NaiveDate>>,
    #[prop(into)] on_change: Callback<Option<NaiveDate>>,
    #[prop(optional)] placement: Placement,
    /// The trigger (e.g. a due-date button).
    children: Children,
) -> impl IntoView {
    view! {
        <Popover placement=placement auto_width=true>
            <PopoverTrigger slot>{children()}</PopoverTrigger>
            {move || {
                let pop = use_popover();
                view! {
                    <DatePicker
                        value=value
                        on_change=Callback::new(move |d| {
                            on_change.run(d);
                            if let Some(p) = pop {
                                p.open.set(false);
                            }
                        })
                    />
                }
            }}
        </Popover>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_starts_on_sunday() {
        let g = month_grid(NaiveDate::from_ymd_opt(2026, 11, 21).unwrap());
        assert_eq!(g.len(), 42);
        assert_eq!(g[0], NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()); // Nov 1 2026 is a Sunday
        let monday = DatePrefs {
            week_start: super::super::dates::WeekStart::Monday,
            ..Default::default()
        };
        let g = month_grid_with(NaiveDate::from_ymd_opt(2026, 11, 21).unwrap(), &monday);
        assert_eq!(g[0], NaiveDate::from_ymd_opt(2026, 10, 26).unwrap());
        assert_eq!(
            add_months(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 1).month(),
            1
        );
    }
}
