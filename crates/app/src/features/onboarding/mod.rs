//! Workspace onboarding and feature bundles.
//!
//! - [`OnboardingDialog`]: shown once to the owner (or an admin) of a workspace
//!   that has not picked its features yet: "Who is this for?", then the
//!   bundles to turn on.
//! - [`FeaturesTab`]: Settings → Features, the same choice later on.
//! - [`BundleGate`] / [`has_bundle`]: hide UI that belongs to a bundle that is
//!   off. Hidden features keep their data; the API stays available.
//!
//! The choice lives in `GlobalState::features` (loaded with the shell).

use leptos::prelude::*;
use planio_core::models::features::{Bundle, Preset, WorkspaceFeatures, normalize_keys};
use serde::Deserialize;
use serde_json::json;

use crate::{
    api::gql,
    components::ui::{
        Button, ButtonVariant, Checkbox, Dialog, DialogBody, DialogFooter, DialogHeader,
        DialogTitle, Palette, use_toasts,
    },
    features::settings::widgets::Section,
    state::global::GlobalState,
};

pub const WORKSPACE_FEATURES: &str = "query WorkspaceFeatures($workspaceId: ID!) {
  workspaceFeatures(workspaceId: $workspaceId) { enabled onboarded canManage }
}
";

pub const SET_WORKSPACE_FEATURES: &str =
    "mutation SetWorkspaceFeatures($workspaceId: ID!, $enabled: [String!]!) {
  setWorkspaceFeatures(workspaceId: $workspaceId, enabled: $enabled) { enabled onboarded canManage }
}
";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFeaturesData {
    pub workspace_features: WorkspaceFeatures,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetData {
    set_workspace_features: WorkspaceFeatures,
}

/// Is `bundle` on in the current workspace? Tracked. `true` outside the app
/// shell (print pages, public forms), so nothing is hidden there by accident.
pub fn has_bundle(bundle: Bundle) -> bool {
    use_context::<GlobalState>().is_none_or(|g| g.features.with(|f| f.has(bundle)))
}

