//! The command palette: Ctrl/⌘+K (registered with the keyboard shortcuts in
//! `features::settings::shortcuts`) or the header's ⌘K button.
//!
//! - Empty query: recent items (`paletteRecent`) and every action / page.
//! - Typing: actions and pages ranked with `planio_core::fuzzy`, plus the
//!   server's fuzzy search (`paletteSearch`: tasks, projects, people,
//!   portfolios, goals, saved searches, docs; privacy-checked server-side).
//! - ↑/↓ move, Enter runs, Esc closes. Opening a search result records it as
//!   a recent item.
//!
//! **Extension point**: other areas add actions with
//! [`PaletteState::register`] (e.g. "Start timer" from time tracking); they
//! show up with the built-in ones.

use std::{sync::Arc, time::Duration};

use leptos::{
    html,
    leptos_dom::helpers::{TimeoutHandle, set_timeout_with_handle},
    prelude::*,
    task::spawn_local,
};
use planio_core::{fuzzy, models::PreferencesPatch};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{fetch, graphql as q};
use crate::{
    components::{
        layout::use_modals,
        ui::{Dialog, Icon, IconName, IconSize, Spinner, SpinnerSize},
    },
    features::{collab::CollabModals, settings::use_prefs},
    state::global::GlobalState,
};

/// An action in the palette.
#[derive(Clone)]
pub struct PaletteCommand {
    /// Stable id (later registrations with the same id replace earlier ones).
    pub id: String,
    pub label: String,
    /// Extra words to match (`"new add"`).
    pub keywords: String,
    pub icon: IconName,
    pub run: Arc<dyn Fn() + Send + Sync>,
}

impl PaletteCommand {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        icon: IconName,
        run: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            keywords: String::new(),
            icon,
            run: Arc::new(run),
        }
    }

    pub fn keywords(mut self, k: impl Into<String>) -> Self {
        self.keywords = k.into();
        self
    }
}

/// The palette's open state and the actions other areas registered.
#[derive(Clone, Copy)]
pub struct PaletteState {
    pub open: RwSignal<bool>,
    extra: RwSignal<Vec<PaletteCommand>>,
}

impl PaletteState {
    /// Add (or replace, by id) an action.
    pub fn register(&self, cmd: PaletteCommand) {
        self.extra.update(|v| {
            v.retain(|c| c.id != cmd.id);
            v.push(cmd);
        });
    }

    pub fn unregister(&self, id: &str) {
        self.extra.update(|v| v.retain(|c| c.id != id));
    }
}

/// Provide the palette state (the app shell calls this once).
pub fn provide_palette() -> PaletteState {
    let s = PaletteState {
        open: RwSignal::new(false),
        extra: RwSignal::new(Vec::new()),
    };
    provide_context(s);
    s
}

pub fn use_palette() -> Option<PaletteState> {
    use_context::<PaletteState>()
}

/// A server result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    kind: String,
    id: String,
    title: String,
    subtitle: String,
    href: String,
    completed: bool,
}

/// One row of the list.
#[derive(Clone)]
enum Target {
    Go {
        href: String,
        recent: Option<(String, String)>,
    },
    Run(Arc<dyn Fn() + Send + Sync>),
}

#[derive(Clone)]
struct Entry {
    key: String,
    section: &'static str,
    title: String,
    subtitle: String,
    icon: IconName,
    completed: bool,
    target: Target,
}

fn kind_icon(kind: &str, completed: bool) -> IconName {
    match kind {
        "task" if completed => IconName::CheckCircleFilled,
        "task" => IconName::CheckCircle,
        "project" => IconName::OutlineProject,
        "person" => IconName::User,
        "portfolio" => IconName::GridAlt,
        "goal" => IconName::Rocket,
        "saved_search" => IconName::FilterAlt,
        "doc" => IconName::OutlineFileText,
        _ => IconName::Search,
    }
}

fn found_entry(f: Found, section: &'static str) -> Entry {
    let href = if f.kind == "person" {
        format!("/search?q={}", crate::auth::urlencode(&f.title))
    } else {
        f.href.clone()
    };
    Entry {
        key: format!("{}:{}", f.kind, f.id),
        section,
        icon: kind_icon(&f.kind, f.completed),
        completed: f.completed,
        subtitle: f.subtitle,
        title: f.title,
        target: Target::Go {
            href,
            recent: Some((f.kind, f.id)),
        },
    }
}

