//! Appearance & layout: theme, accent, density, font size, motion; sidebar,
//! landing page, default views, saved list layout; week start, date and time
//! formats. Every change applies at once (optimistic) and syncs to other tabs.

use leptos::prelude::*;
use planio_core::models::{
    Accent, DateFormat, Density, FONT_SIZES, LandingPage, Preferences, PreferencesPatch,
    SidebarSection, TaskView, Theme, TimeFormat, WeekStart,
};

use super::{
    state::use_prefs,
    widgets::{Row, Section, Segmented, Select},
};
use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Icon, IconName, Palette, Switch,
    dates::{DatePrefs, date_prefs},
};

fn pref<T: Send + Sync + Clone + 'static>(f: fn(&Preferences) -> T) -> Signal<T> {
    let prefs = use_prefs();
    Signal::derive(move || prefs.prefs.with(f))
}

fn s(v: &str) -> String {
    v.to_owned()
}

const ACCENTS: &[(Accent, &str, &str)] = &[
    (Accent::Teal, "Teal", "var(--colors-teal-600)"),
    (Accent::Blue, "Blue", "var(--colors-blue-600)"),
    (Accent::Purple, "Purple", "var(--colors-purple-600)"),
    (Accent::Pink, "Pink", "var(--colors-pink-600)"),
    (Accent::Orange, "Orange", "var(--colors-orange-600)"),
    (Accent::Green, "Green", "var(--colors-green-600)"),
    (Accent::Red, "Red", "var(--colors-red-600)"),
];

const SECTIONS: &[(SidebarSection, &str)] = &[
    (SidebarSection::Favorites, "Favorites"),
    (SidebarSection::SavedSearches, "Saved searches"),
    (SidebarSection::Teammates, "Teammates"),
    (SidebarSection::Projects, "Projects"),
    (SidebarSection::Portfolios, "Portfolios & Goals"),
];

fn views(with_overview: bool) -> Vec<(TaskView, String)> {
    let mut v = vec![
        (TaskView::List, s("List")),
        (TaskView::Board, s("Board")),
        (TaskView::Calendar, s("Calendar")),
        (TaskView::Files, s("Files")),
    ];
    if with_overview {
        v.insert(0, (TaskView::Overview, s("Overview")));
    }
    v.retain(|(t, _)| crate::features::onboarding::shown_view(t.as_str()) == t.as_str());
    v
}

#[component]
pub fn AppearanceTab() -> impl IntoView {
    view! {
        <ThemeSection />
        <LayoutSection />
        <DatesSection />
    }
}

