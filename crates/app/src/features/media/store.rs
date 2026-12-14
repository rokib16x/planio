//! Client state for media: the workspace's icon, project covers, board card
//! covers, link attachments and the configured cloud pickers. Provided once by
//! the app shell ([`provide_media`]); [`MediaSync`] loads it for the current
//! workspace and keeps it live (`workspaceMediaUpdated`, `taskLinkCreated`,
//! `taskLinkDeleted`).

use std::collections::HashMap;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    realtime::{request_id, use_subscription},
    state::{EntityStore, HasId, global::GlobalState},
};

/// `TaskLink`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskLink {
    pub id: String,
    pub task_id: String,
    pub workspace_id: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub site_name: String,
    /// `LINK` | `DROPBOX` | `GOOGLE_DRIVE` | `BOX` | `ONEDRIVE`.
    pub provider: String,
    pub image_src: Option<String>,
    pub favicon_src: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

impl HasId for TaskLink {
    fn id(&self) -> &str {
        &self.id
    }
}

/// True for ids of link attachments (`0ML…`), e.g. in the file viewer's list.
pub fn is_link_id(id: &str) -> bool {
    id.starts_with("0ML")
}

/// `AttachmentProvider`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AttachmentProvider {
    pub id: String,
    pub name: String,
    pub configured: bool,
    pub client_id: Option<String>,
    pub api_key: Option<String>,
    pub app_id: Option<String>,
    pub endpoint_hint: Option<String>,
    pub hint: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Cover {
    pub project_id: String,
    pub task_id: String,
    pub src: String,
}

/// `WorkspaceMedia`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceMedia {
    pub workspace_id: String,
    pub icon_src: Option<String>,
    pub project_covers: Vec<Cover>,
    pub task_covers: Vec<Cover>,
}

pub const TASK_LINK_FIELDS: &str = "id taskId workspaceId url title description siteName provider imageSrc faviconSrc createdBy createdAt updatedAt";
const MEDIA_FIELDS: &str =
    "workspaceId iconSrc projectCovers { projectId src } taskCovers { taskId src }";

pub fn workspace_media_query() -> String {
    format!(
        "query WorkspaceMedia($workspaceId: ID!) {{ workspaceMedia(workspaceId: $workspaceId) {{ {MEDIA_FIELDS} }} }}"
    )
}
pub fn set_workspace_icon_mutation() -> String {
    format!(
        "mutation SetWorkspaceIcon($input: SetWorkspaceIconInput!) {{ setWorkspaceIcon(input: $input) {{ {MEDIA_FIELDS} }} }}"
    )
}
pub fn set_project_cover_mutation() -> String {
    format!(
        "mutation SetProjectCover($input: SetProjectCoverInput!) {{ setProjectCover(input: $input) {{ {MEDIA_FIELDS} }} }}"
    )
}
pub fn set_task_cover_mutation() -> String {
    format!(
        "mutation SetTaskCover($input: SetTaskCoverInput!) {{ setTaskCover(input: $input) {{ {MEDIA_FIELDS} }} }}"
    )
}
const MEDIA_UPDATED: &str = "subscription WorkspaceMediaUpdated($workspaceId: ID!, $requestId: String!) { workspaceMediaUpdated(workspaceId: $workspaceId, requestId: $requestId) { workspaceId iconSrc projectCovers { projectId src } taskCovers { taskId src } } }";
const LINK_CREATED: &str = "subscription TaskLinkCreated($workspaceId: ID!, $requestId: String!) { taskLinkCreated(workspaceId: $workspaceId, requestId: $requestId) { id taskId workspaceId url title description siteName provider imageSrc faviconSrc createdBy createdAt updatedAt } }";
const LINK_DELETED: &str = "subscription TaskLinkDeleted($workspaceId: ID!, $requestId: String!) { taskLinkDeleted(workspaceId: $workspaceId, requestId: $requestId) { id } }";
const PROVIDERS: &str = "query AttachmentProviders { attachmentProviders { id name configured clientId apiKey appId endpointHint hint } }";

/// Media state. `Copy`.
#[derive(Clone, Copy)]
pub struct MediaState {
    pub workspace_icons: RwSignal<HashMap<String, String>>,
    pub project_covers: RwSignal<HashMap<String, String>>,
    pub task_covers: RwSignal<HashMap<String, String>>,
    pub links: EntityStore<TaskLink>,
    /// `None` until loaded (see [`MediaState::load_providers`]).
    pub providers: RwSignal<Option<Vec<AttachmentProvider>>>,
}

impl MediaState {
    fn new() -> Self {
        Self {
            workspace_icons: RwSignal::new(HashMap::new()),
            project_covers: RwSignal::new(HashMap::new()),
            task_covers: RwSignal::new(HashMap::new()),
            links: EntityStore::new(),
            providers: RwSignal::new(None),
        }
    }