/// A task view route segment, or `"list"` when its bundle is off (default
/// views chosen before a bundle was turned off).
pub fn shown_view(view: &'static str) -> &'static str {
    match view {
        "calendar" if !has_bundle(Bundle::Views) => "list",
        "files" if !has_bundle(Bundle::FilesDocs) => "list",
        v => v,
    }
}

/// Renders its children only while `bundle` is on.
#[component]
pub fn BundleGate(bundle: Bundle, children: ChildrenFn) -> impl IntoView {
    let g = use_context::<GlobalState>();
    let on = move || g.is_none_or(|g| g.features.with(|f| f.has(bundle)));
    view! { <Show when=on>{children()}</Show> }
}

/// Save the workspace's bundles and update the shell in place.
async fn save(g: GlobalState, enabled: Vec<String>) -> Result<(), String> {
    let Some(workspace_id) = g.workspace_id() else {
        return Err("No workspace is open.".into());
    };
    let data = gql::<SetData>(
        SET_WORKSPACE_FEATURES,
        json!({ "workspaceId": workspace_id, "enabled": enabled }),
    )
    .await
    .map_err(|e| e.to_string())?;
    g.features.set(data.set_workspace_features);
    Ok(())
}

fn keys(bundles: &[Bundle]) -> Vec<String> {
    bundles.iter().map(|b| b.key().to_owned()).collect()
}

/// One checkbox row per bundle.
#[component]
fn BundlePicker(
    selected: RwSignal<Vec<String>>,
    #[prop(into)] disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <ul class="pl-bundles" role="list">
            {Bundle::ALL
                .into_iter()
                .map(|b| {
                    let checked = Signal::derive(move || selected.with(|s| s.iter().any(|k| k == b.key())));
                    let toggle = Callback::new(move |on: bool| {
                        selected.update(|s| {
                            s.retain(|k| k != b.key());
                            if on {
                                s.push(b.key().to_owned());
                            }
                            *s = normalize_keys(s);
                        })
                    });
                    view! {
                        <li class="pl-bundles__item" data-checked=move || checked.get().then_some("")>
                            <Checkbox checked=checked on_change=toggle disabled=disabled palette=Palette::Teal>
                                <span class="pl-bundles__text">
                                    <span class="pl-bundles__label">{b.label()}</span>
                                    <span class="pl-bundles__hint">{b.description()}</span>
                                </span>
                            </Checkbox>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// First-run setup for a workspace's owner. Mounted by the shell; opens by
/// itself while the workspace has not been onboarded and the viewer may
/// manage it.
#[component]
pub fn OnboardingDialog() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let open = RwSignal::new(g.features.with_untracked(|f| !f.onboarded && f.can_manage));
    let step = RwSignal::new(1u8);
    let preset = RwSignal::new(Preset::Team);
    let selected = RwSignal::new(keys(&Preset::Team.bundles()));
    let saving = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let pick = move |p: Preset| {
        preset.set(p);
        selected.set(keys(&p.bundles()));
        step.set(2);
    };
    let finish = move |_| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        error.set(None);
        let enabled = selected.get_untracked();
        leptos::task::spawn_local(async move {
            match save(g, enabled).await {
                Ok(()) => {
                    open.set(false);
                    // Reload so every page (tab lists included) shows the new set.
                    #[cfg(feature = "hydrate")]
                    if let Some(w) = web_sys::window() {
                        let _ = w.location().reload();
                    }
                }
                Err(e) => error.set(Some(e)),
            }
            saving.set(false);
        });
    };

    view! {
        <Dialog open=open size="md" centered=true keep_open_on_backdrop=true class="pl-onboarding">
            <DialogHeader>
                <p class="pl-onboarding__step">{move || format!("Step {} of 2", step.get())}</p>
                <DialogTitle>
                    {move || if step.get() == 1 { "Who is this workspace for?" } else { "Pick what you need" }}
                </DialogTitle>
            </DialogHeader>
            <DialogBody>
                <Show
                    when=move || step.get() == 1
                    fallback=move || view! {
                        <p class="pl-onboarding__lead">
                            "Lists, boards, My Tasks and Inbox are always on. Add only what helps; you can change this later."
                        </p>
                        <BundlePicker selected=selected disabled=Signal::derive(move || saving.get()) />
                        {move || error.get().map(|e| view! { <p class="pl-onboarding__error" role="alert">{e}</p> })}
                    }
                >
                    <p class="pl-onboarding__lead">"Planio shows only what you need. Pick a starting point."</p>
                    <div class="pl-onboarding__presets" role="list">
                        {Preset::ALL
                            .into_iter()
                            .map(|p| view! {
                                <button
                                    type="button"
                                    role="listitem"
                                    class="pl-onboarding__preset"
                                    data-selected=move || (preset.get() == p).then_some("")
                                    on:click=move |_| pick(p)
                                >
                                    <span class="pl-onboarding__preset-title">{p.label()}</span>
                                    <span class="pl-onboarding__preset-hint">{p.description()}</span>
                                </button>
                            })
                            .collect_view()}
                    </div>
                </Show>
            </DialogBody>
            <Show when=move || step.get() == 2>
                <DialogFooter>
                    <Button variant=ButtonVariant::Ghost on:click=move |_| step.set(1) disabled=Signal::derive(move || saving.get())>
                        "Back"
                    </Button>
                    <Button palette=Palette::Teal loading=Signal::derive(move || saving.get()) on:click=finish>
                        "Start using Planio"
                    </Button>
                </DialogFooter>
            </Show>
        </Dialog>
    }
}

/// Settings → Features.
#[component]
pub fn FeaturesTab() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let selected = RwSignal::new(g.features.with_untracked(|f| f.enabled.clone()));
    let can_manage = Signal::derive(move || g.features.with(|f| f.can_manage));
    let saving = RwSignal::new(false);
    let dirty = Signal::derive(move || {
        let saved = g.features.with(|f| normalize_keys(&f.enabled));
        selected.with(|s| normalize_keys(s)) != saved
    });
    let on_save = move |_| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        let enabled = selected.get_untracked();
        leptos::task::spawn_local(async move {
            match save(g, enabled).await {
                Ok(()) => {
                    toasts.success("Features saved", "");
                }
                Err(e) => {
                    toasts.error("Couldn't save features", e);
                }
            }
            saving.set(false);
        });
    };
    let description = move || {
        if can_manage.get() {
            "Choose what this workspace shows. Turning a feature off hides it; your data stays."
        } else {
            "What this workspace shows. Only workspace admins and owners can change it."
        }
    };
    view! {
        <Section title="Features" description=description()>
            <p class="pl-settings__hint">"Always on: Home, My Tasks, Inbox, search, and projects with List and Board."</p>
            <BundlePicker selected=selected disabled=Signal::derive(move || !can_manage.get() || saving.get()) />
            <Show when=move || can_manage.get()>
                <div class="pl-bundles__actions">
                    <Button
                        palette=Palette::Teal
                        disabled=Signal::derive(move || !dirty.get())
                        loading=Signal::derive(move || saving.get())
                        on:click=on_save
                    >
                        {move || if dirty.get() { "Save changes" } else { "Saved" }}
                    </Button>
                </div>
            </Show>
        </Section>
    }
}
