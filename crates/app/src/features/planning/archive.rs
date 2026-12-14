//! `/archived_projects`: archived projects (open, unarchive) and the trash
//! (restore within 30 days).

use leptos::{prelude::*, task::spawn_local};
use leptos_meta::Title;
use serde_json::json;

use super::{
    api::{ProjectRow, query},
    graphql as q,
    project_actions::{restore, unarchive},
};
use crate::{
    api::handle_error,
    components::{
        layout::MainHeader,
        ui::{
            Button, ButtonSize, ButtonVariant, ColorBox, ColorBoxSize, Heading, HeadingSize, Icon,
            IconName, IconSize,
            dates::{format_created_at, tz_offset},
        },
    },
    state::global::GlobalState,
};

#[component]
pub fn ArchivedProjectsPage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let archived = RwSignal::new(Vec::<ProjectRow>::new());
    let trashed = RwSignal::new(Vec::<ProjectRow>::new());
    let loaded = RwSignal::new(false);
    let version = RwSignal::new(0u32);
    Effect::new(move |_| {
        version.track();
        let Some(ws) = g.workspace_id() else {
            return;
        };
        spawn_local(async move {
            let vars = json!({ "workspaceId": ws });
            let (a, t) = futures::join!(
                query::<Vec<ProjectRow>>(q::ARCHIVED_PROJECTS, "archivedProjects", vars.clone()),
                query::<Vec<ProjectRow>>(q::TRASHED_PROJECTS, "trashedProjects", vars),
            );
            match (a, t) {
                (Ok(a), Ok(t)) => {
                    archived.try_set(a);
                    trashed.try_set(t);
                }
                (Err(e), _) | (_, Err(e)) => {
                    let _ = handle_error(e);
                }
            }
            loaded.try_set(true);
        });
    });
    // Archive/unarchive from elsewhere changes the stores: reload.
    Effect::new(move |prev: Option<usize>| {
        let n = g.projects.len();
        if prev.is_some_and(|p| p != n) {
            version.update(|v| *v += 1);
        }
        n
    });
    let row = move |p: ProjectRow, trash: bool| {
        let id = p.id.clone();
        let color = g.base_color(&p.project_base_color_id);
        let when = if trash {
            format!(
                "Deleted {} · deleted for good {}",
                format_created_at(p.deleted_at.as_deref().unwrap_or_default(), tz_offset()),
                format_created_at(p.purge_at.as_deref().unwrap_or_default(), tz_offset())
            )
        } else {
            format!(
                "Archived {}",
                format_created_at(p.archived_at.as_deref().unwrap_or_default(), tz_offset())
            )
        };
        view! {
            <li class="pl-archive-row">
                <ColorBox color=color size=ColorBoxSize::Xs />
                <div class="pl-flex-col pl-flex-1" style="min-width:0">
                    {if trash {
                        view! { <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{p.name.clone()}</span> }.into_any()
                    } else {
                        view! { <a class="pl-text pl-text--sm pl-text--medium pl-truncate pl-text-link" href=format!("/projects/{}/overview", p.id)>{p.name.clone()}</a> }.into_any()
                    }}
                    <span class="pl-text pl-text--xs pl-plan-muted">{when}</span>
                </div>
                {p.is_private.then(|| view! { <Icon icon=IconName::LockAlt size=IconSize::Sm color="fg.muted" /> })}
                <Button
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Xs
                    on:click=move |_| {
                        let id = id.clone();
                        if trash {
                            trashed.update(|t| t.retain(|x| x.id != id));
                            restore(g, id);
                        } else {
                            archived.update(|t| t.retain(|x| x.id != id));
                            unarchive(g, id);
                        }
                    }
                >
                    {if trash { "Restore" } else { "Unarchive" }}
                </Button>
            </li>
        }
    };
    view! {
        <Title text="Archived & deleted projects | Planio" />
        <div class="pl-page" data-testid="ArchivedProjects">
            <MainHeader>
                <div class="pl-page-header">
                    <div class="pl-page-header__titles" style="padding:var(--spacing-4) var(--spacing-6)">
                        <Heading level=1 size=HeadingSize::Lg>"Archived & deleted projects"</Heading>
                    </div>
                </div>
            </MainHeader>
            <div class="pl-page__body pl-archive-page">
                <section aria-labelledby="pl-archived-heading">
                    <Heading level=2 size=HeadingSize::Md><span id="pl-archived-heading">"Archived"</span></Heading>
                    <p class="pl-text pl-text--sm pl-plan-muted">"Archived projects are read-only and hidden from the sidebar."</p>
                    {move || {
                        let list = archived.get();
                        if list.is_empty() {
                            view! { <p class="pl-text pl-text--sm pl-plan-muted">{move || if loaded.get() { "No archived projects." } else { "Loading…" }}</p> }.into_any()
                        } else {
                            view! { <ul class="pl-archive-list">{list.into_iter().map(|p| row(p, false)).collect_view()}</ul> }.into_any()
                        }
                    }}
                </section>
                <section aria-labelledby="pl-trash-heading">
                    <Heading level=2 size=HeadingSize::Md><span id="pl-trash-heading">"Recently deleted"</span></Heading>
                    <p class="pl-text pl-text--sm pl-plan-muted">"Deleted projects can be restored for 30 days, then they are deleted for good."</p>
                    {move || {
                        let list = trashed.get();
                        if list.is_empty() {
                            view! { <p class="pl-text pl-text--sm pl-plan-muted">{move || if loaded.get() { "The trash is empty." } else { "Loading…" }}</p> }.into_any()
                        } else {
                            view! { <ul class="pl-archive-list">{list.into_iter().map(|p| row(p, true)).collect_view()}</ul> }.into_any()
                        }
                    }}
                </section>
            </div>
        </div>
    }
}
