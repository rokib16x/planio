//! Live updates for the task views (the task/teammate-task/project-task/section
//! topics). Payloads go into
//! the shared stores; the server already skips this tab's own `requestId`.

use leptos::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{commands::StoreExt, graphql as q, model::*};
use crate::{
    realtime::{request_id, use_subscription},
    state::{
        entities::{EntityState, OrderKey, TaskLike},
        global::GlobalState,
    },
};

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUpdated {
    task_updated: TaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDeleted {
    task_deleted: TaskDeletedPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDeletedPayload {
    teammate_task: Option<Id>,
    #[serde(default)]
    project_tasks: Vec<Id>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUndeleted {
    task_undeleted: super::commands::UndeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskAssigned {
    task_assigned: TaskAssignedPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskAssignedPayload {
    teammate_task: Option<TeammateTaskRes>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUnassigned {
    task_unassigned: TaskUnassignedPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskUnassignedPayload {
    task: Option<Id>,
    teammate_task_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskTagCreated {
    task_tag_created: TaskTagRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskTagDeleted {
    task_tag_deleted: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskLikeCreated {
    task_like_created: TaskLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskLikeDeleted {
    task_like_deleted: TaskLike,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeammateTaskCreated {
    teammate_task_created: TeammateTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeammateTaskUpdated {
    teammate_task_updated: TeammateTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TeammateTaskDeleted {
    teammate_task_deleted: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsCreated {
    teammate_task_section_created: TeammateTaskSectionRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsUpdated {
    teammate_task_section_updated: TeammateTaskSectionRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsDeleted {
    teammate_task_section_deleted: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsDeletedKeep {
    teammate_task_section_deleted_and_keep_tasks: TtsKeepPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsKeepPayload {
    teammate_task_section: Id,
    kept_teammate_task_section: Id,
    #[serde(default)]
    teammate_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsDeletedDelete {
    teammate_task_section_deleted_and_delete_tasks: TtsDeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsDeletePayload {
    teammate_task_section: Id,
    #[serde(default)]
    teammate_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsUndeletedKeep {
    teammate_task_section_undeleted_and_keep_tasks: TtsUndeleteKeepPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsUndeleteKeepPayload {
    pub teammate_task_section: TeammateTaskSectionRes,
    #[serde(default)]
    pub teammate_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TtsUndeletedDelete {
    teammate_task_section_undeleted_and_delete_tasks: TtsUndeleteDeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsUndeleteDeletePayload {
    pub teammate_task_section: TeammateTaskSectionRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtCreated {
    project_task_created: ProjectTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtCreatedByTaskId {
    project_task_created_by_task_id: ProjectTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtUpdated {
    project_task_updated: ProjectTaskRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtDeleted {
    project_task_deleted: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsCreated {
    project_task_section_created: ProjectTaskSectionRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsUpdated {
    project_task_section_updated: ProjectTaskSectionRes,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsDeleted {
    project_task_section_deleted: Id,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsDeletedKeep {
    project_task_section_deleted_and_keep_tasks: PtsKeepPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsKeepPayload {
    project_task_section: Id,
    kept_project_task_section: Id,
    #[serde(default)]
    project_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsDeletedDelete {
    project_task_section_deleted_and_delete_tasks: PtsDeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsDeletePayload {
    project_task_section: Id,
    #[serde(default)]
    project_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsUndeletedKeep {
    project_task_section_undeleted_and_keep_tasks: PtsUndeleteKeepPayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtsUndeleteKeepPayload {
    pub project_task_section: ProjectTaskSectionRes,
    #[serde(default)]
    pub project_task_ids: Vec<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PtsUndeletedDelete {
    project_task_section_undeleted_and_delete_tasks: PtsUndeleteDeletePayload,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtsUndeleteDeletePayload {
    pub project_task_section: ProjectTaskSectionRes,
}

/// Received tasks never steal focus (`isNew: false`).
fn not_new(mut t: TaskRes) -> TaskRes {
    t.is_new = false;
    t
}

fn tt_not_new(mut r: TeammateTaskRes) -> TeammateTaskRes {
    r.task = r.task.map(not_new);
    r
}

fn pt_not_new(mut r: ProjectTaskRes) -> ProjectTaskRes {
    r.task = r.task.map(not_new);
    r
}

/// Move the given teammate tasks to the end of `section_id`, keeping their
/// order (what the server does when a section is deleted or restored).
pub fn move_teammate_tasks(es: &EntityState, ids: &[String], section_id: &str) {
    let rows = untrack(|| es.teammate_tasks.all());
    let mut moving: Vec<_> = rows.iter().filter(|t| ids.contains(&t.id)).collect();
    moving.sort_by(|a, b| {
        OrderKey::new(a.position, &a.created_at).order(&OrderKey::new(b.position, &b.created_at))
    });
    let mut next = end_of(
        rows.iter()
            .filter(|t| t.teammate_task_section_id == section_id && !ids.contains(&t.id))
            .map(|t| t.position),
    );
    for t in moving {
        next += 1.0;
        let p = next;
        es.teammate_tasks.update(&t.id, |t| {
            t.teammate_task_section_id = section_id.to_owned();
            t.position = Some(p);
        });
    }
}

pub fn move_project_tasks(es: &EntityState, ids: &[String], section_id: &str) {
    let rows = untrack(|| es.project_tasks.all());
    let mut moving: Vec<_> = rows.iter().filter(|t| ids.contains(&t.id)).collect();
    moving.sort_by(|a, b| {
        OrderKey::new(a.position, &a.created_at).order(&OrderKey::new(b.position, &b.created_at))
    });
    let mut next = end_of(
        rows.iter()
            .filter(|t| t.project_task_section_id == section_id && !ids.contains(&t.id))
            .map(|t| t.position),
    );
    for t in moving {
        next += 1.0;
        let p = next;
        es.project_tasks.update(&t.id, |t| {
            t.project_task_section_id = section_id.to_owned();
            t.position = Some(p);
        });
    }
}

/// The largest position of a list (0 when empty).
pub fn end_of(positions: impl Iterator<Item = Option<f64>>) -> f64 {
    positions.flatten().fold(0.0, f64::max)
}

/// Subscribe to every topic the task views depend on. Call once per mounted view.
pub fn use_task_subscriptions() {
    let es = expect_context::<EntityState>();
    let g = expect_context::<GlobalState>();
    let rid = request_id();
    let ws_vars = {
        let rid = rid.clone();
        move || {
            g.workspace_id()
                .map(|w| json!({ "workspaceId": w, "requestId": rid }))
        }
    };
    let tm_vars = {
        let rid = rid.clone();
        move || match (g.workspace_id(), g.me_id()) {
            (Some(w), Some(m)) => {
                Some(json!({ "workspaceId": w, "teammateId": m, "requestId": rid }))
            }
            _ => None,
        }
    };

    // tasks
    use_subscription::<TaskUpdated, _, _>(q::TASK_UPDATED, ws_vars.clone(), move |d| {
        normalize_task(&es, not_new(d.task_updated))
    });
    use_subscription::<TaskDeleted, _, _>(q::TASK_DELETED, ws_vars.clone(), move |d| {
        if let Some(tt) = d.task_deleted.teammate_task {
            es.teammate_tasks.remove(&tt.id);
        }
        for p in d.task_deleted.project_tasks {
            es.project_tasks.remove(&p.id);
        }
    });
    use_subscription::<TaskUndeleted, _, _>(q::TASK_UNDELETED, ws_vars.clone(), move |d| {
        if let Some(tt) = d.task_undeleted.teammate_task {
            normalize_teammate_tasks(&es, vec![tt_not_new(tt)]);
        }
        for p in d.task_undeleted.project_tasks {
            es.project_tasks.upsert(p.into_entity());
        }
    });
    use_subscription::<TaskAssigned, _, _>(q::TASK_ASSIGNED, ws_vars.clone(), move |d| {
        if let Some(tt) = d.task_assigned.teammate_task {
            normalize_teammate_tasks(&es, vec![tt_not_new(tt)]);
        }
    });
    use_subscription::<TaskUnassigned, _, _>(q::TASK_UNASSIGNED, ws_vars.clone(), move |d| {
        if let Some(id) = d.task_unassigned.teammate_task_id {
            es.teammate_tasks.remove(&id);
        }
        if let Some(t) = d.task_unassigned.task {
            es.tasks.update(&t.id, |t| t.assignee_id.clear());
        }
    });
    use_subscription::<TaskTagCreated, _, _>(q::TASK_TAG_CREATED, ws_vars.clone(), move |d| {
        normalize_task_tags(&es, vec![d.task_tag_created])
    });
    use_subscription::<TaskTagDeleted, _, _>(q::TASK_TAG_DELETED, ws_vars.clone(), move |d| {
        es.task_tags.remove(&d.task_tag_deleted.id)
    });
    use_subscription::<TaskLikeCreated, _, _>(q::TASK_LIKE_CREATED, ws_vars.clone(), move |d| {
        es.task_likes.upsert(d.task_like_created)
    });
    use_subscription::<TaskLikeDeleted, _, _>(q::TASK_LIKE_DELETED, ws_vars.clone(), move |d| {
        es.task_likes.remove(&d.task_like_deleted.id)
    });

    // teammate tasks
    use_subscription::<TeammateTaskCreated, _, _>(
        q::TEAMMATE_TASK_CREATED,
        tm_vars.clone(),
        move |d| normalize_teammate_tasks(&es, vec![tt_not_new(d.teammate_task_created)]),
    );
    use_subscription::<TeammateTaskUpdated, _, _>(
        q::TEAMMATE_TASK_UPDATED,
        tm_vars.clone(),
        move |d| normalize_teammate_tasks(&es, vec![tt_not_new(d.teammate_task_updated)]),
    );
    use_subscription::<TeammateTaskDeleted, _, _>(
        q::TEAMMATE_TASK_DELETED,
        tm_vars.clone(),
        move |d| es.teammate_tasks.remove(&d.teammate_task_deleted.id),
    );

    // teammate task sections
    use_subscription::<TtsCreated, _, _>(
        q::TEAMMATE_TASK_SECTION_CREATED,
        tm_vars.clone(),
        move |d| normalize_teammate_sections(&es, vec![d.teammate_task_section_created]),
    );
    use_subscription::<TtsUpdated, _, _>(
        q::TEAMMATE_TASK_SECTION_UPDATED,
        tm_vars.clone(),
        move |d| {
            let s = d.teammate_task_section_updated;
            if !es.teammate_task_sections.update(&s.id, |x| {
                x.name = s.name.clone();
                x.assigned = s.assigned;
                x.updated_at = s.updated_at.clone();
                if s.position.is_some() {
                    x.position = s.position;
                }
            }) {
                normalize_teammate_sections(&es, vec![s]);
            }
        },
    );
    use_subscription::<TtsDeleted, _, _>(
        q::TEAMMATE_TASK_SECTION_DELETED,
        tm_vars.clone(),
        move |d| {
            es.teammate_task_sections
                .remove(&d.teammate_task_section_deleted.id)
        },
    );
    use_subscription::<TtsDeletedKeep, _, _>(
        q::TEAMMATE_TASK_SECTION_DELETED_AND_KEEP_TASKS,
        tm_vars.clone(),
        move |d| {
            let p = d.teammate_task_section_deleted_and_keep_tasks;
            let ids: Vec<String> = if p.teammate_task_ids.is_empty() {
                es.teammate_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.teammate_task_section_id == p.teammate_task_section.id)
                        .map(|t| t.id.clone())
                        .collect()
                })
            } else {
                p.teammate_task_ids
            };
            move_teammate_tasks(&es, &ids, &p.kept_teammate_task_section.id);
            es.teammate_task_sections
                .remove(&p.teammate_task_section.id);
        },
    );
    use_subscription::<TtsDeletedDelete, _, _>(
        q::TEAMMATE_TASK_SECTION_DELETED_AND_DELETE_TASKS,
        tm_vars.clone(),
        move |d| {
            let p = d.teammate_task_section_deleted_and_delete_tasks;
            for id in &p.teammate_task_ids {
                es.teammate_tasks.remove(id);
            }
            es.teammate_task_sections
                .remove(&p.teammate_task_section.id);
        },
    );
    use_subscription::<TtsUndeletedKeep, _, _>(
        q::TEAMMATE_TASK_SECTION_UNDELETED_AND_KEEP_TASKS,
        tm_vars.clone(),
        move |d| {
            let p = d.teammate_task_section_undeleted_and_keep_tasks;
            let sid = p.teammate_task_section.id.clone();
            normalize_teammate_sections(&es, vec![p.teammate_task_section]);
            move_teammate_tasks(&es, &p.teammate_task_ids, &sid);
        },
    );
    use_subscription::<TtsUndeletedDelete, _, _>(
        q::TEAMMATE_TASK_SECTION_UNDELETED_AND_DELETE_TASKS,
        tm_vars,
        move |d| {
            normalize_teammate_sections(
                &es,
                vec![
                    d.teammate_task_section_undeleted_and_delete_tasks
                        .teammate_task_section,
                ],
            )
        },
    );

    // project tasks
    use_subscription::<PtCreated, _, _>(q::PROJECT_TASK_CREATED, ws_vars.clone(), move |d| {
        normalize_project_tasks(&es, vec![pt_not_new(d.project_task_created)])
    });
    use_subscription::<PtCreatedByTaskId, _, _>(
        q::PROJECT_TASK_CREATED_BY_TASK_ID,
        ws_vars.clone(),
        move |d| normalize_project_tasks(&es, vec![pt_not_new(d.project_task_created_by_task_id)]),
    );
    use_subscription::<PtUpdated, _, _>(q::PROJECT_TASK_UPDATED, ws_vars.clone(), move |d| {
        normalize_project_tasks(&es, vec![pt_not_new(d.project_task_updated)])
    });
    use_subscription::<PtDeleted, _, _>(q::PROJECT_TASK_DELETED, ws_vars.clone(), move |d| {
        es.project_tasks.remove(&d.project_task_deleted.id)
    });

    // project task sections
    use_subscription::<PtsCreated, _, _>(
        q::PROJECT_TASK_SECTION_CREATED,
        ws_vars.clone(),
        move |d| normalize_project_sections(&es, vec![d.project_task_section_created]),
    );
    use_subscription::<PtsUpdated, _, _>(
        q::PROJECT_TASK_SECTION_UPDATED,
        ws_vars.clone(),
        move |d| {
            let s = d.project_task_section_updated;
            if !es.project_task_sections.update(&s.id, |x| {
                x.name = s.name.clone();
                x.updated_at = s.updated_at.clone();
                if s.position.is_some() {
                    x.position = s.position;
                }
            }) {
                normalize_project_sections(&es, vec![s]);
            }
        },
    );
    use_subscription::<PtsDeleted, _, _>(
        q::PROJECT_TASK_SECTION_DELETED,
        ws_vars.clone(),
        move |d| {
            es.project_task_sections
                .remove(&d.project_task_section_deleted.id)
        },
    );
    use_subscription::<PtsDeletedKeep, _, _>(
        q::PROJECT_TASK_SECTION_DELETED_AND_KEEP_TASKS,
        ws_vars.clone(),
        move |d| {
            let p = d.project_task_section_deleted_and_keep_tasks;
            let ids: Vec<String> = if p.project_task_ids.is_empty() {
                es.project_tasks.with_all(|v| {
                    v.iter()
                        .filter(|t| t.project_task_section_id == p.project_task_section.id)
                        .map(|t| t.id.clone())
                        .collect()
                })
            } else {
                p.project_task_ids
            };
            move_project_tasks(&es, &ids, &p.kept_project_task_section.id);
            es.project_task_sections.remove(&p.project_task_section.id);
        },
    );
    use_subscription::<PtsDeletedDelete, _, _>(
        q::PROJECT_TASK_SECTION_DELETED_AND_DELETE_TASKS,
        ws_vars.clone(),
        move |d| {
            let p = d.project_task_section_deleted_and_delete_tasks;
            for id in &p.project_task_ids {
                es.project_tasks.remove(id);
            }
            es.project_task_sections.remove(&p.project_task_section.id);
        },
    );
    use_subscription::<PtsUndeletedKeep, _, _>(
        q::PROJECT_TASK_SECTION_UNDELETED_AND_KEEP_TASKS,
        ws_vars.clone(),
        move |d| {
            let p = d.project_task_section_undeleted_and_keep_tasks;
            let sid = p.project_task_section.id.clone();
            normalize_project_sections(&es, vec![p.project_task_section]);
            move_project_tasks(&es, &p.project_task_ids, &sid);
        },
    );
    use_subscription::<PtsUndeletedDelete, _, _>(
        q::PROJECT_TASK_SECTION_UNDELETED_AND_DELETE_TASKS,
        ws_vars,
        move |d| {
            normalize_project_sections(
                &es,
                vec![
                    d.project_task_section_undeleted_and_delete_tasks
                        .project_task_section,
                ],
            )
        },
    );
}