/// Pages to jump to: `(label, path, icon, keywords)`.
fn pages() -> Vec<(&'static str, String, IconName, &'static str)> {
    let mut v = vec![
        ("Home", "/".to_owned(), IconName::Home, "start"),
        (
            "My Tasks",
            "/my_tasks/list".to_owned(),
            IconName::CheckCircle,
            "mine assigned",
        ),
        (
            "Inbox",
            "/inbox".to_owned(),
            IconName::Bell,
            "notifications activity",
        ),
        (
            "Portfolios",
            "/portfolios".to_owned(),
            IconName::GridAlt,
            "",
        ),
        ("Goals", "/goals".to_owned(), IconName::Rocket, "okr"),
        (
            "Advanced search",
            "/search".to_owned(),
            IconName::FilterAlt,
            "find",
        ),
        (
            "Workspace docs",
            "/docs".to_owned(),
            IconName::OutlineFileText,
            "pages wiki",
        ),
        (
            "Import from Trello, Jira, Asana, Monday",
            "/import".to_owned(),
            IconName::Download,
            "csv json migrate",
        ),
        (
            "Admin console",
            "/admin".to_owned(),
            IconName::Group,
            "members roles",
        ),
        (
            "Archived projects",
            "/archived_projects".to_owned(),
            IconName::Save,
            "archive",
        ),
    ];
    for (id, label, icon) in crate::features::settings::TABS {
        v.push((
            label,
            format!("/settings/{id}"),
            *icon,
            "settings preferences",
        ));
    }
    v.push((
        "Webhooks",
        "/settings/webhooks".to_owned(),
        IconName::GitPullRequest,
        "settings integrations",
    ));
    v
}

/// The ⌘K button in the main header.
#[component]
pub fn PaletteButton() -> impl IntoView {
    let state = use_palette();
    view! {
        <button
            type="button"
            class="pl-palette-button"
            data-shortcut="command-palette"
            aria-label="Open the command palette"
            title="Command palette (Ctrl+K / ⌘K)"
            on:click=move |_| {
                if let Some(s) = state {
                    s.open.set(true);
                }
            }
        >
            // No magnifier: the search field beside it already has one.
            <kbd class="pl-kbd">"⌘K"</kbd>
        </button>
    }
}

