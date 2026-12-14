//! Keyboard shortcuts: one window listener in the shell ([`GlobalShortcuts`]),
//! the `?` help dialog, and Alt+↑/↓ reordering in list views
//! ([`use_reorder_shortcuts`]). All of them can be turned off in Settings →
//! Keyboard shortcuts (`shortcutsEnabled`).
//!
//! Single-key shortcuts are ignored while typing in a field; Escape and
//! Ctrl/Cmd+Enter work everywhere.

use leptos::prelude::*;
#[cfg(feature = "hydrate")]
use leptos::{ev, leptos_dom::helpers::window_event_listener};
#[cfg(feature = "hydrate")]
use leptos_router::hooks::use_navigate;

use super::state::use_prefs;
use crate::{
    components::ui::{Dialog, DialogBody, DialogCloseButton, DialogHeader},
    features::task_views::ViewCtx,
};

/// `(keys, what it does)`, as listed in the help dialog and settings.
pub const SHORTCUTS: &[(&str, &str)] = &[
    ("?", "Show keyboard shortcuts"),
    ("Ctrl / ⌘ + K", "Open the command palette"),
    ("Q", "Quick add a task"),
    ("/", "Search"),
    ("G then H", "Go to Home"),
    ("G then M", "Go to My Tasks"),
    ("G then I", "Go to Inbox"),
    ("G then S", "Go to Settings"),
    ("Esc", "Close the task drawer"),
    ("Ctrl / ⌘ + Enter", "Post the comment you are writing"),
    (
        "Alt + ↑ / ↓",
        "Move the selected task up or down (list, manual order)",
    ),
];

/// What a key press does (pure, so it can be tested).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    QuickAdd,
    Search,
    Go(&'static str),
    CloseDrawer,
    SubmitComment,
    /// Wait for the second key of `G then …`.
    StartGo,
    /// Ctrl/⌘+K: the command palette (`features::integrations::palette`).
    Palette,
}

/// A key press, reduced to what matters here.
#[derive(Clone, Debug, Default)]
pub struct Key<'a> {
    pub key: &'a str,
    pub ctrl_or_meta: bool,
    pub alt: bool,
    /// Focus is in an input, textarea, select or editor.
    pub typing: bool,
    /// `G` was pressed just before.
    pub after_g: bool,
}

pub fn action_for(k: &Key<'_>) -> Option<Action> {
    if k.key == "Escape" {
        return Some(Action::CloseDrawer);
    }
    if k.key == "Enter" && k.ctrl_or_meta {
        return Some(Action::SubmitComment);
    }
    if k.ctrl_or_meta && !k.alt && k.key.eq_ignore_ascii_case("k") {
        return Some(Action::Palette);
    }
    if k.typing || k.ctrl_or_meta || k.alt {
        return None;
    }
    if k.after_g {
        return match k.key {
            "h" | "H" => Some(Action::Go("/")),
            "m" | "M" => Some(Action::Go("/my_tasks")),
            "i" | "I" => Some(Action::Go("/inbox")),
            "s" | "S" => Some(Action::Go("/settings")),
            _ => None,
        };
    }
    match k.key {
        "?" => Some(Action::Help),
        "q" | "Q" => Some(Action::QuickAdd),
        "/" => Some(Action::Search),
        "g" | "G" => Some(Action::StartGo),
        _ => None,
    }
}

/// The page behind an open task drawer (`/inbox/task/x` → `/inbox`).
pub fn drawer_parent(path: &str) -> Option<String> {
    let (base, _) = path.split_once("/task/")?;
    Some(if base.is_empty() {
        "/".into()
    } else {
        base.into()
    })
}

/// The help dialog's open state (provided by [`GlobalShortcuts`]).
#[derive(Clone, Copy)]
pub struct ShortcutsHelp(pub RwSignal<bool>);

#[component]
pub fn ShortcutsTable() -> impl IntoView {
    view! {
        <table class="pl-shortcuts">
            <tbody>
                {SHORTCUTS
                    .iter()
                    .map(|(keys, what)| {
                        view! {
                            <tr>
                                <td class="pl-shortcuts__keys">
                                    {keys
                                        .split(' ')
                                        .map(|k| {
                                            if matches!(k, "then" | "+" | "/") && keys.len() > 1 {
                                                view! { <span class="pl-shortcuts__sep">{k.to_owned()}</span> }.into_any()
                                            } else {
                                                view! { <kbd class="pl-kbd">{k.to_owned()}</kbd> }.into_any()
                                            }
                                        })
                                        .collect_view()}
                                </td>
                                <td class="pl-shortcuts__what">{*what}</td>
                            </tr>
                        }
                    })
                    .collect_view()}
            </tbody>
        </table>
    }
}

