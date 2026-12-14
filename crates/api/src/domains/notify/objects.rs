//! GraphQL types of the notify group.

use async_graphql::{Context, ID, Object, SimpleObject};
use planio_core::{
    models,
    repo::notify::{Notification as Row, history::HistoryEntry, reminders::Reminder},
};

use crate::{
    context::CtxExt,
    generated::{
        loaders::load_by_id,
        objects::{Project, Task, Teammate},
    },
    scalars::{Any, fmt_time},
};

/// A per-recipient Inbox entry.
pub struct Notification(pub Row);

#[Object]
impl Notification {
    async fn id(&self) -> ID {
        ID(self.0.id.clone())
    }
    async fn workspace_id(&self) -> ID {
        ID(self.0.workspace_id.clone())
    }
    /// `assigned`, `unassigned`, `mentioned`, `commented`, `liked`, `completed`,
    /// `due_date_changed`, `collaborator_added`, `project_added`,
    /// `invite_accepted`, `due_soon`, `overdue`, `status_update`, `task_added`
    /// or `reminder`.
    async fn kind(&self) -> &str {
        &self.0.kind
    }
    /// Preference category of the kind (a key of `InboxNotifications`).
    async fn category(&self) -> &str {
        planio_core::repo::notify::category(&self.0.kind)
    }
    /// Who did it last (null for scheduled entries: due dates, reminders).
    async fn actor_id(&self) -> Option<ID> {
        self.0.actor_id.clone().map(ID)
    }
    async fn actor(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Teammate>> {
        match &self.0.actor_id {
            Some(id) => Ok(load_by_id::<models::Teammate>(ctx, id).await?.map(Teammate)),
            None => Ok(None),
        }
    }
    /// Everyone coalesced into this entry, in order.
    async fn actor_ids(&self) -> Vec<ID> {
        models::notification::data_ids(&self.0.data, "actorIds")
            .into_iter()
            .map(ID)
            .collect()
    }
    async fn task_id(&self) -> Option<ID> {
        self.0.task_id.clone().map(ID)
    }
    /// The task, while the viewer may see it.
    async fn task(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Task>> {
        match &self.0.task_id {
            Some(id) => Ok(load_by_id::<models::Task>(ctx, id).await?.map(Task)),
            None => Ok(None),
        }
    }
    /// Tasks of a `task_added` entry (ids; hidden ones are left out by `tasks`).
    async fn task_ids(&self) -> Vec<ID> {
        models::notification::data_ids(&self.0.data, "taskIds")
            .into_iter()
            .map(ID)
            .collect()
    }
    /// The tasks of a `task_added` entry the viewer may see.
    async fn tasks(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<Task>> {
        let mut out = Vec::new();
        for id in models::notification::data_ids(&self.0.data, "taskIds") {
            if let Some(t) = load_by_id::<models::Task>(ctx, &id).await? {
                out.push(Task(t));
            }
        }
        Ok(out)
    }
    async fn project_id(&self) -> Option<ID> {
        self.0.project_id.clone().map(ID)
    }
    async fn project(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Project>> {
        match &self.0.project_id {
            Some(id) => Ok(load_by_id::<models::Project>(ctx, id).await?.map(Project)),
            None => Ok(None),
        }
    }
    /// The comment (last one for coalesced comments).
    async fn task_feed_id(&self) -> Option<ID> {
        self.0.task_feed_id.clone().map(ID)
    }
    /// The workspace message of a message mention.
    async fn message_id(&self) -> Option<ID> {
        self.0.message_id.clone().map(ID)
    }
    /// Details by kind: `excerpt`, `source` (`task` | `comment` | `message`),
    /// `target` (`task` | `comment`), `dueDate`/`dueTime`, `dueAt`, `status`,
    /// `title`, `note`, `remindAt`, `email`, `threadId`, `feedIds`.
    async fn data(&self) -> Any {
        Any(self.0.data.clone())
    }
    /// How many events were coalesced into this entry.
    async fn count(&self) -> i32 {
        self.0.event_count
    }
    async fn created_at(&self) -> String {
        fmt_time(&self.0.created_at)
    }
    async fn updated_at(&self) -> String {
        fmt_time(&self.0.updated_at)
    }
    async fn read_at(&self) -> Option<String> {
        self.0.read_at.as_ref().map(fmt_time)
    }
    async fn archived_at(&self) -> Option<String> {
        self.0.archived_at.as_ref().map(fmt_time)
    }
    async fn is_read(&self) -> bool {
        self.0.read_at.is_some()
    }
    async fn is_archived(&self) -> bool {
        self.0.archived_at.is_some()
    }
}

/// A live Inbox change for the viewer (`notificationEvents`).
pub struct NotificationEvent {
    /// `upsert` (new or coalesced entry), `delete`, `read`, `unread`,
    /// `archive` or `unarchive`.
    pub action: String,
    pub ids: Vec<String>,
    pub notification: Option<Row>,
    pub viewer: String,
    pub workspace_id: String,
}

#[Object]
impl NotificationEvent {
    async fn action(&self) -> &str {
        &self.action
    }
    async fn ids(&self) -> Vec<ID> {
        self.ids.iter().cloned().map(ID).collect()
    }
    /// The entry, for `upsert`.
    async fn notification(&self) -> Option<Notification> {
        self.notification.clone().map(Notification)
    }
    /// The viewer's unread count in the workspace after the change.
    async fn unread_count(&self, ctx: &Context<'_>) -> async_graphql::Result<i32> {
        let n = planio_core::repo::notify::unread_count(
            ctx.db(),
            &self.viewer,
            Some(&self.workspace_id),
        )
        .await
        .map_err(crate::context::gql_error)?;
        Ok(n as i32)
    }
}

/// A "Remind me" reminder (only its owner sees it).
#[derive(SimpleObject)]
pub struct TaskReminder {
    pub id: ID,
    pub task_id: ID,
    pub workspace_id: ID,
    pub remind_at: String,
    pub note: String,
    pub created_at: String,
}

impl From<Reminder> for TaskReminder {
    fn from(r: Reminder) -> Self {
        Self {
            id: ID(r.id),
            task_id: ID(r.task_id),
            workspace_id: ID(r.workspace_id),
            remind_at: fmt_time(&r.remind_at),
            note: r.note,
            created_at: fmt_time(&r.created_at),
        }
    }
}

/// One entry of a task's change history.
#[derive(SimpleObject)]
pub struct TaskHistoryEntry {
    pub id: ID,
    pub task_id: ID,
    /// Null for changes made by Planio itself (scheduled jobs).
    pub actor_id: Option<ID>,
    /// `created`, `name`, `description`, `assignee`, `dueDate`, `startDate`,
    /// `completed`, `priority`, `parent`, `kind`, `project`, `section`, `tag`,
    /// `deleted`, `restored`, or a field another area records.
    pub field: String,
    pub old_value: Option<Any>,
    pub new_value: Option<Any>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<HistoryEntry> for TaskHistoryEntry {
    fn from(h: HistoryEntry) -> Self {
        Self {
            id: ID(h.id),
            task_id: ID(h.task_id),
            actor_id: h.actor_id.map(ID),
            field: h.field,
            old_value: h.old_value.map(Any),
            new_value: h.new_value.map(Any),
            created_at: fmt_time(&h.created_at),
            updated_at: fmt_time(&h.updated_at),
        }
    }
}
