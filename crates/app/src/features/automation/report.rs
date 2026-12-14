//! The project time report: tracked hours by person and week, with a CSV
//! export of the entries ("Customize → Time report").

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate};
use leptos::{prelude::*, task::spawn_local};
use planio_core::models::automation::format_duration;
use serde::Deserialize;
use serde_json::json;

use super::{
    fetch, graphql as q,
    icons::{Glyph, Glyph as GlyphIcon},
};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogHeader,
        dates::date_prefs, use_toasts,
    },
    features::task_detail::time as dtime,
    state::global::GlobalState,
};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ReportRow {
    teammate_id: String,
    teammate_name: String,
    week_start: String,
    seconds: i64,
    entries: i64,
}

fn day(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[component]
pub fn TimeReportDialog(project_id: Signal<String>, open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let today = dtime::today();
    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let from = RwSignal::new(day(monday - Duration::days(21)));
    let to = RwSignal::new(day(monday + Duration::days(6)));
    let rows = RwSignal::new(Vec::<ReportRow>::new());
    let loading = RwSignal::new(false);

    Effect::new(move |_| {
        if !open.get() {
            return;
        }
        let (p, f, t) = (project_id.get(), from.get(), to.get());
        loading.set(true);
        spawn_local(async move {
            match fetch::<Vec<ReportRow>>(
                q::TIME_REPORT,
                "projectTimeReport",
                json!({ "p": p, "from": f, "to": t }),
            )
            .await
            {
                Ok(r) => {
                    rows.try_set(r);
                }
                Err(e) => {
                    use_toasts().error("Couldn't load the time report", e);
                }
            }
            loading.try_set(false);
        });
    });

    let export = move || {
        let (p, f, t) = (
            project_id.get_untracked(),
            from.get_untracked(),
            to.get_untracked(),
        );
        let name = g
            .projects
            .get(&p)
            .map(|x| x.name)
            .unwrap_or_else(|| "project".into());
        spawn_local(async move {
            match fetch::<String>(
                q::TIME_REPORT_CSV,
                "projectTimeReportCsv",
                json!({ "p": p, "from": f, "to": t }),
            )
            .await
            {
                Ok(csv) => crate::features::planning::api::download(
                    &format!("{name} time {f} to {t}.csv"),
                    "text/csv",
                    &csv,
                ),
                Err(e) => {
                    use_toasts().error("Couldn't export the time report", e);
                }
            }
        });
    };

    let weeks = Memo::new(move |_| {
        rows.with(|r| {
            r.iter()
                .map(|x| x.week_start.clone())
                .collect::<BTreeSet<_>>()
        })
        .into_iter()
        .collect::<Vec<_>>()
    });
    let people = Memo::new(move |_| {
        let mut v: Vec<(String, String)> = rows.with(|r| {
            r.iter()
                .map(|x| (x.teammate_id.clone(), x.teammate_name.clone()))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        });
        v.sort_by_key(|a| a.1.to_lowercase());
        v
    });
    let cell = move |person: &str, week: &str| {
        rows.with(|r| {
            r.iter()
                .filter(|x| x.teammate_id == person && x.week_start == week)
                .map(|x| x.seconds)
                .sum::<i64>()
        })
    };

    view! {
        <Dialog open=open size="lg">
            <DialogHeader>
                <span class="pl-auto-dialog-title"><GlyphIcon glyph=Glyph::Clock size=16 />"Time report"</span>
                <DialogCloseButton />
            </DialogHeader>
            <DialogBody>
                <div class="pl-auto-report" data-testid="TimeReport">
                    <div class="pl-auto-report__bar">
                        <label class="pl-auto-repeat__line">"From"
                            <input class="pl-auto-input" type="date" prop:value=move || from.get() on:change=move |ev| from.set(event_target_value(&ev)) />
                        </label>
                        <label class="pl-auto-repeat__line">"To"
                            <input class="pl-auto-input" type="date" prop:value=move || to.get() on:change=move |ev| to.set(event_target_value(&ev)) />
                        </label>
                        <span class="pl-flex-1"></span>
                        <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| export()>"Export CSV"</Button>
                    </div>
                    <Show
                        when=move || !rows.with(Vec::is_empty)
                        fallback=move || view! {
                            <p class="pl-auto-hint">{move || if loading.get() { "Loading…" } else { "No time tracked on this project in this range." }}</p>
                        }
                    >
                        <div class="pl-auto-table-wrap">
                            <table class="pl-auto-table">
                                <thead>
                                    <tr>
                                        <th>"Person"</th>
                                        {move || weeks.get().into_iter().map(|w| {
                                            let label = NaiveDate::parse_from_str(&w, "%Y-%m-%d").map(|d| format!("Week of {}", date_prefs().short_date(d))).unwrap_or(w);
                                            view! { <th>{label}</th> }
                                        }).collect_view()}
                                        <th>"Total"</th>
                                    </tr>
                                </thead>
                                <tbody>
                                    {move || people.get().into_iter().map(|(id, name)| {
                                        let total: i64 = weeks.get().iter().map(|w| cell(&id, w)).sum();
                                        view! {
                                            <tr>
                                                <td>{name}</td>
                                                {weeks.get().into_iter().map(|w| {
                                                    let s = cell(&id, &w);
                                                    view! { <td>{if s > 0 { format_duration(s) } else { "—".into() }}</td> }
                                                }).collect_view()}
                                                <td class="pl-auto-table__total">{format_duration(total)}</td>
                                            </tr>
                                        }
                                    }).collect_view()}
                                </tbody>
                                <tfoot>
                                    <tr>
                                        <td>"Total"</td>
                                        {move || weeks.get().into_iter().map(|w| {
                                            let s: i64 = rows.with(|r| r.iter().filter(|x| x.week_start == w).map(|x| x.seconds).sum());
                                            view! { <td>{format_duration(s)}</td> }
                                        }).collect_view()}
                                        <td class="pl-auto-table__total">{move || format_duration(rows.with(|r| r.iter().map(|x| x.seconds).sum()))}</td>
                                    </tr>
                                </tfoot>
                            </table>
                        </div>
                    </Show>
                </div>
            </DialogBody>
        </Dialog>
    }
}