#[component]
fn ThemeSection() -> impl IntoView {
    let prefs = use_prefs();
    let theme = pref(|p| p.theme);
    let accent = pref(|p| p.accent);
    let font = pref(|p| p.font_size);
    let font_options: Vec<(i32, String)> = FONT_SIZES
        .iter()
        .map(|f| {
            (
                *f,
                if *f == 16 {
                    format!("{f}px (default)")
                } else {
                    format!("{f}px")
                },
            )
        })
        .collect();
    view! {
        <Section title="Appearance" description="How Planio looks on this account, on every device.">
            <div class="pl-theme-cards" role="radiogroup" aria-label="Theme">
                {[(Theme::Light, "Light", IconName::Sun), (Theme::Dark, "Dark", IconName::Moon), (Theme::System, "System", IconName::Mobile)]
                    .into_iter()
                    .map(|(t, label, icon)| {
                        view! {
                            <button
                                type="button"
                                role="radio"
                                class="pl-theme-card"
                                data-preview=t.as_str()
                                aria-checked=move || (theme.get() == t).to_string()
                                data-selected=move || (theme.get() == t).then_some("")
                                on:click=move |_| prefs.update(PreferencesPatch { theme: Some(t), ..Default::default() })
                            >
                                <span class="pl-theme-card__preview" aria-hidden="true">
                                    <span class="pl-theme-card__side"></span>
                                    <span class="pl-theme-card__main">
                                        <span class="pl-theme-card__line"></span>
                                        <span class="pl-theme-card__line pl-theme-card__line--short"></span>
                                    </span>
                                </span>
                                <span class="pl-theme-card__label">
                                    <Icon icon=icon />
                                    {label}
                                </span>
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <Row label="Accent color" hint="Buttons, links, selection and focus.">
                <div class="pl-accent-swatches" role="radiogroup" aria-label="Accent color">
                    {ACCENTS
                        .iter()
                        .map(|(a, label, color)| {
                            let a = *a;
                            view! {
                                <button
                                    type="button"
                                    role="radio"
                                    class="pl-accent-swatch"
                                    title=*label
                                    aria-label=*label
                                    style=format!("background:{color}")
                                    aria-checked=move || (accent.get() == a).to_string()
                                    data-selected=move || (accent.get() == a).then_some("")
                                    on:click=move |_| prefs.update(PreferencesPatch { accent: Some(a), ..Default::default() })
                                ></button>
                            }
                        })
                        .collect_view()}
                </div>
            </Row>
            <Row label="Density" hint="Compact fits more rows on screen.">
                <Segmented
                    label="Density"
                    options=vec![(Density::Comfortable, s("Comfortable")), (Density::Compact, s("Compact"))]
                    value=pref(|p| p.density)
                    on_change=Callback::new(move |d| prefs.update(PreferencesPatch { density: Some(d), ..Default::default() }))
                />
            </Row>
            <Row label="Font size" hint="Scales text and spacing.">
                <Select
                    label="Font size"
                    options=font_options
                    value=font
                    on_change=Callback::new(move |f| prefs.update(PreferencesPatch { font_size: Some(f), ..Default::default() }))
                />
            </Row>
            <Row label="Reduce motion" hint="Turn off animations and transitions.">
                <Switch
                    palette=Palette::Teal
                    label="Reduce motion"
                    checked=pref(|p| p.reduce_motion)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { reduce_motion: Some(v), ..Default::default() }))
                />
            </Row>
        </Section>
    }
}

#[component]
fn LayoutSection() -> impl IntoView {
    let prefs = use_prefs();
    let layout = pref(|p| p.default_layout.clone());
    view! {
        <Section title="Layout" description="The sidebar, where you land, and how task lists open.">
            <Row label="Collapse the sidebar by default">
                <Switch
                    palette=Palette::Teal
                    label="Collapse the sidebar by default"
                    checked=pref(|p| p.sidebar_collapsed)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { sidebar_collapsed: Some(v), ..Default::default() }))
                />
            </Row>
            <Row label="Sidebar sections" hint="Choose what the sidebar lists.">
                <div class="pl-settings__checks">
                    {SECTIONS
                        .iter()
                        .map(|(sec, label)| {
                            let sec = *sec;
                            let shown = Signal::derive(move || prefs.prefs.with(|p| !p.is_section_hidden(sec)));
                            view! {
                                <label class="pl-settings__check">
                                    <Switch
                                        palette=Palette::Teal
                                        label=format!("Show {label}")
                                        checked=shown
                                        on_change=Callback::new(move |show: bool| {
                                            let mut hidden = prefs.prefs.with_untracked(|p| p.hidden_sidebar_sections.clone());
                                            hidden.retain(|h| *h != sec);
                                            if !show {
                                                hidden.push(sec);
                                            }
                                            prefs.update(PreferencesPatch { hidden_sidebar_sections: Some(hidden), ..Default::default() });
                                        })
                                    />
                                    <span>{*label}</span>
                                </label>
                            }
                        })
                        .collect_view()}
                </div>
            </Row>
            <Row label="Landing page" hint="Where Planio opens when you visit it.">
                <Select
                    label="Landing page"
                    options=vec![(LandingPage::Home, s("Home")), (LandingPage::MyTasks, s("My Tasks")), (LandingPage::Inbox, s("Inbox"))]
                    value=pref(|p| p.landing_page)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { landing_page: Some(v), ..Default::default() }))
                />
            </Row>
            <Row label="My Tasks opens in">
                <Select
                    label="My Tasks opens in"
                    options=views(false)
                    value=pref(|p| p.default_my_tasks_view)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { default_my_tasks_view: Some(v), ..Default::default() }))
                />
            </Row>
            <Row label="Projects open in">
                <Select
                    label="Projects open in"
                    options=views(true)
                    value=pref(|p| p.default_project_view)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { default_project_view: Some(v), ..Default::default() }))
                />
            </Row>
            <Row
                label="Default list layout"
                hint="Use \"Save layout as default\" in a list's … menu. New projects start with it."
            >
                {move || match layout.get() {
                    Some(l) => {
                        let shown = l.columns.iter().filter(|c| !c.disabled).count();
                        let when = crate::components::ui::dates::format_created_at(
                            &l.saved_at,
                            crate::components::ui::dates::tz_offset(),
                        );
                        view! {
                            <div class="pl-settings__inline">
                                <span class="pl-settings__hint">
                                    {format!("{shown} columns, sorted by {}, saved {when}", sort_label(&l.sort_code))}
                                </span>
                                <Button
                                    variant=ButtonVariant::Outline
                                    size=ButtonSize::Xs
                                    on:click=move |_| prefs.update(PreferencesPatch { default_layout: Some(None), ..Default::default() })
                                >
                                    "Forget"
                                </Button>
                            </div>
                        }
                            .into_any()
                    }
                    None => view! { <span class="pl-settings__hint">"None saved"</span> }.into_any(),
                }}
            </Row>
        </Section>
    }
}

fn sort_label(code: &str) -> String {
    match code {
        "" | "NONE" => "manual order".into(),
        other => other.replace('_', " ").to_lowercase(),
    }
}

#[component]
fn DatesSection() -> impl IntoView {
    let prefs = use_prefs();
    let example = move || {
        let p: DatePrefs = date_prefs();
        let d = chrono::NaiveDate::from_ymd_opt(2026, 3, 5).unwrap_or_default();
        let t = chrono::NaiveTime::from_hms_opt(17, 30, 0).unwrap_or_default();
        format!("{} · {} · {}", p.short_date(d), p.full_date(d), p.time(t))
    };
    view! {
        <Section title="Date & time" description="Used by every date label, calendar and date picker.">
            <Row label="Week starts on">
                <Segmented
                    label="Week starts on"
                    options=vec![(WeekStart::Sunday, s("Sunday")), (WeekStart::Monday, s("Monday"))]
                    value=pref(|p| p.week_start)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { week_start: Some(v), ..Default::default() }))
                />
            </Row>
            <Row label="Date format">
                <Select
                    label="Date format"
                    options=vec![
                        (DateFormat::MonthDay, s("Mar 5")),
                        (DateFormat::DayMonth, s("5 Mar")),
                        (DateFormat::Iso, s("2026-03-05")),
                    ]
                    value=pref(|p| p.date_format)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { date_format: Some(v), ..Default::default() }))
                />
            </Row>
            <Row label="Time format">
                <Segmented
                    label="Time format"
                    options=vec![(TimeFormat::TwelveHour, s("5:30 pm")), (TimeFormat::TwentyFourHour, s("17:30"))]
                    value=pref(|p| p.time_format)
                    on_change=Callback::new(move |v| prefs.update(PreferencesPatch { time_format: Some(v), ..Default::default() }))
                />
            </Row>
            <p class="pl-settings__hint" data-testid="DateExample">"Preview: " {example}</p>
        </Section>
    }
}