/// The global shortcut listener and the `?` dialog (rendered once in the shell).
#[component]
pub fn GlobalShortcuts() -> impl IntoView {
    let help = ShortcutsHelp(RwSignal::new(false));
    provide_context(help);
    let prefs = use_prefs();
    #[cfg(not(feature = "hydrate"))]
    let _ = prefs;
    #[cfg(feature = "hydrate")]
    {
        let navigate = use_navigate();
        let g_at = StoredValue::new(None::<f64>);
        let handle = window_event_listener(ev::keydown, move |e: ev::KeyboardEvent| {
            if !prefs.prefs.with_untracked(|p| p.shortcuts_enabled) || e.default_prevented() {
                return;
            }
            let now = js_sys::Date::now();
            let after_g = g_at.get_value().is_some_and(|t| now - t < 1500.0);
            g_at.set_value(None);
            let key = e.key();
            let k = Key {
                key: &key,
                ctrl_or_meta: e.ctrl_key() || e.meta_key(),
                alt: e.alt_key(),
                typing: dom::typing(),
                after_g,
            };
            let Some(action) = action_for(&k) else {
                return;
            };
            match action {
                Action::StartGo => {
                    g_at.set_value(Some(now));
                }
                Action::Help => {
                    e.prevent_default();
                    help.0.update(|o| *o = !*o);
                }
                Action::Search => {
                    if dom::focus("input.pl-input[type=search][aria-label=Search]") {
                        e.prevent_default();
                    }
                }
                Action::QuickAdd => {
                    e.prevent_default();
                    if !dom::click("[data-shortcut=add-task]") {
                        navigate("/my_tasks/list", Default::default());
                        dom::click_when_ready("[data-shortcut=add-task]", 30);
                    }
                }
                Action::Go(path) => {
                    e.prevent_default();
                    navigate(path, Default::default());
                }
                Action::CloseDrawer => {
                    if k.typing || dom::overlay_open() {
                        return;
                    }
                    let path = window().location().pathname().unwrap_or_default();
                    if let Some(parent) = drawer_parent(&path) {
                        e.prevent_default();
                        navigate(&parent, Default::default());
                    }
                }
                Action::SubmitComment => {
                    if dom::submit_comment() {
                        e.prevent_default();
                    }
                }
                Action::Palette => {
                    if dom::click("[data-shortcut=command-palette]") {
                        e.prevent_default();
                    }
                }
            }
        });
        on_cleanup(move || handle.remove());
    }
    view! {
        <Dialog open=help.0 size="md" class="pl-shortcuts-dialog">
            <DialogHeader>"Keyboard shortcuts"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <ShortcutsTable />
                <p class="pl-settings__hint">
                    "Turn shortcuts off in "
                    <a class="pl-text-link" href="/settings/shortcuts" on:click=move |_| help.0.set(false)>
                        "Settings → Keyboard shortcuts"
                    </a>
                    "."
                </p>
            </DialogBody>
        </Dialog>
    }
}

