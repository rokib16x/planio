//! The project Dashboard tab: counts and charts computed on the server
//! (`projectDashboard`), drawn as accessible inline SVG. Refreshes live on
//! `projectChanged`.

use leptos::{prelude::*, task::spawn_local};

use super::{
    api::{Bucket, BurnupPoint, DashboardData, UpcomingTask, load_dashboard},
    live::use_project_changed,
};
use crate::{
    api::handle_error,
    components::ui::{AvatarSize, Skeleton},
    features::{
        task::dates::{format_due_date, is_overdue, today},
        teammate::TeammateAvatar,
    },
};

// ---------------------------------------------------------------------------
// Pure chart helpers
// ---------------------------------------------------------------------------

/// The smallest "nice" axis maximum (1, 2 or 5 times a power of ten) that is
/// at least `v` (and at least 1).
pub fn nice_max(v: i64) -> i64 {
    if v <= 1 {
        return 1;
    }
    let mut p = 1i64;
    while p * 10 < v {
        p *= 10;
    }
    for m in [1, 2, 5, 10] {
        if m * p >= v {
            return m * p;
        }
    }
    10 * p
}

/// Axis tick values from 0 to `max` (a [`nice_max`] value), at most five.
pub fn ticks(max: i64) -> Vec<i64> {
    let max = max.max(1);
    let step = if max <= 5 { 1 } else { nice_max((max + 3) / 4) };
    let mut out = Vec::new();
    let mut v = 0;
    while v <= max {
        out.push(v);
        v += step;
    }
    if out.last() != Some(&max) && max % step != 0 {
        out.push(max);
    }
    out
}

/// An SVG path through the points (`M x y L x y …`).
pub fn line_path(points: &[(f64, f64)]) -> String {
    let mut out = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        out.push_str(if i == 0 { "M" } else { " L" });
        out.push_str(&format!("{x:.1} {y:.1}"));
    }
    out
}

/// The area under the points down to `base_y`, closed.
pub fn area_path(points: &[(f64, f64)], base_y: f64) -> String {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return String::new();
    };
    format!(
        "{} L{:.1} {base_y:.1} L{:.1} {base_y:.1} Z",
        line_path(points),
        last.0,
        first.0
    )
}

/// Shorten a label to `max` characters with an ellipsis.
pub fn short_label(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// "Nov 2" from `YYYY-MM-DD`.
fn day_label(date: &str) -> String {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|d| d.format("%b %-d").to_string())
        .unwrap_or_else(|_| date.to_owned())
}

/// Assignee buckets with "Unassigned" last.
fn assignees_ordered(mut b: Vec<Bucket>) -> Vec<Bucket> {
    b.sort_by_key(|x| x.key.is_empty());
    b
}

