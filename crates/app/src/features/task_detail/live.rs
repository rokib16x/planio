//! Live updates for the open task (the task-related subscriptions), written into
//! the shared stores. The
//! server skips this tab's own events (`requestId`), so handlers simply upsert.

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{
    data::{
        Cmd, DeletedTaskResp, IdOnly, ProjectTaskResp, TaskCollaboratorResp, TaskFileResp,
        TaskResp, TaskTagResp, TeammateTaskResp, put_collaborator, put_file, put_project_task,
        put_task, put_task_tag, put_teammate_task,
    },
    graphql as gq,
};
use crate::{
    realtime::use_subscription,
    state::entities::{TaskFeed, TaskFeedLike, TaskLike},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUpdated {
    task_updated: TaskResp,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct DeletedPayload {
    teammate_task: Option<IdOnly>,
    project_tasks: Vec<IdOnly>,
    deleted_task: Option<DeletedTaskResp>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDeleted {
    task_deleted: DeletedPayload,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct UndeletedPayload {
    teammate_task: Option<TeammateTaskResp>,
    project_tasks: Vec<ProjectTaskResp>,
    deleted_task: Option<IdOnly>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUndeleted {
    task_undeleted: UndeletedPayload,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedPayload {
    teammate_task: Option<TeammateTaskResp>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskAssigned {
    task_assigned: AssignedPayload,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct UnassignedPayload {
    task: Option<IdOnly>,
    teammate_task_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUnassigned {
    task_unassigned: UnassignedPayload,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedCreated {
    task_feed_created: TaskFeed,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedUpdated {
    task_feed_updated: TaskFeed,
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct FeedDeletedPayload {
    task_feed: TaskFeed,
    task_files: Vec<TaskFileResp>,
    task_feed_likes: Vec<TaskFeedLike>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedDeleted {
    task_feed_deleted: FeedDeletedPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedLikeCreated {
    task_feed_like_created: TaskFeedLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedLikeDeleted {
    task_feed_like_deleted: TaskFeedLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LikeCreated {
    task_like_created: TaskLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LikeDeleted {
    task_like_deleted: TaskLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagCreated {
    task_tag_created: TaskTagResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TagDeleted {
    task_tag_deleted: IdOnly,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollaboratorCreated {
    task_collaborator_created: TaskCollaboratorResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollaboratorDeleted {
    task_collaborator_deleted: IdOnly,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskCreated {
    project_task_created_by_task_id: ProjectTaskResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskUpdated {
    project_task_updated: ProjectTaskResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectTaskDeleted {
    project_task_deleted: IdOnly,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileUpdated {
    task_file_updated: TaskFileResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileCreated {
    task_file_created: TaskFileResp,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileDeleted {
    task_file_deleted: IdOnly,
}

/// Subscribe while the task detail is mounted (per-file subscriptions: [`FileSubscriptions`]).
pub fn use_task_detail_subscriptions(cmd: Cmd) {
    let e = cmd.e;
    let g = cmd.g;
    let rid = cmd.rid();
    let vars = {
        let rid = rid.clone();
        move || {
            g.workspace_id()
                .map(|w| json!({ "workspaceId": w, "requestId": rid.clone() }))
        }
    };

    use_subscription::<TaskUpdated, _, _>(gq::TASK_UPDATED, vars.clone(), move |d| {
        let mut t = d.task_updated;
        // Don't autofocus inputs for tasks received live.
        t.task.is_new = false;
        untrack(|| put_task(&e, &g, &t, false));
    });
    use_subscription::<TaskDeleted, _, _>(gq::TASK_DELETED, vars.clone(), move |d| {
        let p = d.task_deleted;
        untrack(|| {
            if let Some(tt) = p.teammate_task {
                e.teammate_tasks.remove(&tt.id);
            }
            for pt in p.project_tasks {
                e.project_tasks.remove(&pt.id);
            }
            if let Some(dt) = p.deleted_task {
                e.deleted_tasks.upsert(dt.deleted_task);
            }
        });
    });
    use_subscription::<TaskUndeleted, _, _>(gq::TASK_UNDELETED, vars.clone(), move |d| {
        let p = d.task_undeleted;
        untrack(|| {
            if let Some(tt) = &p.teammate_task {
                put_teammate_task(&e, &g, tt);
            }
            for pt in &p.project_tasks {
                put_project_task(&e, &g, pt);
            }
            if let Some(dt) = p.deleted_task {
                e.deleted_tasks.remove(&dt.id);
            }
        });
    });
    use_subscription::<TaskAssigned, _, _>(gq::TASK_ASSIGNED, vars.clone(), move |d| {
        if let Some(mut tt) = d.task_assigned.teammate_task {
            if let Some(t) = tt.task.as_mut() {
                t.task.is_new = false;
            }
            untrack(|| put_teammate_task(&e, &g, &tt));
        }
    });
    use_subscription::<TaskUnassigned, _, _>(gq::TASK_UNASSIGNED, vars.clone(), move |d| {
        let p = d.task_unassigned;
        untrack(|| {
            if let Some(t) = p.task {
                e.tasks.update(&t.id, |t| t.assignee_id = String::new());
            }
            if !p.teammate_task_id.is_empty() {
                e.teammate_tasks.remove(&p.teammate_task_id);
            }
        });
    });

    use_subscription::<FeedCreated, _, _>(gq::TASK_FEED_CREATED, vars.clone(), move |d| {
        untrack(|| e.task_feeds.upsert(d.task_feed_created));
    });
    use_subscription::<FeedUpdated, _, _>(gq::TASK_FEED_UPDATED, vars.clone(), move |d| {
        untrack(|| e.task_feeds.upsert(d.task_feed_updated));
    });
    // Attachments (uploads, createTaskFile, Undo) and file deletes.
    use_subscription::<FileCreated, _, _>(gq::TASK_FILE_CREATED, vars.clone(), move |d| {
        untrack(|| put_file(&e, &d.task_file_created));
    });
    use_subscription::<FileDeleted, _, _>(gq::TASK_FILE_DELETED, vars.clone(), move |d| {
        untrack(|| e.task_files.remove(&d.task_file_deleted.id));
    });
    use_subscription::<FeedDeleted, _, _>(gq::TASK_FEED_DELETED, vars.clone(), move |d| {
        let p = d.task_feed_deleted;
        untrack(|| {
            e.task_feeds.remove(&p.task_feed.id);
            for f in &p.task_files {
                e.task_files.remove(&f.file.id);
            }
            for l in &p.task_feed_likes {
                e.task_feed_likes.remove(&l.id);
            }
        });
    });
    use_subscription::<FeedLikeCreated, _, _>(gq::TASK_FEED_LIKE_CREATED, vars.clone(), move |d| {
        untrack(|| e.task_feed_likes.upsert(d.task_feed_like_created));
    });
    use_subscription::<FeedLikeDeleted, _, _>(gq::TASK_FEED_LIKE_DELETED, vars.clone(), move |d| {
        untrack(|| e.task_feed_likes.remove(&d.task_feed_like_deleted.id));
    });
    use_subscription::<LikeCreated, _, _>(gq::TASK_LIKE_CREATED, vars.clone(), move |d| {
        untrack(|| e.task_likes.upsert(d.task_like_created));
    });
    use_subscription::<LikeDeleted, _, _>(gq::TASK_LIKE_DELETED, vars.clone(), move |d| {
        untrack(|| e.task_likes.remove(&d.task_like_deleted.id));
    });
    use_subscription::<TagCreated, _, _>(gq::TASK_TAG_CREATED, vars.clone(), move |d| {
        untrack(|| {
            put_task_tag(
                &e,
                &d.task_tag_created,
                &g.workspace_id().unwrap_or_default(),
            )
        });
    });
    use_subscription::<TagDeleted, _, _>(gq::TASK_TAG_DELETED, vars.clone(), move |d| {
        untrack(|| e.task_tags.remove(&d.task_tag_deleted.id));
    });
    use_subscription::<CollaboratorCreated, _, _>(
        gq::TASK_COLLABORATOR_CREATED,
        vars.clone(),
        move |d| {
            untrack(|| put_collaborator(&e, &d.task_collaborator_created));
        },
    );
    use_subscription::<CollaboratorDeleted, _, _>(
        gq::TASK_COLLABORATOR_DELETED,
        vars.clone(),
        move |d| {
            untrack(|| e.task_collaborators.remove(&d.task_collaborator_deleted.id));
        },
    );
    use_subscription::<ProjectTaskCreated, _, _>(
        gq::PROJECT_TASK_CREATED_BY_TASK_ID,
        vars.clone(),
        move |d| {
            untrack(|| put_project_task(&e, &g, &d.project_task_created_by_task_id));
        },
    );
    use_subscription::<ProjectTaskUpdated, _, _>(
        gq::PROJECT_TASK_UPDATED,
        vars.clone(),
        move |d| {
            untrack(|| put_project_task(&e, &g, &d.project_task_updated));
        },
    );
    use_subscription::<ProjectTaskDeleted, _, _>(gq::PROJECT_TASK_DELETED, vars, move |d| {
        untrack(|| e.project_tasks.remove(&d.project_task_deleted.id));
    });
}

/// Mounts the per-file subscriptions (they live as long as this component).
#[component]
pub fn FileSubscriptions(task_id: Signal<String>) -> impl IntoView {
    let cmd = expect_context::<Cmd>();
    let e = cmd.e;
    let rid = cmd.rid();
    let file_ids = Memo::new(move |_| {
        let id = task_id.get();
        let mut ids: Vec<String> = e
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_id == id && !super::data::is_temp(&f.id))
            .map(|f| f.id)
            .collect();
        ids.sort();
        ids
    });
    view! {
        <For each=move || file_ids.get() key=|id| id.clone() let:id>
            {
                let rid = rid.clone();
                use_subscription::<FileUpdated, _, _>(
                    gq::TASK_FILE_UPDATED,
                    move || Some(json!({ "id": id.clone(), "requestId": rid.clone() })),
                    move |d| untrack(|| put_file(&e, &d.task_file_updated)),
                );
            }
        </For>
    }
}
