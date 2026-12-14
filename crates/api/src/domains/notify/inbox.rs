//! The Inbox: notifications, read / archived state, mutes and the live
//! `notificationEvents` subscription.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{
    events::EventBus,
    repo::notify::{self as repo, ListFilter, Notification as Row, mutes},
};
use serde::{Deserialize, Serialize};

use super::objects::{Notification, NotificationEvent};
use crate::{
    context::{CtxExt, GqlResult},
    subscription::{Scope, subscribe},
};

/// Bus topic of [`NotifyInboxSubscription::notification_events`] (scope: recipient id).
pub const TOPIC: &str = "notificationEvents";

/// What travels on the bus for [`TOPIC`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BusEvent {
    pub action: String,
    pub ids: Vec<String>,
    pub workspace_id: String,
    pub notification: Option<Row>,
}

/// Publish a change of `recipient`'s Inbox (skipped by the tab with `request_id`).
pub fn publish(bus: &EventBus, recipient: &str, request_id: &str, event: &BusEvent) {
    bus.emit(TOPIC, &event.workspace_id, request_id, recipient, event);
}

#[derive(InputObject)]
pub struct MarkNotificationsReadInput {
    pub workspace_id: ID,
    /// Omit to mark every entry of the workspace read ("Mark all as read").
    pub ids: Option<Vec<ID>>,
    /// `false` marks them unread (needs `ids`).
    #[graphql(default = true)]
    pub read: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ArchiveNotificationsInput {
    pub workspace_id: ID,
    /// Omit to archive every Inbox entry of the workspace ("Archive all").
    pub ids: Option<Vec<ID>>,
    /// `false` moves them back to the Inbox (needs `ids`).
    #[graphql(default = true)]
    pub archived: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetNotificationMuteInput {
    pub workspace_id: ID,
    /// A task or a project id.
    pub target_id: ID,
    pub muted: bool,
    pub request_id: String,
}

fn target(id: &str) -> mutes::Target<'_> {
    if id.starts_with(<planio_core::models::Project as planio_core::id::Prefixed>::PREFIX) {
        mutes::Target::Project(id)
    } else {
        mutes::Target::Task(id)
    }
}

#[derive(Default)]
pub struct NotifyInboxQuery;

#[Object]
impl NotifyInboxQuery {
    /// The viewer's notifications in a workspace, most recently updated first.
    /// Entries about tasks or projects the viewer can no longer see are left out.
    #[allow(clippy::too_many_arguments)]
    async fn notifications(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        #[graphql(default = false)] archived: bool,
        #[graphql(default = false)] unread_only: bool,
        kinds: Option<Vec<String>>,
        #[graphql(default = 200)] first: i32,
        #[graphql(desc = "Entries updated before this time (RFC 3339), for paging.")]
        before: Option<String>,
    ) -> async_graphql::Result<Vec<Notification>> {
        let viewer = ctx.viewer_id()?;
        let before = before
            .map(|b| chrono::DateTime::parse_from_rfc3339(&b).map(|t| t.to_utc()))
            .transpose()
            .map_err(|_| async_graphql::Error::new("before must be an RFC 3339 timestamp"))?;
        let rows = repo::list(
            ctx.db(),
            &viewer,
            &workspace_id,
            &ListFilter {
                archived,
                unread_only,
                kinds: kinds.unwrap_or_default(),
                limit: Some(first.into()),
                before,
            },
        )
        .await
        .gql()?;
        Ok(rows.into_iter().map(Notification).collect())
    }

    /// Unread Inbox entries: in a workspace, or in all of the viewer's workspaces.
    async fn notification_unread_count(
        &self,
        ctx: &Context<'_>,
        workspace_id: Option<ID>,
    ) -> async_graphql::Result<i32> {
        let viewer = ctx.viewer_id()?;
        let n = repo::unread_count(ctx.db(), &viewer, workspace_id.as_ref().map(|w| w.as_str()))
            .await
            .gql()?;
        Ok(n as i32)
    }

    /// Whether the viewer muted this task or project (`direct`), or a task is
    /// muted through its project or parent (`direct: false`, the default).
    async fn notification_muted(
        &self,
        ctx: &Context<'_>,
        target_id: ID,
        #[graphql(default = false)] direct: bool,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        let t = target(&target_id);
        let muted = match (t, direct) {
            (mutes::Target::Task(id), false) => mutes::task_muted(ctx.db(), &viewer, id).await,
            _ => mutes::is_muted(ctx.db(), &viewer, &target_id).await,
        }
        .gql()?;
        Ok(muted)
    }