fn plural(n: i64, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

// ---------------------------------------------------------------------------
// Components
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum State {
    Loading,
    Ready(Box<DashboardData>),
    Failed(String),
}

#[component]
pub fn ProjectDashboard(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let state = RwSignal::new(State::Loading);
    let version = RwSignal::new(0u32);
    // Load on the client (the first render, on the server too, is the skeleton).
    Effect::new(move |_| {
        let id = project_id.get();
        version.track();
        if id.is_empty() {
            return;
        }
        spawn_local(async move {
            match load_dashboard(&id, today()).await {
                Ok(d) => {
                    if project_id.get_untracked() == id {
                        state.try_set(State::Ready(Box::new(d)));
                    }
                }
                Err(e) => {
                    let e = handle_error(e);
                    state.try_set(State::Failed(e.to_string()));
                }
            }
        });
    });
    use_project_changed(project_id, move || {
        version.try_update(|v| *v += 1);
    });

    view! {
        <div class="pl-dashboard" data-testid="Dashboard">
            {move || match state.get() {
                State::Loading => view! { <DashboardSkeleton /> }.into_any(),
                State::Failed(e) => {
                    view! {
                        <div class="pl-placeholder" role="alert">
                            <p class="pl-text pl-text--md pl-text--medium">"Couldn't load the dashboard"</p>
                            <p class="pl-text pl-text--sm">{e}</p>
                            <button
                                type="button"
                                class="pl-text-link"
                                on:click=move |_| version.update(|v| *v += 1)
                            >
                                "Try again"
                            </button>
                        </div>
                    }
                        .into_any()
                }
                State::Ready(d) if d.total == 0 => {
                    view! {
                        <div class="pl-placeholder" data-testid="DashboardEmpty">
                            <p class="pl-text pl-text--md pl-text--medium">"No tasks yet"</p>
                            <p class="pl-text pl-text--sm">
                                "Add tasks to this project to see its progress, workload and upcoming work here."
                            </p>
                        </div>
                    }
                        .into_any()
                }
                State::Ready(d) => view! { <DashboardBody data=*d project_id=project_id /> }.into_any(),
            }}
        </div>
    }
}

#[component]
fn DashboardSkeleton() -> impl IntoView {
    view! {
        <div class="pl-dashboard__stats" aria-busy="true" aria-label="Loading the dashboard">
            {(0..5).map(|_| view! { <Skeleton class="pl-dashboard__stat" style="height:88px" /> }).collect_view()}
        </div>
        <div class="pl-dashboard__grid">
            {(0..4).map(|_| view! { <Skeleton class="pl-dashboard__card" style="height:300px" /> }).collect_view()}
        </div>
    }
}

#[component]
fn DashboardBody(data: DashboardData, project_id: Signal<String>) -> impl IntoView {
    let pct = if data.total > 0 {
        data.completed * 100 / data.total
    } else {
        0
    };
    let stats: Vec<(&'static str, i64, &'static str, String)> = vec![
        ("Total tasks", data.total, "", String::new()),
        (
            "Completed",
            data.completed,
            "pl-dashboard__stat--completed",
            format!("{pct}% done"),
        ),
        (
            "Incomplete",
            data.incomplete,
            "pl-dashboard__stat--incomplete",
            String::new(),
        ),
        (
            "Overdue",
            data.overdue,
            "pl-dashboard__stat--overdue",
            String::new(),
        ),
        (
            "Milestones",
            data.milestones,
            "pl-dashboard__stat--milestone",
            String::new(),
        ),
    ];
    let by_assignee = assignees_ordered(data.by_assignee.clone());
    view! {
        <ul class="pl-dashboard__stats" aria-label="Task counts">
            {stats
                .into_iter()
                .map(|(label, n, class, sub)| {
                    let class = if n == 0 { "" } else { class };
                    view! {
                        <li class=format!("pl-dashboard__stat {class}")>
                            <span class="pl-dashboard__stat-label">{label}</span>
                            <span class="pl-dashboard__stat-value">{n}</span>
                            <span class="pl-dashboard__stat-sub">{sub}</span>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
        <div class="pl-dashboard__grid">
            <section class="pl-dashboard__card" aria-labelledby="dash-section-h">
                <h3 class="pl-dashboard__card-title" id="dash-section-h">"Tasks by section"</h3>
                <SectionChart buckets=data.by_section.clone() />
            </section>
            <section class="pl-dashboard__card" aria-labelledby="dash-assignee-h">
                <h3 class="pl-dashboard__card-title" id="dash-assignee-h">"Tasks by assignee"</h3>
                <AssigneeChart buckets=by_assignee />
            </section>
            <section class="pl-dashboard__card pl-dashboard__card--wide" aria-labelledby="dash-burnup-h">
                <h3 class="pl-dashboard__card-title" id="dash-burnup-h">"Completion over time"</h3>
                <BurnupChart points=data.burnup.clone() />
            </section>
            <section class="pl-dashboard__card" aria-labelledby="dash-upcoming-h">
                <h3 class="pl-dashboard__card-title" id="dash-upcoming-h">"Upcoming"</h3>
                <UpcomingList tasks=data.upcoming.clone() project_id=project_id />
            </section>
        </div>
    }
}

#[component]
fn Legend(items: Vec<(&'static str, &'static str)>) -> impl IntoView {
    view! {
        <ul class="pl-dash-legend" aria-hidden="true">
            {items
                .into_iter()
                .map(|(label, class)| {
                    view! {
                        <li>
                            <span class=format!("pl-dash-legend__swatch {class}")></span>
                            {label}
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// The numbers behind a bar chart, for screen readers and on demand.
#[component]
fn BucketTable(buckets: Vec<Bucket>, first: &'static str) -> impl IntoView {
    view! {
        <details class="pl-dash-data">
            <summary>"Show data"</summary>
            <table>
                <thead>
                    <tr>
                        <th scope="col">{first}</th>
                        <th scope="col">"Completed"</th>
                        <th scope="col">"Incomplete"</th>
                    </tr>
                </thead>
                <tbody>
                    {buckets
                        .into_iter()
                        .map(|b| {
                            view! {
                                <tr>
                                    <th scope="row">{b.label}</th>
                                    <td>{b.completed}</td>
                                    <td>{b.incomplete}</td>
                                </tr>
                            }
                        })
                        .collect_view()}
                </tbody>
            </table>
        </details>
    }
}

const W: f64 = 560.0;

#[component]
fn SectionChart(buckets: Vec<Bucket>) -> impl IntoView {
    let h = 240.0;
    let (left, right, top, bottom) = (36.0, 8.0, 12.0, 40.0);
    let max = nice_max(
        buckets
            .iter()
            .map(|b| b.completed + b.incomplete)
            .max()
            .unwrap_or(0),
    );
    let plot_w = W - left - right;
    let plot_h = h - top - bottom;
    let n = buckets.len().max(1) as f64;
    let slot = plot_w / n;
    let bar_w = (slot * 0.6).min(56.0);
    let y = move |v: i64| top + plot_h - plot_h * v as f64 / max as f64;
    let summary = buckets
        .iter()
        .map(|b| {
            format!(
                "{}: {} completed, {} incomplete",
                b.label, b.completed, b.incomplete
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let max_chars = ((slot / 7.0) as usize).clamp(4, 18);
    view! {
        <svg
            class="pl-dash-chart"
            viewBox=format!("0 0 {W} {h}")
            role="img"
            aria-labelledby="dash-section-title dash-section-desc"
        >
            <title id="dash-section-title">"Tasks by section"</title>
            <desc id="dash-section-desc">{summary}</desc>
            {ticks(max)
                .into_iter()
                .map(|t| {
                    let yy = y(t);
                    view! {
                        <line class="pl-dash-grid" x1=left x2=W - right y1=yy y2=yy />
                        <text class="pl-dash-axis" x=left - 6.0 y=yy + 4.0 text-anchor="end">{t}</text>
                    }
                })
                .collect_view()}
            {buckets
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let cx = left + slot * (i as f64 + 0.5);
                    let x = cx - bar_w / 2.0;
                    let yc = y(b.completed);
                    let yt = y(b.completed + b.incomplete);
                    let base = top + plot_h;
                    let tip = format!("{}: {} completed, {} incomplete", b.label, b.completed, b.incomplete);
                    view! {
                        <g class="pl-dash-bar">
                            <title>{tip}</title>
                            <rect class="pl-dash-fill--completed" x=x y=yc width=bar_w height=(base - yc).max(0.0) rx="2" />
                            <rect class="pl-dash-fill--incomplete" x=x y=yt width=bar_w height=(yc - yt).max(0.0) rx="2" />
                            <text class="pl-dash-label" x=cx y=base + 16.0 text-anchor="middle">
                                {short_label(&b.label, max_chars)}
                            </text>
                        </g>
                    }
                })
                .collect_view()}
        </svg>
        <Legend items=vec![("Completed", "pl-dash-fill--completed"), ("Incomplete", "pl-dash-fill--incomplete")] />
        <BucketTable buckets=buckets first="Section" />
    }
}

#[component]
fn AssigneeChart(buckets: Vec<Bucket>) -> impl IntoView {
    let row = 30.0;
    let (left, right, top) = (130.0, 40.0, 6.0);
    let h = top * 2.0 + row * buckets.len().max(1) as f64;
    let max = nice_max(
        buckets
            .iter()
            .map(|b| b.completed + b.incomplete)
            .max()
            .unwrap_or(0),
    );
    let plot_w = W - left - right;
    let x = move |v: i64| plot_w * v as f64 / max as f64;
    let summary = buckets
        .iter()
        .map(|b| {
            format!(
                "{}: {} completed, {} incomplete",
                b.label, b.completed, b.incomplete
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    view! {
        <svg
            class="pl-dash-chart"
            viewBox=format!("0 0 {W} {h}")
            role="img"
            aria-labelledby="dash-assignee-title dash-assignee-desc"
        >
            <title id="dash-assignee-title">"Tasks by assignee"</title>
            <desc id="dash-assignee-desc">{summary}</desc>
            {buckets
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let yy = top + row * i as f64;
                    let wc = x(b.completed);
                    let wi = x(b.incomplete);
                    let total = b.completed + b.incomplete;
                    let tip = format!("{}: {} completed, {} incomplete", b.label, b.completed, b.incomplete);
                    view! {
                        <g class="pl-dash-bar">
                            <title>{tip}</title>
                            <text class="pl-dash-label" x=left - 8.0 y=yy + row / 2.0 + 4.0 text-anchor="end">
                                {short_label(&b.label, 18)}
                            </text>
                            <rect class="pl-dash-fill--completed" x=left y=yy + 5.0 width=wc height=row - 10.0 rx="2" />
                            <rect class="pl-dash-fill--incomplete" x=left + wc y=yy + 5.0 width=wi height=row - 10.0 rx="2" />
                            <text class="pl-dash-axis" x=left + wc + wi + 6.0 y=yy + row / 2.0 + 4.0>{total}</text>
                        </g>
                    }
                })
                .collect_view()}
        </svg>
        <Legend items=vec![("Completed", "pl-dash-fill--completed"), ("Incomplete", "pl-dash-fill--incomplete")] />
        <BucketTable buckets=buckets first="Assignee" />
    }
}

#[component]
fn BurnupChart(points: Vec<BurnupPoint>) -> impl IntoView {
    let w = 900.0;
    let h = 260.0;
    let (left, right, top, bottom) = (36.0, 12.0, 12.0, 30.0);
    let plot_w = w - left - right;
    let plot_h = h - top - bottom;
    let max = nice_max(points.iter().map(|p| p.total).max().unwrap_or(0));
    let n = points.len();
    let px = move |i: usize| {
        if n <= 1 {
            left + plot_w / 2.0
        } else {
            left + plot_w * i as f64 / (n - 1) as f64
        }
    };
    let py = move |v: i64| top + plot_h - plot_h * v as f64 / max as f64;
    let total: Vec<(f64, f64)> = points
        .iter()
        .enumerate()
        .map(|(i, p)| (px(i), py(p.total)))
        .collect();
    let done: Vec<(f64, f64)> = points
        .iter()
        .enumerate()
        .map(|(i, p)| (px(i), py(p.completed)))
        .collect();
    // A single day (a new project): flat lines across the plot.
    let spread = |v: Vec<(f64, f64)>| match v.as_slice() {
        [(_, y)] => vec![(left, *y), (left + plot_w, *y)],
        _ => v,
    };
    let (total, done) = (spread(total), spread(done));
    let base = top + plot_h;
    let summary = match (points.first(), points.last()) {
        (Some(a), Some(b)) => format!(
            "From {} to {}: scope went from {} to {} tasks; completed from {} to {}.",
            day_label(&a.date),
            day_label(&b.date),
            a.total,
            b.total,
            a.completed,
            b.completed
        ),
        _ => "No data".into(),
    };
    let label_idx: Vec<usize> = match n {
        0 => vec![],
        1 => vec![0],
        2 => vec![0, 1],
        _ => vec![0, n / 2, n - 1],
    };
    let last = points.last().cloned();
    view! {
        <svg
            class="pl-dash-chart"
            viewBox=format!("0 0 {w} {h}")
            role="img"
            aria-labelledby="dash-burnup-title dash-burnup-desc"
        >
            <title id="dash-burnup-title">"Completion over time (burn-up)"</title>
            <desc id="dash-burnup-desc">{summary}</desc>
            {ticks(max)
                .into_iter()
                .map(|t| {
                    let yy = py(t);
                    view! {
                        <line class="pl-dash-grid" x1=left x2=w - right y1=yy y2=yy />
                        <text class="pl-dash-axis" x=left - 6.0 y=yy + 4.0 text-anchor="end">{t}</text>
                    }
                })
                .collect_view()}
            <path class="pl-dash-area--completed" d=area_path(&done, base) />
            <path class="pl-dash-line--total" d=line_path(&total) />
            <path class="pl-dash-line--completed" d=line_path(&done) />
            {label_idx
                .into_iter()
                .map(|i| {
                    let anchor = if n == 1 {
                        "middle"
                    } else if i == 0 { "start" } else if i + 1 == n { "end" } else { "middle" };
                    view! {
                        <text class="pl-dash-axis" x=px(i) y=base + 18.0 text-anchor=anchor>
                            {day_label(&points[i].date)}
                        </text>
                    }
                })
                .collect_view()}
            {last.map(|p| {
                let x = if n == 1 { left + plot_w } else { px(n - 1) };
                let (yt, yc) = (py(p.total), py(p.completed));
                view! {
                    <circle class="pl-dash-dot--total" cx=x cy=yt r="3.5" />
                    <circle class="pl-dash-dot--completed" cx=x cy=yc r="3.5" />
                }
            })}
        </svg>
        <Legend items=vec![("Total tasks", "pl-dash-swatch--total"), ("Completed", "pl-dash-fill--completed")] />
        <details class="pl-dash-data">
            <summary>"Show data"</summary>
            <table>
                <thead>
                    <tr>
                        <th scope="col">"Date"</th>
                        <th scope="col">"Total"</th>
                        <th scope="col">"Completed"</th>
                    </tr>
                </thead>
                <tbody>
                    {points
                        .iter()
                        .map(|p| {
                            view! {
                                <tr>
                                    <th scope="row">{p.date.clone()}</th>
                                    <td>{p.total}</td>
                                    <td>{p.completed}</td>
                                </tr>
                            }
                        })
                        .collect_view()}
                </tbody>
            </table>
        </details>
    }
}

#[component]
fn UpcomingList(tasks: Vec<UpcomingTask>, project_id: Signal<String>) -> impl IntoView {
    if tasks.is_empty() {
        return view! { <p class="pl-dashboard__empty">"Nothing due soon."</p> }.into_any();
    }
    let label = plural(tasks.len() as i64, "upcoming task");
    view! {
        <ul class="pl-dashboard__upcoming" aria-label=label>
            {tasks
                .into_iter()
                .map(|t| {
                    let href = format!("/projects/{}/task/{}", project_id.get_untracked(), t.id);
                    let overdue = is_overdue(&t.due_date);
                    let due = format_due_date(&t.due_date);
                    let assignee = t.assignee_id.clone().unwrap_or_default();
                    view! {
                        <li>
                            <a class="pl-dashboard__upcoming-row" href=href>
                                <span class="pl-dashboard__upcoming-name pl-truncate">{t.name.clone()}</span>
                                <span
                                    class="pl-dashboard__upcoming-due"
                                    data-overdue=overdue.then_some("")
                                >
                                    {due}
                                </span>
                                {(!assignee.is_empty()).then(|| view! {
                                    <TeammateAvatar teammate_id=assignee.clone() size=AvatarSize::Xs show_profile=false />
                                })}
                            </a>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_axis() {
        assert_eq!(nice_max(0), 1);
        assert_eq!(nice_max(1), 1);
        assert_eq!(nice_max(3), 5);
        assert_eq!(nice_max(7), 10);
        assert_eq!(nice_max(11), 20);
        assert_eq!(nice_max(48), 50);
        assert_eq!(nice_max(51), 100);
        assert_eq!(ticks(1), vec![0, 1]);
        assert_eq!(ticks(5), vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(ticks(50), vec![0, 20, 40, 50]);
        assert_eq!(ticks(10), vec![0, 5, 10]);
        assert_eq!(ticks(20), vec![0, 5, 10, 15, 20]);
    }

    #[test]
    fn paths() {
        let p = [(0.0, 10.0), (5.0, 2.5)];
        assert_eq!(line_path(&p), "M0.0 10.0 L5.0 2.5");
        assert_eq!(
            area_path(&p, 20.0),
            "M0.0 10.0 L5.0 2.5 L5.0 20.0 L0.0 20.0 Z"
        );
        assert_eq!(area_path(&[], 1.0), "");
    }

    #[test]
    fn labels() {
        assert_eq!(short_label("Design", 10), "Design");
        assert_eq!(short_label("Engineering work", 8), "Enginee…");
        assert_eq!(day_label("2026-11-02"), "Nov 2");
        let b = |k: &str| Bucket {
            key: k.into(),
            ..Default::default()
        };
        let ordered = assignees_ordered(vec![b(""), b("a"), b("b")]);
        assert_eq!(
            ordered.iter().map(|x| x.key.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", ""]
        );
    }
}
