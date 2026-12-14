//! App-wide stores loaded by the shell: me, workspace, projects, project
//! colors/icons, favorites, teammates.
//!
//! The API here is shared with other feature areas: only add to it.

use futures::join;
use leptos::prelude::*;
use planio_core::models::{Teammate, Workspace};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{EntityStore, HasId, optimistic};
use crate::{
    api::{ApiError, Connection, gql},
    components::ui::IconName,
    features::{
        me::graphql as me_gql, project::graphql as project_gql, workspace as workspace_gql,
    },
    graphql,
    realtime::request_id,
};

/// `ProjectFragment` (only the fields the app reads; unknown fields are ignored).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub project_base_color_id: String,
    pub project_light_color_id: String,
    pub project_icon_id: String,
    pub description: Value,
    pub description_title: String,
    pub due_date: Option<String>,
    /// Private to its members (planning).
    pub is_private: bool,
    /// Set when archived: the project leaves the sidebar and is read-only.
    pub archived_at: Option<String>,
    /// A template for new projects ("Use a template").
    pub is_template: bool,
    /// The tab the project opens on ("Save layout as default").
    pub default_view: Option<String>,
    pub created_by: String,
    pub project_teammates: Vec<ProjectTeammate>,
    pub created_at: String,
    pub updated_at: String,
}

/// `ProjectTeammateFragment` (with its embedded teammate).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectTeammate {
    pub id: String,
    pub is_owner: bool,
    pub role: String,
    pub project_id: String,
    pub teammate_id: String,
    pub teammate: Option<Person>,
    pub created_at: String,
    pub updated_at: String,
}

/// The display fields of a teammate (`TeammateFragment` without timestamps).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub image: String,
    pub email: String,
}

impl From<&Teammate> for Person {
    fn from(t: &Teammate) -> Self {
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            image: t.image.clone(),
            email: t.email.clone(),
        }
    }
}

/// `ColorFragment`; `color` is a Chakra token such as `"pink.400"`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Color {
    pub id: String,
    pub name: String,
    pub color: String,
}

/// `ProjectBaseColorFragment`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectBaseColor {
    pub id: String,
    pub color: Color,
}

/// `ProjectLightColorFragment`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectLightColor {
    pub id: String,
    pub color: Color,
}

/// `IconFragment`: `icon` is the icon key (`"moon"`, `"barChart"`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IconRow {
    pub id: String,
    pub name: String,
    pub icon: String,
}

/// `ProjectIconFragment`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectIcon {
    pub id: String,
    pub icon: IconRow,
}

impl HasId for Project {
    fn id(&self) -> &str {
        &self.id
    }
}
impl HasId for ProjectBaseColor {
    fn id(&self) -> &str {
        &self.id
    }
}
impl HasId for ProjectLightColor {
    fn id(&self) -> &str {
        &self.id
    }
}
impl HasId for ProjectIcon {
    fn id(&self) -> &str {
        &self.id
    }
}
impl HasId for Teammate {
    fn id(&self) -> &str {
        &self.id
    }
}

/// Everything the shell needs, loaded once per page load (SSR → serialized to the client).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShellData {
    pub viewer_id: Option<String>,
    pub me: Option<Teammate>,
    pub workspace: Option<Workspace>,
    /// Every workspace the teammate belongs to (for the account menu's switcher).
    #[serde(default)]
    pub workspaces: Vec<Workspace>,
    pub projects: Vec<Project>,
    pub project_base_colors: Vec<ProjectBaseColor>,
    #[serde(default)]
    pub project_light_colors: Vec<ProjectLightColor>,
    #[serde(default)]
    pub project_icons: Vec<ProjectIcon>,
    pub favorite_project_ids: Vec<String>,
    pub favorite_workspace_ids: Vec<String>,
    pub teammates: Vec<Teammate>,
    /// The workspace's feature bundles (everything on if they failed to load).
    #[serde(default)]
    pub features: planio_core::models::features::WorkspaceFeatures,
    /// A query reported `UNAUTHENTICATED` (session expired).
    pub unauthenticated: bool,
    /// Queries that failed (logged; the shell renders with empty data instead).
    pub errors: Vec<String>,
}

