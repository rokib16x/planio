//! The header's "+ → Task" dialog: create a task assigned to yourself (it
//! lands in My Tasks' "Recently assigned"), optionally due on a day and in a
//! project, then open it.

use leptos::{prelude::*, task::spawn_local};
use serde::Deserialize;
use serde_json::json;

use super::common::{date_input_to_api, fetch};
use crate::{
    components::ui::{
        Button, ButtonVariant, Dialog, DialogBody, DialogCloseButton, DialogFooter, DialogHeader,
        Input, Palette, use_toasts,
    },
    realtime::request_id,
    state::global::GlobalState,
};

const CREATE_TASK: &str =
    "mutation QuickCreateTask($input: CreateTaskInput!) { createTask(input: $input) { id } }";
const ASSIGN_TASK: &str = "mutation QuickAssignTask($input: AssignTaskInput!) { assignTask(input: $input) { task { id } } }";
const UPDATE_TASK: &str =
    "mutation QuickUpdateTask($input: UpdateTaskInput!) { updateTask(input: $input) { id } }";
const ADD_TO_PROJECT: &str = "mutation QuickAddToProject($input: CreateProjectTaskByTaskIDInput!) { createProjectTaskByTaskId(input: $input) { id } }";

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[component]
pub fn QuickTaskDialog(open: RwSignal<bool>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let navigate = crate::nav::stored_navigate();
    let name = RwSignal::new(String::new());
    let due = RwSignal::new(String::new());
    let project = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    Effect::new(move |_| {
        if open.get() {
            name.set(String::new());
            due.set(String::new());
            project.set(String::new());
        }
    });
    let create = move || {
        let (Some(ws), Some(me)) = (g.workspace_id(), g.me_id()) else {
            return;
        };
        let n = name.get_untracked().trim().to_owned();
        if n.is_empty() {
            return;
        }
        let due_api = date_input_to_api(&due.get_untracked());
        let pid = project.get_untracked();
        busy.set(true);
        spawn_local(async move {
            let toasts = use_toasts();
            let rid = request_id();
            let r: Result<String, String> = async {
                let t = fetch::<Id>(
                    CREATE_TASK,
                    "createTask",
                    json!({ "input": { "name": n, "createdBy": me, "workspaceId": ws, "requestId": rid } }),
                )
                .await?;
                fetch::<serde_json::Value>(
                    ASSIGN_TASK,
                    "assignTask",
                    json!({ "input": { "id": t.id, "assigneeId": me, "workspaceId": ws, "requestId": rid } }),
                )
                .await?;
                if let Some(d) = due_api {
                    fetch::<serde_json::Value>(
                        UPDATE_TASK,
                        "updateTask",
                        json!({ "input": { "id": t.id, "dueDate": d, "workspaceId": ws, "requestId": rid } }),
                    )
                    .await?;
                }
                if !pid.is_empty() {
                    fetch::<serde_json::Value>(
                        ADD_TO_PROJECT,
                        "createProjectTaskByTaskId",
                        json!({ "input": { "projectId": pid, "taskId": t.id, "workspaceId": ws, "requestId": rid } }),
                    )
                    .await?;
                }
                Ok(t.id)
            }
            .await;
            busy.set(false);
            match r {
                Ok(id) => {
                    open.set(false);
                    navigate
                        .with_value(|nav| nav(&format!("/my_tasks/task/{id}"), Default::default()));
                }
                Err(e) => {
                    toasts.error("Couldn't create the task", e);
                }
            }
        });
    };
    view! {
        <Dialog open=open size="sm">
            <DialogHeader>"New task"</DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <form class="pl-collab-form" on:submit=move |ev| { ev.prevent_default(); create(); }>
                    <label class="pl-collab-label" for="qt-name">"Task name"</label>
                    <Input id="qt-name" value=name placeholder="What needs to be done?" />
                    <div class="pl-collab-form__cols">
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="qt-due">"Due date"</label>
                            <input id="qt-due" type="date" class="pl-input pl-input--sm" prop:value=move || due.get() on:input=move |ev| due.set(event_target_value(&ev)) />
                        </div>
                        <div class="pl-flex-col">
                            <label class="pl-collab-label" for="qt-project">"Project"</label>
                            <select id="qt-project" class="pl-collab-select" on:change=move |ev| project.set(event_target_value(&ev))>
                                <option value="">"No project"</option>
                                {move || g.projects.all().into_iter().map(|p| view! { <option value=p.id.clone()>{p.name.clone()}</option> }).collect_view()}
                            </select>
                        </div>
                    </div>
                    <p class="pl-text pl-text--xs pl-collab-muted">"Assigned to you; it shows up in My Tasks."</p>
                </form>
            </DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Ghost on:click=move |_| open.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal loading=busy disabled=Signal::derive(move || name.get().trim().is_empty()) on:click=move |_| create()>
                    "Create task"
                </Button>
            </DialogFooter>
        </Dialog>
    }
}
