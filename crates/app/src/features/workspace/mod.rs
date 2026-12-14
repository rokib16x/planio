//! Workspace: the header and
//! the Overview tab (description, members, projects), `updateWorkspace`.

use leptos::prelude::*;
use serde_json::{Value, json};

use crate::{
    api::gql,
    components::{
        layout::use_modals,
        ui::{
            AvatarSize, Button, ButtonSize, ButtonVariant, Heading, HeadingSize, Icon, IconName,
            IconSize, Separator, Tab, TabList, Tabs, Tooltip, TooltipSize,
            description_field::DescriptionField,
        },
    },
    features::{
        project::{
            ProjectListItem, ProjectListItemNew, ProjectListMenu, ProjectListStatus,
            ProjectTileItem, ProjectTileItemNew, components::FavoriteStar,
        },
        teammate::{AvatarGroup, TeammateAvatar},
    },
    realtime::request_id,
    state::{global::GlobalState, optimistic},
};

/// The workspaces the signed-in teammate belongs to. A teammate can have several
/// workspaces: the shell shows the one in the URL (`/workspaces/:id`), else the one picked in
/// the account menu (cookie [`crate::state::global::WORKSPACE_COOKIE`]), else the first.
pub const MY_WORKSPACES: &str = "query MyWorkspaces($teammateId: ID!) {
  workspaces(where: { hasWorkspaceTeammatesWith: [{ teammateID: $teammateId }] }) {
    edges {
      node {
        ...WorkspaceFragment
      }
    }
  }
}
fragment WorkspaceFragment on Workspace {
  id
  name
  description
  createdBy
  createdAt
  updatedAt
}
";

/// The `UpdateWorkspace` mutation.
pub const UPDATE_WORKSPACE: &str = "mutation UpdateWorkspace($input: UpdateWorkspaceInput!) {
  updateWorkspace(input: $input) {
    ...WorkspaceFragment
  }
}
fragment WorkspaceFragment on Workspace {
  id
  name
  description
  createdBy
  createdAt
  updatedAt
}
";

/// `setWorkspace({ description })`, optimistic.
pub fn update_workspace_description(g: GlobalState, description: Value) {
    let Some(id) = leptos::prelude::untrack(|| g.workspace_id()) else {
        return;
    };
    let vars = json!({ "input": { "id": id, "description": description.clone(), "requestId": request_id() } });
    optimistic(
        g.workspace,
        move |w| {
            if let Some(w) = w {
                w.description = description;
            }
        },
        async move { gql::<Value>(UPDATE_WORKSPACE, vars).await.map(|_| ()) },
        "Couldn't update the workspace",
    );
}

/// The workspace page's tabs.
pub const WORKSPACE_TABS: [&str; 3] = ["overview", "messages", "calendar"];

/// The workspace page header.
#[component]
pub fn WorkspaceHeader() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let fav = Signal::derive(move || g.is_favorite_workspace());
    // Overview / Messages / Calendar (`/workspaces/:id/<tab>`; the latter two are `features::collab`).
    let location = leptos_router::hooks::use_location();
    let navigate = leptos_router::hooks::use_navigate();
    let active = Signal::derive(move || {
        crate::pages::active_tab(&location.pathname.get(), &WORKSPACE_TABS, "overview")
    });
    let on_tab = Callback::new(move |t: String| {
        let ws = g.workspace_id().unwrap_or_default();
        navigate(&format!("/workspaces/{ws}/{t}"), Default::default());
    });
    view! {
        <div class="pl-page-header">
            <Tabs value=active on_change=on_tab class="pl-page-header__titles">
                <div class="pl-page-header__col">
                    <div class="pl-page-header__title-row">
                        <crate::features::media::WorkspaceIcon
                            workspace_id=Signal::derive(move || g.workspace_id().unwrap_or_default())
                            size=28
                            class="pl-page-header__workspace-icon"
                        />
                        <Heading level=2 size=HeadingSize::Lg>
                            {move || g.workspace_name()}
                        </Heading>
                        <Tooltip
                            content="Starring adds favorites to your sidebar for easy access."
                            size=TooltipSize::Md
                            open_delay=500
                        >
                            <FavoriteStar
                                active=fav
                                on_toggle=Callback::new(move |_| g.toggle_favorite_workspace())
                                class="pl-header-icon-button pl-favorite-star--header"
                            />
                        </Tooltip>
                    </div>
                    <TabList class="pl-page-header__tabs">
                        <Tab value="overview">"Overview"</Tab>
                        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Team>
                            <Tab value="messages">"Messages"</Tab>
                        </crate::features::onboarding::BundleGate>
                        <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Views>
                            <Tab value="calendar">"Calendar"</Tab>
                        </crate::features::onboarding::BundleGate>
                    </TabList>
                </div>
            </Tabs>
            <div class="pl-flex pl-items-center">
                <AvatarGroup overlap=true>
                    {move || {
                        g.teammates
                            .ids()
                            .into_iter()
                            .take(3)
                            .map(|id| view! { <TeammateAvatar teammate_id=id size=AvatarSize::Xs show_profile=false /> })
                            .collect_view()
                    }}
                </AvatarGroup>
            </div>
            <div class="pl-flex pl-items-center" style="margin-left:var(--spacing-2)">
                <Tooltip content="Manage team members" open_delay=500>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Xs on:click=move |_| modals.invite.set(true)>
                        <Icon icon=IconName::UserPlus size=IconSize::Xs style="margin-top:1px" />
                        "Invite"
                    </Button>
                </Tooltip>
            </div>
            <div class="pl-flex" style="margin:var(--spacing-4) var(--spacing-3)">
                <Separator vertical=true />
            </div>
        </div>
    }
}