/// Alt+↑/↓ on a list: move the focused task row (or the open task) one place
/// up or down within its section. Manual order only (no sort).
pub fn use_reorder_shortcuts(ctx: ViewCtx) {
    let prefs = use_prefs();
    #[cfg(feature = "hydrate")]
    {
        let handle = window_event_listener(ev::keydown, move |e: ev::KeyboardEvent| {
            let delta = match e.key().as_str() {
                "ArrowUp" => -1i64,
                "ArrowDown" => 1,
                _ => return,
            };
            if !e.alt_key()
                || e.ctrl_key()
                || e.meta_key()
                || !prefs.prefs.with_untracked(|p| p.shortcuts_enabled)
                || !untrack(|| ctx.is_sorted("NONE"))
            {
                return;
            }
            let Some(task_id) = dom::focused_task_id().or_else(|| {
                let path = window().location().pathname().unwrap_or_default();
                path.split_once("/task/")
                    .map(|(_, rest)| rest.split('/').next().unwrap_or_default().to_owned())
            }) else {
                return;
            };
            let Some(section) = untrack(|| ctx.section_of_task(&task_id)) else {
                return;
            };
            let ids = untrack(|| ctx.task_ids_in_section(&section));
            let Some(pos) = ids.iter().position(|i| *i == task_id) else {
                return;
            };
            let target = pos as i64 + delta;
            if target < 0 || target as usize >= ids.len() {
                return;
            }
            e.prevent_default();
            ctx.move_task_to(&task_id, &section, target as usize);
            // Keep focus on the moved row.
            let tid = task_id.clone();
            request_animation_frame(move || dom::focus_task(&tid));
        });
        on_cleanup(move || handle.remove());
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (ctx, prefs);
}

#[cfg(feature = "hydrate")]
use leptos::leptos_dom::helpers::request_animation_frame;

/// DOM helpers (browser only).
#[cfg(feature = "hydrate")]
mod dom {
    use leptos::prelude::*;
    use wasm_bindgen::JsCast;

    fn query(sel: &str) -> Option<web_sys::Element> {
        document().query_selector(sel).ok().flatten()
    }

    pub fn typing() -> bool {
        let Some(el) = document().active_element() else {
            return false;
        };
        let tag = el.tag_name().to_ascii_lowercase();
        matches!(tag.as_str(), "input" | "textarea" | "select")
            || el
                .closest("[contenteditable=''], [contenteditable=true], .ProseMirror")
                .ok()
                .flatten()
                .is_some()
    }

    pub fn focus(sel: &str) -> bool {
        match query(sel).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
            Some(el) => el.focus().is_ok(),
            None => false,
        }
    }

    pub fn click(sel: &str) -> bool {
        match query(sel).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
            Some(el) => {
                el.click();
                true
            }
            None => false,
        }
    }

    /// Click `sel` once it appears (polls every 100ms, `tries` times).
    pub fn click_when_ready(sel: &'static str, tries: u32) {
        if tries == 0 || click(sel) {
            return;
        }
        set_timeout(
            move || click_when_ready(sel, tries - 1),
            std::time::Duration::from_millis(100),
        );
    }

    /// A dialog (other than the task drawer) or menu is open: Escape is theirs.
    pub fn overlay_open() -> bool {
        query("[role=dialog]:not([data-testid=TaskDetail]), [role=menu]").is_some()
    }

    pub fn submit_comment() -> bool {
        let Some(active) = document().active_element() else {
            return false;
        };
        let Some(comment) = active.closest(".pl-td-comment").ok().flatten() else {
            return false;
        };
        match comment
            .query_selector(".pl-td-comment__post")
            .ok()
            .flatten()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            Some(b) => {
                b.click();
                true
            }
            None => false,
        }
    }

    pub fn focused_task_id() -> Option<String> {
        document()
            .active_element()?
            .closest("[data-dnd-item=task]")
            .ok()
            .flatten()?
            .get_attribute("data-dnd-id")
    }

    pub fn focus_task(id: &str) {
        let sel = format!("[data-dnd-id=\"{id}\"] .pl-cell__grab");
        focus(&sel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> Key<'_> {
        Key {
            key: k,
            ..Default::default()
        }
    }

    #[test]
    fn actions() {
        assert_eq!(action_for(&key("?")), Some(Action::Help));
        assert_eq!(action_for(&key("q")), Some(Action::QuickAdd));
        assert_eq!(action_for(&key("/")), Some(Action::Search));
        assert_eq!(action_for(&key("g")), Some(Action::StartGo));
        let after_g = |k| Key {
            key: k,
            after_g: true,
            ..Default::default()
        };
        assert_eq!(action_for(&after_g("m")), Some(Action::Go("/my_tasks")));
        assert_eq!(action_for(&after_g("i")), Some(Action::Go("/inbox")));
        assert_eq!(action_for(&after_g("x")), None);
        // Typing: single keys are text, Escape / Ctrl+Enter still work.
        let typing = |k| Key {
            key: k,
            typing: true,
            ..Default::default()
        };
        assert_eq!(action_for(&typing("q")), None);
        assert_eq!(action_for(&typing("Escape")), Some(Action::CloseDrawer));
        let submit = Key {
            key: "Enter",
            ctrl_or_meta: true,
            typing: true,
            ..Default::default()
        };
        assert_eq!(action_for(&submit), Some(Action::SubmitComment));
        // Ctrl/⌘+K opens the palette, even while typing.
        let palette = Key {
            key: "k",
            ctrl_or_meta: true,
            typing: true,
            ..Default::default()
        };
        assert_eq!(action_for(&palette), Some(Action::Palette));
        assert_eq!(
            action_for(&Key {
                key: "q",
                ctrl_or_meta: true,
                ..Default::default()
            }),
            None
        );
    }

    #[test]
    fn drawer_parents() {
        assert_eq!(drawer_parent("/inbox/task/0BA1").as_deref(), Some("/inbox"));
        assert_eq!(drawer_parent("/task/0BA1").as_deref(), Some("/"));
        assert_eq!(
            drawer_parent("/projects/p/task/t/feed/f").as_deref(),
            Some("/projects/p")
        );
        assert_eq!(drawer_parent("/my_tasks/list"), None);
    }
}