#[derive(Deserialize)]
struct MeData {
    me: Option<Teammate>,
}
#[derive(Deserialize)]
struct TeammatesData {
    teammates: Connection<Teammate>,
}
#[derive(Deserialize)]
struct WorkspacesData {
    workspaces: Connection<Workspace>,
}
#[derive(Deserialize)]
struct ProjectsData {
    projects: Connection<Project>,
}
#[derive(Deserialize)]
struct BaseColorsData {
    #[serde(rename = "projectBaseColors")]
    project_base_colors: Connection<ProjectBaseColor>,
}
#[derive(Deserialize)]
struct LightColorsData {
    #[serde(rename = "projectLightColors")]
    project_light_colors: Connection<ProjectLightColor>,
}
#[derive(Deserialize)]
struct IconsData {
    #[serde(rename = "projectIcons")]
    project_icons: Connection<ProjectIcon>,
}
#[derive(Deserialize)]
struct FavoriteProjectIdsData {
    #[serde(rename = "favoriteProjectIds")]
    ids: Vec<String>,
}
#[derive(Deserialize)]
struct FavoriteWorkspaceIdsData {
    #[serde(rename = "favoriteWorkspaceIds")]
    ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceTeammate {
    teammate: Teammate,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceTeammatesData {
    workspace_teammates: Connection<WorkspaceTeammate>,
}

/// Cookie holding the workspace picked in the account menu (read during SSR so the
/// server renders that workspace; not HttpOnly, the browser writes it).
pub const WORKSPACE_COOKIE: &str = "planio_workspace";

/// The workspaces to show, best first: the one in the URL (`/workspaces/:id/…`),
/// then the [`WORKSPACE_COOKIE`]. Read once when the shell loads.
pub fn preferred_workspace_ids(pathname: &str) -> Vec<String> {
    let from_url = pathname
        .strip_prefix("/workspaces/")
        .and_then(|rest| rest.split('/').next())
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    from_url
        .into_iter()
        .chain(read_cookie(WORKSPACE_COOKIE))
        .collect()
}

/// A cookie of the current request (SSR) or of the document (browser).
pub fn read_cookie(name: &str) -> Option<String> {
    #[cfg(feature = "ssr")]
    let header: Option<String> = use_context::<axum::http::request::Parts>().and_then(|p| {
        p.headers
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    });
    #[cfg(all(feature = "hydrate", not(feature = "ssr")))]
    let header: Option<String> = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| js_sys::Reflect::get(&d, &"cookie".into()).ok())
        .and_then(|v| v.as_string());
    #[cfg(not(any(feature = "ssr", feature = "hydrate")))]
    let header: Option<String> = None;
    header?.split(';').find_map(|pair| {
        let (k, v) = pair.trim().split_once('=')?;
        (k == name && !v.is_empty()).then(|| v.to_owned())
    })
}

/// Remember the selected workspace (a year, `SameSite=Lax`). Browser only.
pub fn remember_workspace(workspace_id: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(d) = web_sys::window().and_then(|w| w.document()) {
        let valid = workspace_id.chars().all(|c| c.is_ascii_alphanumeric());
        if valid {
            let cookie = format!(
                "{WORKSPACE_COOKIE}={workspace_id}; Path=/; Max-Age=31536000; SameSite=Lax"
            );
            let _ = js_sys::Reflect::set(&d, &"cookie".into(), &cookie.into());
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = workspace_id;
}

/// Switch to another workspace: remember it and reload the app at `path` so the
/// shell (and the server render) loads that workspace's data.
pub fn switch_workspace(workspace_id: &str, path: &str) {
    remember_workspace(workspace_id);
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let _ = w.location().assign(path);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = path;
}

/// Run the shell queries. Each failure is recorded and replaced by empty data, so
/// the shell renders even while parts of the API are missing. The first of
/// `preferred_workspaces` (see [`preferred_workspace_ids`]) the teammate belongs to
/// is shown, else their first workspace.
pub async fn load_shell_data(
    viewer_id: Option<String>,
    preferred_workspaces: Vec<String>,
) -> ShellData {
    let mut data = ShellData {
        viewer_id: viewer_id.clone(),
        ..Default::default()
    };
    fn note(data: &mut ShellData, what: &str, e: ApiError) {
        if e.is_unauthenticated() {
            data.unauthenticated = true;
        }
        data.errors.push(format!("{what}: {e}"));
    }

    // me (falls back to the teammate row while `me` is not implemented)
    match gql::<MeData>(graphql::ME, json!({})).await {
        Ok(d) => data.me = d.me,
        Err(e) => {
            note(&mut data, "me", e);
            if let Some(id) = &viewer_id {
                match gql::<TeammatesData>(graphql::TEAMMATE_BY_ID, json!({ "id": id })).await {
                    Ok(d) => data.me = d.teammates.into_nodes().into_iter().next(),
                    Err(e) => note(&mut data, "teammate", e),
                }
            }
        }
    }
    let Some(teammate_id) = data.me.as_ref().map(|m| m.id.clone()).or(viewer_id) else {
        return data;
    };

    let (workspace, colors, light_colors, icons, favorites) = join!(
        gql::<WorkspacesData>(
            workspace_gql::MY_WORKSPACES,
            json!({ "teammateId": teammate_id })
        ),
        gql::<BaseColorsData>(graphql::PROJECT_BASE_COLORS, json!({})),
        gql::<LightColorsData>(project_gql::PROJECT_LIGHT_COLORS, json!({})),
        gql::<IconsData>(project_gql::PROJECT_ICONS, json!({})),
        gql::<FavoriteProjectIdsData>(
            graphql::FAVORITE_PROJECT_IDS,
            json!({ "teammateId": teammate_id })
        ),
    );
    match workspace {
        Ok(d) => {
            data.workspaces = d.workspaces.into_nodes();
            data.workspace = preferred_workspaces
                .iter()
                .find_map(|id| data.workspaces.iter().find(|w| w.id == *id).cloned())
                .or_else(|| data.workspaces.first().cloned());
        }
        Err(e) => note(&mut data, "workspace", e),
    }
    match colors {
        Ok(d) => data.project_base_colors = d.project_base_colors.into_nodes(),
        Err(e) => note(&mut data, "projectBaseColors", e),
    }
    match light_colors {
        Ok(d) => data.project_light_colors = d.project_light_colors.into_nodes(),
        Err(e) => note(&mut data, "projectLightColors", e),
    }
    match icons {
        Ok(d) => data.project_icons = d.project_icons.into_nodes(),
        Err(e) => note(&mut data, "projectIcons", e),
    }
    match favorites {
        Ok(d) => data.favorite_project_ids = d.ids,
        Err(e) => note(&mut data, "favoriteProjectIds", e),
    }

    if let Some(workspace_id) = data.workspace.as_ref().map(|w| w.id.clone()) {
        let (projects, fav_ws, teammates, features) = join!(
            gql::<ProjectsData>(
                graphql::PROJECTS,
                json!({ "where": { "workspaceID": workspace_id } })
            ),
            gql::<FavoriteWorkspaceIdsData>(
                graphql::FAVORITE_WORKSPACE_IDS,
                json!({ "teammateId": teammate_id, "workspaceId": workspace_id }),
            ),
            gql::<WorkspaceTeammatesData>(
                graphql::WORKSPACE_TEAMMATES,
                json!({ "where": { "workspaceID": workspace_id } }),
            ),
            gql::<crate::features::onboarding::WorkspaceFeaturesData>(
                crate::features::onboarding::WORKSPACE_FEATURES,
                json!({ "workspaceId": workspace_id }),
            ),
        );
        match features {
            Ok(d) => data.features = d.workspace_features,
            Err(e) => note(&mut data, "workspaceFeatures", e),
        }
        match projects {
            Ok(d) => data.projects = d.projects.into_nodes(),
            Err(e) => note(&mut data, "projects", e),
        }
        // Favorites of projects in other workspaces are not shown.
        let project_ids: Vec<String> = data.projects.iter().map(|p| p.id.clone()).collect();
        data.favorite_project_ids
            .retain(|id| project_ids.contains(id));
        match fav_ws {
            Ok(d) => data.favorite_workspace_ids = d.ids,
            Err(e) => note(&mut data, "favoriteWorkspaceIds", e),
        }
        match teammates {
            Ok(d) => {
                data.teammates = d
                    .workspace_teammates
                    .into_nodes()
                    .into_iter()
                    .map(|w| w.teammate)
                    .collect()
            }
            Err(e) => note(&mut data, "workspaceTeammates", e),
        }
    }
    data
}

/// The global stores (`Copy`; `expect_context::<GlobalState>()`).
#[derive(Clone, Copy)]
pub struct GlobalState {
    pub viewer_id: RwSignal<Option<String>>,
    pub me: RwSignal<Option<Teammate>>,
    pub workspace: RwSignal<Option<Workspace>>,
    /// Every workspace the teammate belongs to (the one shown is `workspace`).
    pub workspaces: RwSignal<Vec<Workspace>>,
    pub projects: EntityStore<Project>,
    pub project_base_colors: EntityStore<ProjectBaseColor>,
    pub favorite_project_ids: RwSignal<Vec<String>>,
    pub favorite_workspace_ids: RwSignal<Vec<String>>,
    pub teammates: EntityStore<Teammate>,
    pub project_light_colors: EntityStore<ProjectLightColor>,
    pub project_icons: EntityStore<ProjectIcon>,
    /// Feature bundles of the workspace (`features::onboarding`).
    pub features: RwSignal<planio_core::models::features::WorkspaceFeatures>,
}

impl GlobalState {
    pub fn new() -> Self {
        Self {
            viewer_id: RwSignal::new(None),
            me: RwSignal::new(None),
            workspace: RwSignal::new(None),
            workspaces: RwSignal::new(Vec::new()),
            projects: EntityStore::new(),
            project_base_colors: EntityStore::new(),
            favorite_project_ids: RwSignal::new(Vec::new()),
            favorite_workspace_ids: RwSignal::new(Vec::new()),
            teammates: EntityStore::new(),
            project_light_colors: EntityStore::new(),
            project_icons: EntityStore::new(),
            features: RwSignal::new(Default::default()),
        }
    }

    /// Fill the stores from a query result.
    pub fn seed(&self, data: ShellData) {
        self.viewer_id.set(data.viewer_id);
        self.me.set(data.me);
        self.workspace.set(data.workspace);
        self.workspaces.set(data.workspaces);
        self.projects.set_all(data.projects);
        self.project_base_colors.set_all(data.project_base_colors);
        self.project_light_colors.set_all(data.project_light_colors);
        self.project_icons.set_all(data.project_icons);
        self.favorite_project_ids.set(data.favorite_project_ids);
        self.favorite_workspace_ids.set(data.favorite_workspace_ids);
        self.teammates.set_all(data.teammates);
        self.features.set(data.features);
    }

    /// The signed-in teammate's id (from `me`, else the session). Tracked.
    pub fn me_id(&self) -> Option<String> {
        self.me
            .with(|m| m.as_ref().map(|m| m.id.clone()))
            .or_else(|| self.viewer_id.get())
    }

    pub fn workspace_id(&self) -> Option<String> {
        self.workspace.with(|w| w.as_ref().map(|w| w.id.clone()))
    }

    /// The workspace's name ("My Workspace" until loaded). Tracked.
    pub fn workspace_name(&self) -> String {
        self.workspace
            .with(|w| w.as_ref().map(|w| w.name.clone()))
            .unwrap_or_else(|| "My Workspace".into())
    }

    /// The project's base color token (`"pink.400"`), gray.400 when unknown. Tracked.
    pub fn project_color(&self, project_id: &str) -> String {
        let base = self
            .projects
            .with(project_id, |p| p.map(|p| p.project_base_color_id.clone()));
        base.map(|b| self.base_color(&b))
            .unwrap_or_else(|| "gray.400".into())
    }

    /// A base color's token, gray.400 when unknown. Tracked.
    pub fn base_color(&self, project_base_color_id: &str) -> String {
        self.project_base_colors
            .with(project_base_color_id, |c| c.map(|c| c.color.color.clone()))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "gray.400".into())
    }

    /// A light color's token, gray.200 when unknown. Tracked.
    pub fn light_color(&self, project_light_color_id: &str) -> String {
        self.project_light_colors
            .with(project_light_color_id, |c| c.map(|c| c.color.color.clone()))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "gray.200".into())
    }

    /// The light color of the same palette as a base color (`pink.400` → `pink.200`). Untracked.
    pub fn light_color_for_base(&self, project_base_color_id: &str) -> Option<String> {
        let base = self
            .project_base_colors
            .with_untracked_color(project_base_color_id)?;
        let palette = base.split('.').next().unwrap_or_default().to_owned();
        self.project_light_colors
            .all_untracked()
            .into_iter()
            .find(|l| l.color.color.split('.').next() == Some(palette.as_str()))
            .map(|l| l.id)
    }

    /// The icon of a project icon row (`IconName::ListUl` when unknown). Tracked.
    pub fn icon(&self, project_icon_id: &str) -> IconName {
        self.project_icons
            .with(project_icon_id, |i| {
                i.and_then(|i| IconName::from_key(&i.icon.icon))
            })
            .unwrap_or(IconName::ListUl)
    }

    /// The project's icon. Tracked.
    pub fn project_icon(&self, project_id: &str) -> IconName {
        let icon_id = self
            .projects
            .with(project_id, |p| p.map(|p| p.project_icon_id.clone()))
            .unwrap_or_default();
        self.icon(&icon_id)
    }

    /// Display fields of any teammate the app knows (workspace members, then project
    /// members). Tracked.
    pub fn person(&self, teammate_id: &str) -> Option<Person> {
        if teammate_id.is_empty() {
            return None;
        }
        if let Some(me) = self
            .me
            .with(|m| m.as_ref().filter(|m| m.id == teammate_id).map(Person::from))
        {
            return Some(me);
        }
        if let Some(t) = self.teammates.with(teammate_id, |t| t.map(Person::from)) {
            return Some(t);
        }
        self.projects.all().into_iter().find_map(|p| {
            p.project_teammates
                .into_iter()
                .find(|pt| pt.teammate_id == teammate_id)
                .and_then(|pt| pt.teammate)
        })
    }

    /// The project's members (`projectTeammates`). Tracked.
    pub fn project_teammates(&self, project_id: &str) -> Vec<ProjectTeammate> {
        self.projects
            .with(project_id, |p| p.map(|p| p.project_teammates.clone()))
            .unwrap_or_default()
    }

    /// Ids of the projects that are not archived (the sidebar's list). Tracked.
    pub fn active_project_ids(&self) -> Vec<String> {
        self.projects
            .all()
            .into_iter()
            .filter(|p| p.archived_at.is_none())
            .map(|p| p.id)
            .collect()
    }

    /// Whether the project is archived (read-only). Tracked.
    pub fn is_archived(&self, project_id: &str) -> bool {
        self.projects
            .with(project_id, |p| p.is_some_and(|p| p.archived_at.is_some()))
    }

    /// Teammate ids of the project's members. Tracked.
    pub fn project_teammate_ids(&self, project_id: &str) -> Vec<String> {
        self.project_teammates(project_id)
            .into_iter()
            .map(|pt| pt.teammate_id)
            .collect()
    }

    pub fn is_favorite_project(&self, project_id: &str) -> bool {
        self.favorite_project_ids
            .with(|ids| ids.iter().any(|i| i == project_id))
    }

    /// Whether the current workspace is a favorite. Tracked.
    pub fn is_favorite_workspace(&self) -> bool {
        let Some(id) = self.workspace_id() else {
            return false;
        };
        self.favorite_workspace_ids.with(|ids| ids.contains(&id))
    }

    /// Add/remove a favorite project, optimistically.
    pub fn toggle_favorite_project(&self, project_id: String) {
        let Some(teammate_id) = untrack(|| self.me_id()) else {
            return;
        };
        let adding = !untrack(|| self.is_favorite_project(&project_id));
        let (doc, pid) = if adding {
            (graphql::CREATE_FAVORITE_PROJECT, project_id.clone())
        } else {
            (graphql::DELETE_FAVORITE_PROJECT, project_id.clone())
        };
        let input = json!({ "input": { "projectId": pid, "teammateId": teammate_id, "requestId": request_id() } });
        optimistic(
            self.favorite_project_ids,
            move |ids| {
                if adding {
                    ids.push(project_id);
                } else {
                    ids.retain(|i| *i != project_id);
                }
            },
            async move { gql::<Value>(doc, input).await.map(|_| ()) },
            if adding {
                "Couldn't add to Favorites"
            } else {
                "Couldn't remove from Favorites"
            },
        );
    }

    /// Add/remove the workspace from favorites, optimistically.
    pub fn toggle_favorite_workspace(&self) {
        let (Some(teammate_id), Some(workspace_id)) =
            untrack(|| (self.me_id(), self.workspace_id()))
        else {
            return;
        };
        let adding = !untrack(|| self.is_favorite_workspace());
        let doc = if adding {
            me_gql::CREATE_FAVORITE_WORKSPACE
        } else {
            me_gql::DELETE_FAVORITE_WORKSPACE
        };
        let input = json!({ "input": {
            "workspaceId": workspace_id, "teammateId": teammate_id, "requestId": request_id()
        } });
        optimistic(
            self.favorite_workspace_ids,
            move |ids| {
                if adding {
                    ids.push(workspace_id);
                } else {
                    ids.retain(|i| *i != workspace_id);
                }
            },
            async move { gql::<Value>(doc, input).await.map(|_| ()) },
            if adding {
                "Couldn't add to Favorites"
            } else {
                "Couldn't remove from Favorites"
            },
        );
    }
}

impl Default for GlobalState {
    fn default() -> Self {
        Self::new()
    }
}

trait ColorLookup {
    fn with_untracked_color(&self, id: &str) -> Option<String>;
}

impl ColorLookup for EntityStore<ProjectBaseColor> {
    fn with_untracked_color(&self, id: &str) -> Option<String> {
        untrack(|| self.with(id, |c| c.map(|c| c.color.color.clone())))
    }
}

trait AllUntracked<T> {
    fn all_untracked(&self) -> Vec<T>;
}

impl<T: HasId + Clone + Send + Sync + 'static> AllUntracked<T> for EntityStore<T> {
    fn all_untracked(&self) -> Vec<T> {
        untrack(|| self.all())
    }
}
