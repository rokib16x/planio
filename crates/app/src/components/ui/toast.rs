//! `components/ui/toast`: the toaster (bottom-start, closable). One
//! queue for the whole app: provided and mounted once at the root, so toasts
//! survive navigation (closing the task detail, switching views).
//!
//! ```ignore
//! let toasts = use_toasts();
//! toasts.error("Couldn't save the task", "Please try again.");
//! // A toast with an action button (stays 10 seconds):
//! toasts.show("Task was deleted", "Undo", move || restore());
//! ```
//!
//! An action runs after the component that created the toast may be gone, so
//! its callback must only use app-lifetime state (the shell's stores, the toast
//! queue, plain values), not signals owned by a page or the task detail.

use std::{sync::Arc, time::Duration};

use leptos::prelude::*;

use super::{Icon, IconName, Spinner, SpinnerSize, icon::CLOSE_SVG};

/// How long a toast stays: 5 seconds, 10 with an action (e.g. undo).
pub const DEFAULT_DURATION: Duration = Duration::from_secs(5);
pub const ACTION_DURATION: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
    Loading,
}

/// A button in a toast (e.g. "Undo"); clicking it runs `on_action` and closes the toast.
#[derive(Clone)]
pub struct ToastAction {
    pub label: String,
    pub on_action: Arc<dyn Fn() + Send + Sync>,
}

impl ToastAction {
    pub fn new(label: impl Into<String>, on_action: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            label: label.into(),
            on_action: Arc::new(on_action),
        }
    }
}

#[derive(Clone)]
pub struct ToastItem {
    pub id: u64,
    pub kind: ToastKind,
    pub title: String,
    pub description: String,
    pub action: Option<ToastAction>,
}

/// Handle to the toast queue (`Copy`; get it with [`use_toasts`]).
#[derive(Clone, Copy)]
pub struct Toasts {
    items: RwSignal<Vec<ToastItem>>,
    next: StoredValue<u64>,
}

/// Compatibility name of [`Toasts`] for older call sites (undo toasts used to have
/// their own queue).
pub type ActionToasts = Toasts;

impl Toasts {
    fn detached() -> Self {
        Self {
            items: RwSignal::new(Vec::new()),
            next: StoredValue::new(1),
        }
    }

    /// Show a toast; returns its id. It closes after `duration` (`None`: stays
    /// until dismissed).
    pub fn push(
        &self,
        kind: ToastKind,
        title: impl Into<String>,
        description: impl Into<String>,
        action: Option<ToastAction>,
        duration: Option<Duration>,
    ) -> u64 {
        let id = self.next.get_value();
        self.next.set_value(id + 1);
        self.items.update(|v| {
            v.push(ToastItem {
                id,
                kind,
                title: title.into(),
                description: description.into(),
                action,
            });
        });
        #[cfg(feature = "hydrate")]
        if let Some(d) = duration {
            let this = *self;
            set_timeout(move || this.dismiss(id), d);
        }
        #[cfg(not(feature = "hydrate"))]
        let _ = duration;
        id
    }

    /// Show a toast without an action; returns its id. Non-loading toasts close after 5 seconds.
    pub fn create(
        &self,
        kind: ToastKind,
        title: impl Into<String>,
        description: impl Into<String>,
    ) -> u64 {
        let duration = (kind != ToastKind::Loading).then_some(DEFAULT_DURATION);
        self.push(kind, title, description, None, duration)
    }

    pub fn info(&self, title: impl Into<String>, description: impl Into<String>) -> u64 {
        self.create(ToastKind::Info, title, description)
    }
    pub fn success(&self, title: impl Into<String>, description: impl Into<String>) -> u64 {
        self.create(ToastKind::Success, title, description)
    }
    pub fn error(&self, title: impl Into<String>, description: impl Into<String>) -> u64 {
        self.create(ToastKind::Error, title, description)
    }
    pub fn loading(&self, title: impl Into<String>) -> u64 {
        self.create(ToastKind::Loading, title, "")
    }