/// The palette dialog (rendered once in the shell).
#[component]
pub fn CommandPalette() -> impl IntoView {
    let state = use_palette().unwrap_or_else(provide_palette);
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let cm = expect_context::<CollabModals>();
    let prefs = use_prefs();
    let navigate = crate::nav::stored_navigate();
    let query = RwSignal::new(String::new());
    let found = RwSignal::new(Vec::<Found>::new());
    let recent = RwSignal::new(Vec::<Found>::new());
    let loading = RwSignal::new(false);
    let selected = RwSignal::new(0usize);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let seq = StoredValue::new(0u64);
    let input_ref = NodeRef::<html::Input>::new();
    let list_ref = NodeRef::<html::Div>::new();

    let go = move |path: String| navigate.with_value(|n| n(&path, Default::default()));
    let builtins = move || -> Vec<PaletteCommand> {
        let mut v = vec![
            PaletteCommand::new(
                "create-task",
                "Create task",
                IconName::CheckCircle,
                move || cm.quick_task.set(true),
            )
            .keywords("new add todo"),
            PaletteCommand::new(
                "create-project",
                "Create project",
                IconName::OutlineProject,
                move || modals.create_project.set(true),
            )
            .keywords("new add"),
            PaletteCommand::new(
                "create-doc",
                "Create workspace doc",
                IconName::OutlineFileText,
                move || go("/docs?new=1".into()),
            )
            .keywords("new page write"),
            PaletteCommand::new(
                "go-my-tasks",
                "Go to My Tasks",
                IconName::CheckCircle,
                move || go("/my_tasks/list".into()),
            ),
            PaletteCommand::new("go-inbox", "Go to Inbox", IconName::Bell, move || {
                go("/inbox".into())
            }),
            PaletteCommand::new(
                "toggle-dark",
                "Toggle dark mode",
                IconName::Moon,
                move || {
                    use planio_core::models::Theme;
                    let dark = prefs.prefs.with_untracked(|p| p.theme == Theme::Dark);
                    prefs.update(PreferencesPatch {
                        theme: Some(if dark { Theme::Light } else { Theme::Dark }),
                        ..Default::default()
                    });
                },
            )
            .keywords("theme light night appearance"),
            PaletteCommand::new(
                "invite",
                "Invite teammates",
                IconName::UserPlus,
                move || modals.invite.set(true),
            )
            .keywords("add member people"),
        ];
        v.extend(state.extra.get());
        // Actions of bundles that are off are not offered.
        v.retain(|c| {
            use crate::features::onboarding::has_bundle;
            use planio_core::models::features::Bundle;
            match c.id.as_str() {
                "create-doc" => has_bundle(Bundle::FilesDocs),
                id if id.starts_with("automation.") => has_bundle(Bundle::Automation),
                _ => true,
            }
        });
        v
    };

    // Everything matching the query, in sections.
    let entries = Signal::derive(move || {
        let qtext = query.get();
        let qt = qtext.trim();
        let mut cmds: Vec<(i32, Entry)> = builtins()
            .into_iter()
            .filter_map(|c| {
                let score = fuzzy::score(qt, &c.label).or_else(|| {
                    fuzzy::score(qt, &format!("{} {}", c.label, c.keywords)).map(|s| s - 10)
                })?;
                Some((
                    score,
                    Entry {
                        key: format!("cmd:{}", c.id),
                        section: "Actions",
                        title: c.label.clone(),
                        subtitle: String::new(),
                        icon: c.icon,
                        completed: false,
                        target: Target::Run(c.run.clone()),
                    },
                ))
            })
            .collect();
        let mut nav: Vec<(i32, Entry)> = pages()
            .into_iter()
            .filter_map(|(label, path, icon, kw)| {
                let score = fuzzy::score(qt, label)
                    .or_else(|| fuzzy::score(qt, &format!("{label} {kw}")).map(|s| s - 10))?;
                Some((
                    score,
                    Entry {
                        key: format!("page:{path}"),
                        section: "Pages",
                        title: label.to_owned(),
                        subtitle: path.clone(),
                        icon,
                        completed: false,
                        target: Target::Go {
                            href: path,
                            recent: None,
                        },
                    },
                ))
            })
            .collect();
        let mut out = Vec::new();
        if qt.is_empty() {
            out.extend(recent.get().into_iter().map(|f| found_entry(f, "Recent")));
            out.extend(cmds.into_iter().map(|(_, e)| e));
            out.extend(nav.into_iter().map(|(_, e)| e));
            return out;
        }
        cmds.sort_by_key(|a| std::cmp::Reverse(a.0));
        nav.sort_by_key(|a| std::cmp::Reverse(a.0));
        // Best action / page matches first, then search results.
        out.extend(cmds.into_iter().take(4).map(|(_, e)| e));
        out.extend(found.get().into_iter().map(|f| found_entry(f, "Results")));
        out.extend(nav.into_iter().take(4).map(|(_, e)| e));
        out
    });

    let run_search = move |text: String| {
        let Some(ws) = untrack(|| g.workspace_id()) else {
            return;
        };
        seq.update_value(|s| *s += 1);
        let mine = seq.get_value();
        spawn_local(async move {
            let r = fetch::<Vec<Found>>(
                q::PALETTE_SEARCH,
                "paletteSearch",
                json!({ "w": ws, "q": text }),
            )
            .await;
            if seq.get_value() != mine {
                return;
            }
            loading.set(false);
            selected.set(0);
            found.set(r.unwrap_or_default());
        });
    };
    let on_input = move |v: String| {
        query.set(v.clone());
        selected.set(0);
        if let Some(h) = timer.get_value() {
            h.clear();
        }
        if v.trim().is_empty() {
            loading.set(false);
            found.set(Vec::new());
            return;
        }
        loading.set(true);
        if let Ok(h) = set_timeout_with_handle(
            move || run_search(v.trim().to_owned()),
            Duration::from_millis(150),
        ) {
            timer.set_value(Some(h));
        }
    };

    // Opening: reset, focus, load recent items.
    Effect::new(move |_| {
        if !state.open.get() {
            return;
        }
        query.set(String::new());
        found.set(Vec::new());
        selected.set(0);
        if let Some(ws) = untrack(|| g.workspace_id()) {
            spawn_local(async move {
                if let Ok(r) =
                    fetch::<Vec<Found>>(q::PALETTE_RECENT, "paletteRecent", json!({ "w": ws }))
                        .await
                {
                    recent.set(r);
                }
            });
        }
        #[cfg(feature = "hydrate")]
        leptos::leptos_dom::helpers::request_animation_frame(move || {
            if let Some(el) = input_ref.get_untracked() {
                let _ = el.focus();
            }
        });
    });

    let choose = move |e: Entry| {
        state.open.set(false);
        match e.target {
            Target::Run(f) => f(),
            Target::Go { href, recent } => {
                if let (Some((kind, id)), Some(ws)) = (recent, untrack(|| g.workspace_id())) {
                    spawn_local(async move {
                        let _ = fetch::<bool>(
                            q::RECORD_VISIT,
                            "recordPaletteVisit",
                            json!({ "i": { "workspaceId": ws, "kind": kind, "targetId": id } }),
                        )
                        .await;
                    });
                }
                go(href);
            }
        }
    };
    let scroll_into_view = move |i: usize| {
        #[cfg(feature = "hydrate")]
        {
            use wasm_bindgen::JsCast;
            if let Some(list) = list_ref.get_untracked()
                && let Ok(Some(el)) = list.query_selector(&format!("[data-index=\"{i}\"]"))
            {
                let top = el.unchecked_ref::<web_sys::HtmlElement>().offset_top();
                let h = el.client_height();
                let (view_top, view_h) = (list.scroll_top(), list.client_height());
                if top < view_top {
                    list.set_scroll_top(top);
                } else if top + h > view_top + view_h {
                    list.set_scroll_top(top + h - view_h);
                }
            }
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = (i, list_ref);
    };
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let n = entries.with_untracked(Vec::len);
        match ev.key().as_str() {
            "ArrowDown" if n > 0 => {
                ev.prevent_default();
                selected.update(|s| *s = (*s + 1) % n);
                scroll_into_view(selected.get_untracked());
            }
            "ArrowUp" if n > 0 => {
                ev.prevent_default();
                selected.update(|s| *s = (*s + n - 1) % n);
                scroll_into_view(selected.get_untracked());
            }
            "Enter" => {
                ev.prevent_default();
                if let Some(e) =
                    entries.with_untracked(|v| v.get(selected.get_untracked()).cloned())
                {
                    choose(e);
                }
            }
            "Escape" => {
                ev.prevent_default();
                state.open.set(false);
            }
            _ => {}
        }
    };

    view! {
        <Dialog open=state.open size="md" class="pl-palette">
            <div class="pl-palette__search">
                <Icon icon=IconName::Search size=IconSize::Sm color="fg.muted" />
                <input
                    node_ref=input_ref
                    class="pl-palette__input"
                    type="text"
                    placeholder="Search tasks, projects, people, docs… or type a command"
                    aria-label="Command palette"
                    role="combobox"
                    aria-expanded="true"
                    aria-controls="pl-palette-list"
                    autocomplete="off"
                    spellcheck="false"
                    prop:value=move || query.get()
                    on:input=move |ev| on_input(event_target_value(&ev))
                    on:keydown=on_key
                />
                <Show when=move || loading.get()>
                    <Spinner size=SpinnerSize::Sm color="gray.400" />
                </Show>
            </div>
            <div class="pl-palette__list" id="pl-palette-list" role="listbox" node_ref=list_ref>
                {move || {
                    let list = entries.get();
                    if list.is_empty() {
                        let text = query.get();
                        return view! {
                            <div class="pl-palette__empty">
                                {if loading.get() { "Searching…".to_owned() } else { format!("Nothing matches \u{201c}{}\u{201d}", text.trim()) }}
                            </div>
                        }
                        .into_any();
                    }
                    let mut last_section = "";
                    list.into_iter()
                        .enumerate()
                        .map(|(i, e)| {
                            let header = (e.section != last_section).then(|| {
                                last_section = e.section;
                                view! { <div class="pl-palette__section">{e.section}</div> }
                            });
                            let ec = e.clone();
                            view! {
                                {header}
                                <div
                                    class="pl-palette__item"
                                    role="option"
                                    data-index=i
                                    data-key=e.key.clone()
                                    aria-selected=move || (selected.get() == i).to_string()
                                    data-selected=move || (selected.get() == i).then_some("")
                                    on:pointermove=move |_| selected.set(i)
                                    on:mousedown=move |ev| {
                                        ev.prevent_default();
                                        choose(ec.clone());
                                    }
                                >
                                    <Icon icon=e.icon size=IconSize::Sm color="fg.muted" />
                                    <span class="pl-palette__title" data-completed=e.completed.then_some("")>{e.title.clone()}</span>
                                    <span class="pl-palette__subtitle">{e.subtitle.clone()}</span>
                                </div>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>
            <div class="pl-palette__footer">
                <span><kbd class="pl-kbd">"↑"</kbd><kbd class="pl-kbd">"↓"</kbd>" to move"</span>
                <span><kbd class="pl-kbd">"Enter"</kbd>" to open"</span>
                <span><kbd class="pl-kbd">"Esc"</kbd>" to close"</span>
            </div>
        </Dialog>
    }
}