    /// Task and project ids the viewer muted.
    async fn muted_notification_targets(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        Ok(mutes::muted_ids(ctx.db(), &viewer)
            .await
            .gql()?
            .into_iter()
            .map(ID)
            .collect())
    }
}

#[derive(Default)]
pub struct NotifyInboxMutation;

#[Object]
impl NotifyInboxMutation {
    /// Mark entries read or unread (or all read). Returns the ids changed; the
    /// viewer's other tabs get `notificationEvents`.
    async fn mark_notifications_read(
        &self,
        ctx: &Context<'_>,
        input: MarkNotificationsReadInput,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        if input.ids.is_none() && !input.read {
            return Err(async_graphql::Error::new(
                "marking everything unread needs ids",
            ));
        }
        let ids: Option<Vec<String>> = input.ids.map(|v| v.into_iter().map(|i| i.0).collect());
        let done = repo::set_read(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            ids.as_deref(),
            input.read,
        )
        .await
        .gql()?;
        if !done.is_empty() {
            publish(
                ctx.bus(),
                &viewer,
                &input.request_id,
                &BusEvent {
                    action: if input.read { "read" } else { "unread" }.into(),
                    ids: done.clone(),
                    workspace_id: input.workspace_id.0.clone(),
                    notification: None,
                },
            );
        }
        Ok(done.into_iter().map(ID).collect())
    }

    /// Archive entries (or all of the Inbox), or move them back. Archived
    /// entries are also marked read. Returns the ids changed.
    async fn archive_notifications(
        &self,
        ctx: &Context<'_>,
        input: ArchiveNotificationsInput,
    ) -> async_graphql::Result<Vec<ID>> {
        let viewer = ctx.viewer_id()?;
        if input.ids.is_none() && !input.archived {
            return Err(async_graphql::Error::new("unarchiving needs ids"));
        }
        let ids: Option<Vec<String>> = input.ids.map(|v| v.into_iter().map(|i| i.0).collect());
        let done = repo::set_archived(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            ids.as_deref(),
            input.archived,
        )
        .await
        .gql()?;
        if !done.is_empty() {
            publish(
                ctx.bus(),
                &viewer,
                &input.request_id,
                &BusEvent {
                    action: if input.archived {
                        "archive"
                    } else {
                        "unarchive"
                    }
                    .into(),
                    ids: done.clone(),
                    workspace_id: input.workspace_id.0.clone(),
                    notification: None,
                },
            );
        }
        Ok(done.into_iter().map(ID).collect())
    }

    /// Mute or unmute notifications about a task (and its subtasks) or a
    /// project (and its tasks). Returns whether it is muted now.
    async fn set_notification_mute(
        &self,
        ctx: &Context<'_>,
        input: SetNotificationMuteInput,
    ) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        mutes::set(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            target(&input.target_id),
            input.muted,
        )
        .await
        .gql()
    }
}

#[derive(Default)]
pub struct NotifyInboxSubscription;

#[Subscription]
impl NotifyInboxSubscription {
    /// Live changes of the viewer's Inbox in a workspace: new and coalesced
    /// entries (as they are created by anyone's change or a scheduled job),
    /// deletions, and read / archive changes made in the viewer's other tabs.
    async fn notification_events(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = NotificationEvent> + use<>> {
        let viewer = ctx.viewer_id()?;
        let db = ctx.db().clone();
        let ws = workspace_id.0;
        Ok(
            subscribe::<BusEvent>(ctx.bus(), TOPIC, Scope::Key(&viewer), request_id).filter_map(
                move |e| {
                    let db = db.clone();
                    let viewer = viewer.clone();
                    let ws = ws.clone();
                    async move {
                        if e.workspace_id != ws {
                            return None;
                        }
                        // Re-check visibility for the subscriber (it may have
                        // changed since the entry was created).
                        let notification = match &e.notification {
                            Some(n) => match repo::get(&db, &viewer, &n.id).await {
                                Ok(Some(n)) => Some(n),
                                _ => return None,
                            },
                            None => None,
                        };
                        Some(NotificationEvent {
                            action: e.action,
                            ids: e.ids,
                            notification,
                            viewer,
                            workspace_id: ws,
                        })
                    }
                },
            ),
        )
    }
}
