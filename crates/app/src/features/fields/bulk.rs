//! The bulk action bar: shown while tasks are selected in the list or board.
//! Each action is one `bulkUpdateTasks` call (one transaction, one live
//! event), applied optimistically and rolled back on error; delete shows one
//! Undo toast for the whole batch.

use std::collections::{HashMap, HashSet};

use leptos::{ev, prelude::*, task::spawn_local};
use planio_core::models::fields::FieldValue;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    editor::FieldInput,
    graphql as q,
    state::{BulkChange, apply_bulk, value_input},
};
use crate::{
    api::{Connection, gql, handle_error},
    components::ui::{
        Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Menu,
        MenuGroupLabel, MenuItem, MenuSeparator, MenuSub, MenuTrigger, Placement, Popover,
        PopoverTrigger, date_picker::DatePickerPopover,
    },
    features::{
        task::{commands::StoreExt, components::priority_rank, dates},
        task_views::{TaskScope, ViewCtx},
        teammate::TeammateAvatar,
    },
    state::entities::{ProjectTask, Task, TaskTag, TeammateTask},
};

/// What a failed batch restores.
struct Snapshot {
    tasks: Vec<Task>,
    teammate_tasks: Vec<TeammateTask>,
    project_tasks: Vec<ProjectTask>,
    task_tags: Vec<TaskTag>,
    values: HashMap<(String, String), FieldValue>,
}

fn snapshot(ctx: &ViewCtx, ids: &[String]) -> Snapshot {
    let set: HashSet<&String> = ids.iter().collect();
    let es = ctx.es;
    untrack(|| Snapshot {
        tasks: ids.iter().filter_map(|i| es.tasks.get(i)).collect(),
        teammate_tasks: es.teammate_tasks.with_all(|v| {
            v.iter()
                .filter(|r| set.contains(&r.task_id))
                .cloned()
                .collect()
        }),
        project_tasks: es.project_tasks.with_all(|v| {
            v.iter()
                .filter(|r| set.contains(&r.task_id))
                .cloned()
                .collect()
        }),
        task_tags: es.task_tags.with_all(|v| {
            v.iter()
                .filter(|r| set.contains(&r.task_id))
                .cloned()
                .collect()
        }),
        values: ctx.fx.values.with(|m| {
            m.iter()
                .filter(|((t, _), _)| set.contains(t))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        }),
    })
}

fn restore(ctx: &ViewCtx, ids: &[String], s: Snapshot) {
    let es = ctx.es;
    let set: HashSet<&String> = ids.iter().collect();
    untrack(|| {
        for t in s.tasks {
            es.tasks.upsert(t);
        }
        let rows: Vec<String> = es.teammate_tasks.with_all(|v| {
            v.iter()
                .filter(|r| set.contains(&r.task_id))
                .map(|r| r.id.clone())
                .collect()
        });
        for r in rows {
            es.teammate_tasks.remove(&r);
        }
        es.teammate_tasks.upsert_many(s.teammate_tasks);
        let rows: Vec<String> = es.project_tasks.with_all(|v| {
            v.iter()
                .filter(|r| set.contains(&r.task_id))
                .map(|r| r.id.clone())
                .collect()
        });
        for r in rows {
            es.project_tasks.remove(&r);
        }
        es.project_tasks.upsert_many(s.project_tasks);
        es.task_tags.upsert_many(s.task_tags);
    });
    ctx.fx.values.update(|m| {
        m.retain(|(t, _), _| !set.contains(t));
        m.extend(s.values);
    });
}

/// Run one bulk action: `local` applies the optimistic change.
fn run_bulk(
    ctx: ViewCtx,
    action: Value,
    local: impl FnOnce(&ViewCtx, &[String]),
    done: impl FnOnce(BulkChange) + 'static,
) {
    let ids = ctx.selected_in_order();
    if ids.is_empty() {
        return;
    }
    let snap = snapshot(&ctx, &ids);
    local(&ctx, &ids);
    let ws = ctx.g.workspace_id().unwrap_or_default();
    let input = json!({ "input": { "workspaceId": ws, "taskIds": ids, "action": action, "requestId": ctx.cmd.request_id() } });
    let toasts = ctx.cmd.toasts;
    spawn_local(async move {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct D {
            bulk_update_tasks: BulkChange,
        }
        match gql::<D>(q::BULK_UPDATE, input).await {
            Ok(d) => {
                let c = d.bulk_update_tasks;
                apply_bulk(&ctx.es, &ctx.fx, c.clone());
                done(c);
            }
            Err(e) => {
                restore(&ctx, &ids, snap);
                toasts.error("Couldn't change the tasks", handle_error(e).to_string());
            }
        }
    });
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 task".into()
    } else {
        format!("{n} tasks")
    }
}