    /// A success toast with one action (e.g. "Undo"), closing after 10 seconds.
    pub fn show(
        &self,
        description: impl Into<String>,
        label: impl Into<String>,
        on_action: impl Fn() + Send + Sync + 'static,
    ) -> u64 {
        self.push(
            ToastKind::Success,
            "",
            description,
            Some(ToastAction::new(label, on_action)),
            Some(ACTION_DURATION),
        )
    }

    /// "… · Undo" (`show(description, "Undo", undo)`).
    pub fn undo(
        &self,
        description: impl Into<String>,
        undo: impl Fn() + Send + Sync + 'static,
    ) -> u64 {
        self.show(description, "Undo", undo)
    }

    pub fn dismiss(&self, id: u64) {
        self.items.try_update(|v| v.retain(|t| t.id != id));
    }
}

#[cfg(feature = "hydrate")]
thread_local! {
    /// The browser app's queue, for code running without a reactive owner (event
    /// handlers, callbacks) where `use_context` finds nothing.
    static ROOT: std::cell::Cell<Option<Toasts>> = const { std::cell::Cell::new(None) };
}

/// Provide the toast queue (once, at the app root).
pub fn provide_toasts() -> Toasts {
    let t = Toasts::detached();
    provide_context(t);
    #[cfg(feature = "hydrate")]
    ROOT.with(|r| r.set(Some(t)));
    t
}

/// The app's toast queue (also from event handlers in the browser). Falls back to a
/// detached queue outside the app.
pub fn use_toasts() -> Toasts {
    if let Some(t) = use_context::<Toasts>() {
        return t;
    }
    #[cfg(feature = "hydrate")]
    if let Some(t) = ROOT.with(|r| r.get()) {
        return t;
    }
    Toasts::detached()
}

/// Compatibility alias of [`use_toasts`] (no separate queue is created).
pub fn provide_action_toasts() -> Toasts {
    use_toasts()
}

/// Renders the toasts; mount once (the app root does).
#[component]
pub fn Toaster() -> impl IntoView {
    let toasts = use_toasts();
    view! {
        <div class="pl-toaster" aria-live="polite">
            <For each=move || toasts.items.get() key=|t| t.id let:t>
                <div class="pl-toast" role="status" data-type=match t.kind {
                    ToastKind::Info | ToastKind::Loading => "info",
                    ToastKind::Success => "success",
                    ToastKind::Warning => "warning",
                    ToastKind::Error => "error",
                }>
                    {match t.kind {
                        ToastKind::Loading => view! { <Spinner size=SpinnerSize::Sm color="blue.600" /> }.into_any(),
                        ToastKind::Success => view! { <Icon icon=IconName::CheckCircle inherit=true class="pl-toast__indicator" /> }.into_any(),
                        _ => view! { <Icon icon=IconName::InfoCircle inherit=true class="pl-toast__indicator" /> }.into_any(),
                    }}
                    <div class="pl-toast__body">
                        {(!t.title.is_empty()).then(|| view! { <p class="pl-toast__title">{t.title.clone()}</p> })}
                        {(!t.description.is_empty()).then(|| view! { <p class="pl-toast__description">{t.description.clone()}</p> })}
                    </div>
                    {t.action.clone().map(|a| {
                        let id = t.id;
                        view! {
                            <button
                                type="button"
                                class="pl-toast__action"
                                on:click=move |_| {
                                    toasts.dismiss(id);
                                    // Actions read stores outside any view; don't subscribe.
                                    untrack(|| (a.on_action)());
                                }
                            >
                                {a.label.clone()}
                            </button>
                        }
                    })}
                    <button
                        type="button"
                        class="pl-toast__close"
                        aria-label="Close"
                        on:click=move |_| toasts.dismiss(t.id)
                        inner_html=CLOSE_SVG
                    ></button>
                </div>
            </For>
        </div>
    }
}