    pub fn workspace_icon(&self, workspace_id: &str) -> Option<String> {
        self.workspace_icons.with(|m| m.get(workspace_id).cloned())
    }

    pub fn project_cover(&self, project_id: &str) -> Option<String> {
        self.project_covers.with(|m| m.get(project_id).cloned())
    }

    pub fn task_cover(&self, task_id: &str) -> Option<String> {
        self.task_covers.with(|m| m.get(task_id).cloned())
    }

    /// Apply a `WorkspaceMedia` result.
    pub fn apply(&self, m: WorkspaceMedia) {
        let ws = m.workspace_id.clone();
        self.workspace_icons.update(|i| match m.icon_src {
            Some(s) => {
                i.insert(ws.clone(), s);
            }
            None => {
                i.remove(&ws);
            }
        });
        self.project_covers.set(
            m.project_covers
                .into_iter()
                .map(|c| (c.project_id, c.src))
                .collect(),
        );
        self.task_covers.set(
            m.task_covers
                .into_iter()
                .map(|c| (c.task_id, c.src))
                .collect(),
        );
    }

    /// Links of a task (tracked).
    pub fn task_links(&self, task_id: &str) -> Vec<TaskLink> {
        let mut v: Vec<TaskLink> = self
            .links
            .all()
            .into_iter()
            .filter(|l| l.task_id == task_id)
            .collect();
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        v
    }

    /// Load the configured cloud pickers once.
    pub fn load_providers(&self) {
        if self.providers.get_untracked().is_some() {
            return;
        }
        self.providers.set(Some(Vec::new()));
        #[cfg(feature = "hydrate")]
        {
            let providers = self.providers;
            leptos::task::spawn_local(async move {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct D {
                    attachment_providers: Vec<AttachmentProvider>,
                }
                if let Ok(d) = crate::api::gql::<D>(PROVIDERS, json!({})).await {
                    for p in d.attachment_providers.iter().filter(|p| p.configured) {
                        super::js::pl_media_preload(
                            &p.id,
                            p.client_id.as_deref().unwrap_or_default(),
                        );
                    }
                    providers.try_set(Some(d.attachment_providers));
                }
            });
        }
    }

    /// A provider's config (tracked).
    pub fn provider(&self, id: &str) -> Option<AttachmentProvider> {
        self.providers.with(|p| {
            p.as_ref()
                .and_then(|v| v.iter().find(|p| p.id == id).cloned())
        })
    }
}

/// Provide the media state (app shell).
pub fn provide_media() -> MediaState {
    let m = MediaState::new();
    provide_context(m);
    m
}

/// The media state, if provided.
pub fn use_media() -> Option<MediaState> {
    use_context::<MediaState>()
}

/// Load the current workspace's media and keep it and the link store live.
#[component]
pub fn MediaSync() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let Some(m) = use_media() else {
        return;
    };
    let ws = Memo::new(move |_| g.workspace_id());
    #[cfg(feature = "hydrate")]
    Effect::new(move |_| {
        let Some(id) = ws.get() else { return };
        leptos::task::spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                workspace_media: WorkspaceMedia,
            }
            if let Ok(d) =
                crate::api::gql::<D>(&workspace_media_query(), json!({ "workspaceId": id })).await
            {
                m.apply(d.workspace_media);
            }
        });
    });
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Updated {
        workspace_media_updated: WorkspaceMedia,
    }
    use_subscription::<Updated, _, _>(
        MEDIA_UPDATED,
        move || {
            ws.get()
                .map(|w| json!({ "workspaceId": w, "requestId": request_id() }))
        },
        move |d| m.apply(d.workspace_media_updated),
    );
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Created {
        task_link_created: TaskLink,
    }
    use_subscription::<Created, _, _>(
        LINK_CREATED,
        move || {
            ws.get()
                .map(|w| json!({ "workspaceId": w, "requestId": request_id() }))
        },
        move |d| m.links.upsert(d.task_link_created),
    );
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Deleted {
        task_link_deleted: IdOnly,
    }
    #[derive(Deserialize)]
    struct IdOnly {
        id: String,
    }
    use_subscription::<Deleted, _, _>(
        LINK_DELETED,
        move || {
            ws.get()
                .map(|w| json!({ "workspaceId": w, "requestId": request_id() }))
        },
        move |d| m.links.remove(&d.task_link_deleted.id),
    );
}

/// URL of a stored image's thumbnail (`?w=`; the server picks the smallest
/// generated size at least that large). Other URLs are returned unchanged.
pub fn thumb(src: &str, size: u32) -> String {
    if src.starts_with("/uploads/") && !src.contains('?') {
        format!("{src}?w={size}")
    } else {
        src.to_owned()
    }
}

/// The URL that downloads a stored file (forces `attachment` for images too).
pub fn download_url(src: &str) -> String {
    if src.starts_with("/uploads/") && !src.contains('?') {
        format!("{src}?download=1")
    } else {
        src.to_owned()
    }
}