/// The bar (mounted by the list and board views).
#[component]
pub fn BulkActionBar() -> impl IntoView {
    let ctx = expect_context::<ViewCtx>();
    let es = ctx.es;
    let g = ctx.g;
    let count = move || ctx.selection.with(Vec::len);
    // Keyboard: Escape clears the selection; Cmd/Ctrl+A selects every visible task.
    let handle = window_event_listener(ev::keydown, move |e: ev::KeyboardEvent| {
        let typing = e
            .target()
            .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
            .is_some_and(|el| el.closest("input, textarea, [contenteditable], .pl-dialog, .pl-menu-content, .pl-popover-content").ok().flatten().is_some());
        if typing {
            return;
        }
        if e.key() == "Escape" && ctx.selection.with_untracked(|s| !s.is_empty()) {
            ctx.clear_selection();
        } else if (e.meta_key() || e.ctrl_key())
            && e.key() == "a"
            && !untrack(|| ctx.display_order()).is_empty()
        {
            e.prevent_default();
            ctx.selection.set(untrack(|| ctx.display_order()));
        }
    });
    on_cleanup(move || handle.remove());

    let complete = move |done: bool| {
        run_bulk(
            ctx,
            json!({ "type": "SET_COMPLETED", "completed": done }),
            move |ctx, ids| {
                let now = dates::now_rfc3339();
                for id in ids {
                    ctx.es.tasks.update(id, |t| {
                        t.completed = done;
                        t.completed_at = if done { now.clone() } else { String::new() };
                    });
                }
            },
            |_| {},
        )
    };
    let assign = move |who: Option<String>| {
        let w = who.clone();
        run_bulk(
            ctx,
            json!({ "type": "ASSIGN", "assigneeId": who }),
            move |ctx, ids| {
                for id in ids {
                    ctx.es
                        .tasks
                        .update(id, |t| t.assignee_id = w.clone().unwrap_or_default());
                }
            },
            |_| {},
        )
    };
    let set_due = move |d: Option<chrono::NaiveDate>| {
        let due = d.map(dates::due_date_to_server);
        let due2 = due.clone();
        run_bulk(
            ctx,
            json!({ "type": "SET_DUE_DATE", "dueDate": due }),
            move |ctx, ids| {
                for id in ids {
                    ctx.es.tasks.update(id, |t| {
                        t.due_date = due2.clone().unwrap_or_default();
                        t.due_time.clear();
                    });
                }
            },
            |_| {},
        )
    };
    let set_priority = move |p: Option<String>| {
        let p2 = p.clone();
        run_bulk(
            ctx,
            json!({ "type": "SET_PRIORITY", "priorityId": p }),
            move |ctx, ids| {
                for id in ids {
                    ctx.es
                        .tasks
                        .update(id, |t| t.task_priority_id = p2.clone().unwrap_or_default());
                }
            },
            |_| {},
        )
    };
    let set_field = move |field_id: String, v: FieldValue| {
        let (f2, v2) = (field_id.clone(), v.clone());
        run_bulk(
            ctx,
            json!({ "type": "SET_FIELD_VALUE", "fieldId": field_id, "value": value_input(&v) }),
            move |ctx, ids| {
                ctx.fx.values.update(|m| {
                    for id in ids {
                        let k = (id.clone(), f2.clone());
                        if v2.is_empty() {
                            m.remove(&k);
                        } else {
                            m.insert(k, v2.clone());
                        }
                    }
                });
            },
            |_| {},
        )
    };
    let tags = move |tag_id: String, add: bool| {
        let t2 = tag_id.clone();
        run_bulk(
            ctx,
            json!({ "type": if add { "ADD_TAGS" } else { "REMOVE_TAGS" }, "tagIds": [tag_id] }),
            move |ctx, ids| {
                if !add {
                    let gone: Vec<String> = ctx.es.task_tags.with_all(|v| {
                        v.iter()
                            .filter(|x| x.tag_id == t2 && ids.contains(&x.task_id))
                            .map(|x| x.id.clone())
                            .collect()
                    });
                    for g in gone {
                        ctx.es.task_tags.remove(&g);
                    }
                }
            },
            |_| {},
        )
    };
    let move_to = move |section_id: String, from_project: Option<String>| {
        run_bulk(
            ctx,
            json!({ "type": "MOVE", "sectionId": section_id, "fromProjectId": from_project }),
            |_, _| {},
            move |_| {
                if from_project.is_some() {
                    ctx.clear_selection();
                }
            },
        )
    };
    let move_to_project = move |project_id: String| {
        let from = ctx.project_id();
        spawn_local(async move {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct D {
                project_task_sections: Connection<S>,
            }
            #[derive(Deserialize)]
            struct S {
                id: String,
                position: Option<f64>,
            }
            match gql::<D>(
                "query($p: ID!) { projectTaskSections(where: { projectID: $p }) { edges { node { id position } } } }",
                json!({ "p": project_id }),
            )
            .await
            {
                Ok(d) => {
                    let mut s = d.project_task_sections.into_nodes();
                    s.sort_by(|a, b| a.position.unwrap_or(0.0).total_cmp(&b.position.unwrap_or(0.0)));
                    if let Some(first) = s.into_iter().next() {
                        move_to(first.id, from);
                    }
                }
                Err(e) => {
                    ctx.cmd.toasts.error("Couldn't move the tasks", handle_error(e).to_string());
                }
            }
        });
    };
    let duplicate = move || {
        run_bulk(
            ctx,
            json!({ "type": "DUPLICATE" }),
            |_, _| {},
            move |c| {
                ctx.cmd.toasts.success(
                    "",
                    format!("{} duplicated.", plural(c.created_task_ids.len())),
                );
            },
        )
    };
    let delete = move || {
        let n = ctx.selection.with_untracked(Vec::len);
        run_bulk(
            ctx,
            json!({ "type": "DELETE" }),
            |ctx, ids| {
                let set: HashSet<&String> = ids.iter().collect();
                let tt: Vec<String> = ctx.es.teammate_tasks.with_all(|v| {
                    v.iter()
                        .filter(|r| set.contains(&r.task_id))
                        .map(|r| r.id.clone())
                        .collect()
                });
                for r in tt {
                    ctx.es.teammate_tasks.remove(&r);
                }
                let pt: Vec<String> = ctx.es.project_tasks.with_all(|v| {
                    v.iter()
                        .filter(|r| set.contains(&r.task_id))
                        .map(|r| r.id.clone())
                        .collect()
                });
                for r in pt {
                    ctx.es.project_tasks.remove(&r);
                }
            },
            move |c| {
                ctx.clear_selection();
                let ids = c.deleted_task_ids.clone();
                ctx.undo.show(format!("{} deleted", plural(n)), "Undo", move || {
                    let ws = ctx.g.workspace_id().unwrap_or_default();
                    let input = json!({ "input": { "workspaceId": ws, "taskIds": ids, "requestId": ctx.cmd.request_id() } });
                    spawn_local(async move {
                        #[derive(Deserialize)]
                        #[serde(rename_all = "camelCase")]
                        struct D {
                            bulk_undelete_tasks: BulkChange,
                        }
                        match gql::<D>(q::BULK_UNDELETE, input).await {
                            Ok(d) => apply_bulk(&ctx.es, &ctx.fx, d.bulk_undelete_tasks),
                            Err(e) => {
                                ctx.cmd.toasts.error("Couldn't restore the tasks", handle_error(e).to_string());
                            }
                        }
                    });
                });
            },
        )
    };
    let field_pick = RwSignal::new(None::<String>);
    view! {
        <Show when=move || { count() > 0 }>
            <div class="pl-bulk-bar" role="toolbar" aria-label="Bulk actions">
                <span class="pl-bulk-bar__count">{move || format!("{} selected", count())}</span>
                <span class="pl-bulk-bar__sep"></span>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| complete(true)>
                    <Icon icon=IconName::CheckCircle />
                    "Complete"
                </Button>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| complete(false)>"Incomplete"</Button>
                <Menu placement=Placement::TopStart content_class="pl-field-person-menu">
                    <MenuTrigger slot>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                            <Icon icon=IconName::User />
                            "Assign"
                        </Button>
                    </MenuTrigger>
                    {move || g.teammates.all().into_iter().map(|t| {
                        let id = t.id.clone();
                        view! {
                            <MenuItem on_select=Callback::new(move |_| assign(Some(id.clone())))>
                                <span class="pl-field-person"><TeammateAvatar teammate_id=t.id.clone() /><span>{t.name.clone()}</span></span>
                            </MenuItem>
                        }
                    }).collect_view()}
                    <MenuSeparator />
                    <MenuItem on_select=Callback::new(move |_| assign(None))>"Unassign"</MenuItem>
                </Menu>
                <DatePickerPopover value=Signal::derive(|| None) on_change=Callback::new(set_due) placement=Placement::TopStart>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                        <Icon icon=IconName::CalendarAlt />
                        "Due date"
                    </Button>
                </DatePickerPopover>
                <Popover placement=Placement::TopStart auto_width=true content_class="pl-bulk-field">
                    <PopoverTrigger slot>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs attr:aria-label="Set field">
                            <Icon icon=IconName::Table />
                            "Field"
                        </Button>
                    </PopoverTrigger>
                    <div class="pl-bulk-field__body" on:click=|e| e.stop_propagation()>
                        <select
                            class="pl-input pl-input--sm pl-select"
                            aria-label="Field"
                            on:change=move |e| field_pick.set(Some(event_target_value(&e)).filter(|v| !v.is_empty()))
                        >
                            <option value="">"Choose a field…"</option>
                            {move || ctx.scope_field_defs().into_iter().map(|d| view! { <option value=d.id.clone()>{d.name.clone()}</option> }).collect_view()}
                        </select>
                        {move || field_pick.get().map(|fid| {
                            let f2 = fid.clone();
                            view! {
                                <div class="pl-bulk-field__value">
                                    <FieldInput field_id=fid value=Signal::derive(|| None) placeholder="Set value…" on_change=Callback::new(move |v| set_field(f2.clone(), v)) />
                                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click={
                                        let f3 = field_pick.get_untracked().unwrap_or_default();
                                        move |_| set_field(f3.clone(), FieldValue::default())
                                    }>"Clear"</Button>
                                </div>
                            }
                        })}
                    </div>
                </Popover>
                <Menu placement=Placement::TopStart content_class="pl-bulk-tags">
                    <MenuTrigger slot>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                            <Icon icon=IconName::Tag />
                            "Tags"
                        </Button>
                    </MenuTrigger>
                    <MenuSub label="Add tag">
                        {move || es.tags.all().into_iter().map(|t| {
                            let id = t.id.clone();
                            view! { <MenuItem on_select=Callback::new(move |_| tags(id.clone(), true))>{t.name.clone()}</MenuItem> }
                        }).collect_view()}
                    </MenuSub>
                    <MenuSub label="Remove tag">
                        {move || es.tags.all().into_iter().map(|t| {
                            let id = t.id.clone();
                            view! { <MenuItem on_select=Callback::new(move |_| tags(id.clone(), false))>{t.name.clone()}</MenuItem> }
                        }).collect_view()}
                    </MenuSub>
                </Menu>
                <Menu placement=Placement::TopStart>
                    <MenuTrigger slot>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs>
                            <Icon icon=IconName::MoveVertical />
                            "Move"
                        </Button>
                    </MenuTrigger>
                    <MenuGroupLabel>"Section"</MenuGroupLabel>
                    {move || ctx.sections().into_iter().map(|s| {
                        let id = s.id.clone();
                        view! { <MenuItem on_select=Callback::new(move |_| move_to(id.clone(), None))>{s.name.clone()}</MenuItem> }
                    }).collect_view()}
                    {move || matches!(ctx.scope.get(), TaskScope::Project(_)).then(|| view! {
                        <MenuSeparator />
                        <MenuSub label="Move to project">
                            {move || {
                                let cur = ctx.project_id();
                                g.projects.all().into_iter().filter(|p| Some(&p.id) != cur.as_ref()).map(|p| {
                                    let id = p.id.clone();
                                    view! { <MenuItem on_select=Callback::new(move |_| move_to_project(id.clone()))>{p.name.clone()}</MenuItem> }
                                }).collect_view()
                            }}
                        </MenuSub>
                    })}
                </Menu>
                <Menu placement=Placement::TopStart>
                    <MenuTrigger slot>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs>"Priority"</Button>
                    </MenuTrigger>
                    {move || {
                        let mut ps = es.task_priorities.all();
                        ps.sort_by_key(|p| std::cmp::Reverse(priority_rank(&p.name)));
                        ps.into_iter().map(|p| {
                            let id = p.id.clone();
                            view! { <MenuItem on_select=Callback::new(move |_| set_priority(Some(id.clone())))>{p.name.clone()}</MenuItem> }
                        }).collect_view()
                    }}
                    <MenuSeparator />
                    <MenuItem on_select=Callback::new(move |_| set_priority(None))>"No priority"</MenuItem>
                </Menu>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| duplicate()>
                    <Icon icon=IconName::CopyAlt />
                    "Duplicate"
                </Button>
                <Button variant=ButtonVariant::Ghost size=ButtonSize::Xs class="pl-bulk-bar__delete" on:click=move |_| delete()>
                    <Icon icon=IconName::Trash />
                    "Delete"
                </Button>
                <span class="pl-bulk-bar__sep"></span>
                <IconButton label="Clear selection" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| ctx.clear_selection()>
                    <Icon icon=IconName::X size=IconSize::Sm />
                </IconButton>
            </div>
        </Show>
    }
}