#[component]
fn SectionHeader(
    #[prop(into)] title: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="pl-section-header">
            <h3 class="pl-heading pl-heading--sm">{title}</h3>
            {children.map(|c| view! { <div class="pl-ml-auto pl-flex">{c()}</div> })}
        </div>
    }
}

/// The workspace Overview tab.
#[component]
pub fn WorkspaceOverview() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let status = RwSignal::new(ProjectListStatus::Tiles);
    let description = Signal::derive(move || {
        g.workspace
            .with(|w| w.as_ref().map(|w| w.description.clone()))
            .unwrap_or_default()
    });
    view! {
        <div class="pl-ws-overview">
            <div class="pl-ws-overview__left">
                <div class="pl-flex-col">
                    <SectionHeader title="Workspace icon" />
                    <crate::features::media::WorkspaceIconSetting />
                </div>
                <div class="pl-flex-col">
                    <SectionHeader title="Description" />
                    <DescriptionField
                        value=description
                        on_change=Callback::new(move |doc| update_workspace_description(g, doc))
                        placeholder="Write a workspace details..."
                        min_height=60
                        bordered=true
                        class="pl-ws-overview__description"
                    />
                </div>
                <div class="pl-flex-col pl-ws-overview__members">
                    <SectionHeader title="Members" />
                    <button type="button" class="pl-member-item pl-clickable-light" on:click=move |_| modals.invite.set(true)>
                        <TeammateAvatar teammate_id=String::new() size=AvatarSize::Sm />
                        <span class="pl-text pl-text--sm pl-text--medium" style="color:var(--fg-muted)">"Add member"</span>
                    </button>
                    <For each=move || g.teammates.all() key=|t| (t.id.clone(), t.name.clone(), t.email.clone(), t.image.clone()) let:t>
                        <div class="pl-member-item">
                            <TeammateAvatar teammate_id=t.id.clone() size=AvatarSize::Sm />
                            <div class="pl-flex-col pl-flex-1" style="min-width:1px">
                                <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{t.name.clone()}</span>
                                <span class="pl-text pl-text--xs pl-truncate" style="color:var(--fg-muted)">{t.email.clone()}</span>
                            </div>
                        </div>
                    </For>
                </div>
            </div>
            <div class="pl-ws-overview__right">
                <SectionHeader title="Projects">
                    <ProjectListMenu status=status />
                </SectionHeader>
                {move || {
                    if status.get() == ProjectListStatus::Tiles {
                        view! {
                            <div class="pl-project-tiles">
                                <ProjectTileItemNew />
                                <For each=move || g.projects.ids() key=|id| id.clone() let:id>
                                    <ProjectTileItem project_id=id />
                                </For>
                            </div>
                        }
                            .into_any()
                    } else {
                        view! {
                            <div class="pl-flex-col">
                                <ProjectListItemNew />
                                <For each=move || g.projects.ids() key=|id| id.clone() let:id>
                                    <ProjectListItem project_id=id />
                                </For>
                            </div>
                        }
                            .into_any()
                    }
                }}
            </div>
        </div>
    }
}
