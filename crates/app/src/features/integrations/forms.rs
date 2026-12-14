//! Intake forms: the project "Forms" tab (list, builder with field mapping,
//! preview, submissions) and the public `/forms/:id` page.
//!
//! The public page is a plain `<form method="post" enctype="multipart/form-data">`
//! posting to `/api/forms/{id}/submit` (works before hydration and without
//! JavaScript); the server answers with a redirect to `/forms/{id}/thanks`
//! or back to the form with `?error=`. Field values are named `f_<fieldId>`,
//! files `file_<fieldId>`; `website` is the honeypot (hidden off-screen).

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::{use_params_map, use_query_map};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{copy_text, fetch, graphql as q, origin, when};
use crate::{
    api::Connection,
    components::ui::{
        Badge, Button, ButtonSize, ButtonVariant, Checkbox, Icon, IconButton, IconName, IconSize,
        Logo, Palette, Spinner, SpinnerSize, Switch, use_toasts,
    },
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

pub const KINDS: &[(&str, &str)] = &[
    ("short_text", "Short text"),
    ("long_text", "Long text"),
    ("number", "Number"),
    ("date", "Date"),
    ("single_choice", "Single choice"),
    ("multi_choice", "Multiple choice"),
    ("file", "File upload"),
    ("email", "Email"),
];

/// `(mapTo, label, kinds it accepts)`.
pub const TARGETS: &[(&str, &str, &[&str])] = &[
    (
        "",
        "Task description (listed)",
        &[
            "short_text",
            "long_text",
            "number",
            "date",
            "single_choice",
            "multi_choice",
            "file",
            "email",
        ],
    ),
    (
        "name",
        "Task name",
        &["short_text", "long_text", "email", "single_choice"],
    ),
    (
        "description",
        "Description text",
        &["short_text", "long_text"],
    ),
    ("due_date", "Due date", &["date"]),
    (
        "assignee",
        "Assignee (email or name)",
        &["email", "short_text", "single_choice"],
    ),
    (
        "section",
        "Section (by name)",
        &["single_choice", "short_text"],
    ),
    (
        "tags",
        "Tags (existing, by name)",
        &["multi_choice", "single_choice", "short_text"],
    ),
];

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Field {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub help: String,
    pub required: bool,
    pub options: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FormRow {
    id: String,
    project_id: String,
    title: String,
    description: String,
    is_enabled: bool,
    members_only: bool,
    section_id: Option<String>,
    assignee_id: Option<String>,
    tag_ids: Vec<String>,
    confirmation_message: String,
    link: String,
    submission_count: i32,
    updated_at: String,
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    id: String,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    label: String,
    value: String,
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubmissionRow {
    id: String,
    task_id: Option<String>,
    submitter_email: String,
    created_at: String,
    answers: Vec<Answer>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PublicForm {
    pub id: String,
    pub title: String,
    pub description: String,
    pub members_only: bool,
    pub available: bool,
    pub confirmation_message: String,
    pub captcha_provider: String,
    pub captcha_site_key: String,
    pub fields: Vec<Field>,
}

fn form_vars(f: &FormRow) -> Value {
    json!({
        "id": f.id,
        "title": f.title,
        "description": f.description,
        "fields": f.fields.iter().map(|x| json!({
            "id": x.id, "kind": x.kind, "label": x.label, "help": x.help, "required": x.required,
            "options": x.options, "mapTo": x.map_to.clone().unwrap_or_default(),
        })).collect::<Vec<_>>(),
        "isEnabled": f.is_enabled,
        "membersOnly": f.members_only,
        "sectionId": f.section_id.clone().unwrap_or_default(),
        "assigneeId": f.assignee_id.clone().unwrap_or_default(),
        "tagIds": f.tag_ids,
        "confirmationMessage": f.confirmation_message,
        "requestId": request_id(),
    })
}

/// The project "Forms" tab: the forms list, or one form (`?form=<id>`).
#[component]
pub fn ProjectFormsTab(#[prop(into)] project_id: Signal<String>) -> impl IntoView {
    let toasts = use_toasts();
    let query = use_query_map();
    let navigate = crate::nav::stored_navigate();
    let refresh = RwSignal::new(0u32);
    let forms = Resource::new(
        move || (project_id.get(), refresh.get()),
        |(p, _)| async move {
            fetch::<Vec<FormRow>>(q::INTAKE_FORMS, "intakeForms", json!({ "p": p })).await
        },
    );
    let selected = Memo::new(move |_| query.with(|q| q.get("form")));
    let open_form = move |id: Option<String>| {
        let base = format!("/projects/{}/forms", project_id.get_untracked());
        let href = match id {
            Some(id) => format!("{base}?form={id}"),
            None => base,
        };
        navigate.with_value(|n| n(&href, Default::default()));
    };
    let create = move || {
        let p = project_id.get_untracked();
        spawn_local(async move {
            match fetch::<FormRow>(
                q::CREATE_FORM,
                "createIntakeForm",
                json!({ "i": { "projectId": p, "title": "Request form", "description": "Tell us what you need.",
                               "confirmationMessage": "Thanks! We got your request.", "requestId": request_id() } }),
            )
            .await
            {
                Ok(f) => {
                    refresh.update(|n| *n += 1);
                    open_form(Some(f.id));
                }
                Err(e) => {
                    toasts.error("Couldn't create the form", e);
                }
            }
        });
    };
    view! {
        <div class="pl-forms" data-testid="ProjectForms">
            <Suspense fallback=|| view! { <div class="pl-collab-loading"><Spinner /></div> }>
                {move || Suspend::new(async move {
                    let list = match forms.await {
                        Ok(l) => l,
                        Err(e) => return view! { <p class="pl-collab-warning">{e}</p> }.into_any(),
                    };
                    match selected.get().and_then(|id| list.iter().find(|f| f.id == id).cloned()) {
                        Some(f) => view! {
                            <FormEditor
                                form=f
                                on_back=Callback::new(move |_| open_form(None))
                                on_changed=Callback::new(move |_| refresh.update(|n| *n += 1))
                            />
                        }
                        .into_any(),
                        None => view! {
                            <div class="pl-forms__head">
                                <div>
                                    <h2 class="pl-forms__title">"Intake forms"</h2>
                                    <p class="pl-collab-intro">
                                        "Share a link anyone can fill in; every submission becomes a task in this project."
                                    </p>
                                </div>
                                <Button palette=Palette::Teal size=ButtonSize::Sm on:click=move |_| create()>
                                    <Icon icon=IconName::Plus size=IconSize::Xs />
                                    "New form"
                                </Button>
                            </div>
                            {if list.is_empty() {
                                view! {
                                    <div class="pl-collab-empty">
                                        <Icon icon=IconName::Detail size=IconSize::Xl2 color="fg.subtle" />
                                        <p>"No forms yet. Create one to collect requests from anyone, even people without a Planio account."</p>
                                    </div>
                                }
                                .into_any()
                            } else {
                                view! {
                                    <div class="pl-forms__list">
                                        {list.into_iter().map(|f| view! { <FormCard form=f on_open=Callback::new(move |id| open_form(Some(id))) /> }).collect_view()}
                                    </div>
                                }
                                .into_any()
                            }}
                        }
                        .into_any(),
                    }
                })}
            </Suspense>
        </div>
    }
}

#[component]
fn FormCard(form: FormRow, on_open: Callback<String>) -> impl IntoView {
    let link = format!("{}{}", origin(), form.link);
    let id = form.id.clone();
    view! {
        <div class="pl-forms__card" data-testid="FormCard">
            <div class="pl-forms__card-main">
                <button type="button" class="pl-forms__card-title" on:click=move |_| on_open.run(id.clone())>
                    {form.title.clone()}
                </button>
                <div class="pl-collab-row">
                    {if form.is_enabled {
                        view! { <Badge palette=Palette::Green>"Accepting responses"</Badge> }.into_any()
                    } else {
                        view! { <Badge>"Off"</Badge> }.into_any()
                    }}
                    {form.members_only.then(|| view! { <Badge palette=Palette::Blue>"Members only"</Badge> })}
                    <span class="pl-collab-muted pl-text--sm">
                        {format!("{} field{} · {} submission{}", form.fields.len(), if form.fields.len() == 1 { "" } else { "s" },
                            form.submission_count, if form.submission_count == 1 { "" } else { "s" })}
                    </span>
                </div>
            </div>
            <div class="pl-collab-row">
                <IconButton label="Copy form link" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| copy_text(&link, "The form link was copied to your clipboard.")>
                    <Icon icon=IconName::Link size=IconSize::Sm />
                </IconButton>
                <a class="pl-text-link pl-text--sm" href=form.link.clone() target="_blank" rel="noopener">"Open"</a>
            </div>
        </div>
    }
}

/// One form: settings + fields (Edit), Preview and Submissions.
#[component]
fn FormEditor(form: FormRow, on_back: Callback<()>, on_changed: Callback<()>) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let draft = RwSignal::new(form.clone());
    let saved = RwSignal::new(form.clone());
    let tab = RwSignal::new("edit");
    let saving = RwSignal::new(false);
    let project_id = form.project_id.clone();
    let sections = Resource::new(move || (), {
        let p = project_id.clone();
        move |_| {
            let p = p.clone();
            async move {
                fetch::<Connection<Named>>(
                    q::PROJECT_SECTIONS,
                    "projectTaskSections",
                    json!({ "p": p }),
                )
                .await
                .map(Connection::into_nodes)
                .unwrap_or_default()
            }
        }
    });
    let tags = Resource::new(
        move || g.workspace_id(),
        |ws| async move {
            match ws {
                Some(w) => {
                    fetch::<Vec<Named>>(q::WORKSPACE_TAGS, "workspaceTags", json!({ "w": w }))
                        .await
                        .unwrap_or_default()
                }
                None => vec![],
            }
        },
    );
    let dirty = Signal::derive(move || draft.with(|d| saved.with(|s| d != s)));
    let persist = move |f: FormRow, quiet: bool| {
        saving.set(true);
        spawn_local(async move {
            match fetch::<FormRow>(
                q::UPDATE_FORM,
                "updateIntakeForm",
                json!({ "i": form_vars(&f) }),
            )
            .await
            {
                Ok(f) => {
                    saved.set(f.clone());
                    draft.set(f);
                    if !quiet {
                        toasts.success("", "The form was saved.");
                    }
                    on_changed.run(());
                }
                Err(e) => {
                    // Roll back toggles; keep unsaved field edits.
                    draft.update(|d| {
                        let s = saved.get_untracked();
                        d.is_enabled = s.is_enabled;
                        d.members_only = s.members_only;
                    });
                    toasts.error("Couldn't save the form", e);
                }
            }
            saving.set(false);
        });
    };
    let toggle = move |enabled: Option<bool>, members: Option<bool>| {
        // Optimistic: flip now, save only the switch (other edits stay drafts).
        let mut f = saved.get_untracked();
        if let Some(v) = enabled {
            f.is_enabled = v;
            draft.update(|d| d.is_enabled = v);
        }
        if let Some(v) = members {
            f.members_only = v;
            draft.update(|d| d.members_only = v);
        }
        persist(f, true);
    };
    let delete = move || {
        #[cfg(feature = "hydrate")]
        if !window()
            .confirm_with_message("Delete this form and its submission log? Tasks it created stay.")
            .unwrap_or(false)
        {
            return;
        }
        let id = draft.get_untracked().id;
        spawn_local(async move {
            match fetch::<Value>(q::DELETE_FORM, "deleteIntakeForm", json!({ "id": id })).await {
                Ok(_) => {
                    on_changed.run(());
                    on_back.run(());
                }
                Err(e) => {
                    toasts.error("Couldn't delete the form", e);
                }
            }
        });
    };
    let link = Signal::derive(move || format!("{}{}", origin(), draft.with(|d| d.link.clone())));
    view! {
        <div class="pl-form-editor" data-testid="FormEditor">
            <div class="pl-form-editor__top">
                <Button size=ButtonSize::Xs variant=ButtonVariant::Ghost on:click=move |_| on_back.run(())>
                    <Icon icon=IconName::ChevronLeft size=IconSize::Xs />
                    "All forms"
                </Button>
                <span class="pl-form-editor__name">{move || draft.with(|d| d.title.clone())}</span>
                <span class="pl-flex-1"></span>
                <span class="pl-form-editor__switch">
                    <Switch
                        checked=Signal::derive(move || draft.with(|d| d.is_enabled))
                        label="Accepting responses"
                        on_change=Callback::new(move |v| toggle(Some(v), None))
                    />
                    <span aria-hidden="true">"Accepting responses"</span>
                </span>
                <span class="pl-form-editor__switch">
                    <Switch
                        checked=Signal::derive(move || draft.with(|d| d.members_only))
                        label="Members only"
                        on_change=Callback::new(move |v| toggle(None, Some(v)))
                    />
                    <span aria-hidden="true">"Members only"</span>
                </span>
            </div>
            <div class="pl-form-editor__link">
                <Icon icon=IconName::Link size=IconSize::Sm color="fg.muted" />
                <code class="pl-truncate">{move || link.get()}</code>
                <Button size=ButtonSize::Xs variant=ButtonVariant::Outline on:click=move |_| copy_text(&link.get_untracked(), "The form link was copied to your clipboard.")>"Copy link"</Button>
                <a class="pl-text-link pl-text--sm" href=move || draft.with(|d| d.link.clone()) target="_blank" rel="noopener">"Open"</a>
            </div>
            <div class="pl-form-editor__tabs" role="tablist">
                {[("edit", "Edit"), ("preview", "Preview"), ("submissions", "Submissions")]
                    .into_iter()
                    .map(|(id, label)| view! {
                        <button
                            type="button"
                            role="tab"
                            class="pl-form-editor__tab"
                            aria-selected=move || (tab.get() == id).to_string()
                            data-selected=move || (tab.get() == id).then_some("")
                            on:click=move |_| tab.set(id)
                        >
                            {label}
                            {(id == "submissions").then(|| view! { <span class="pl-form-editor__count">{move || saved.with(|s| s.submission_count)}</span> })}
                        </button>
                    })
                    .collect_view()}
            </div>
            {move || match tab.get() {
                "preview" => view! {
                    <div class="pl-public-form pl-public-form--preview">
                        <PublicFormBody
                            form=Signal::derive(move || {
                                let d = draft.get();
                                PublicForm {
                                    id: d.id.clone(),
                                    title: d.title.clone(),
                                    description: d.description.clone(),
                                    members_only: d.members_only,
                                    available: true,
                                    confirmation_message: d.confirmation_message.clone(),
                                    captcha_provider: String::new(),
                                    captcha_site_key: String::new(),
                                    fields: d.fields.clone(),
                                }
                            })
                            preview=true
                        />
                    </div>
                }
                .into_any(),
                "submissions" => view! { <Submissions form_id=draft.get_untracked().id project_id=draft.get_untracked().project_id on_new=Callback::new(move |_| on_changed.run(())) /> }.into_any(),
                _ => view! {
                    <div class="pl-form-editor__grid">
                        <section class="pl-form-editor__settings">
                            <label class="pl-collab-label" for="pl-form-title">"Title"</label>
                            <input id="pl-form-title" class="pl-input pl-input--sm" prop:value=move || draft.with(|d| d.title.clone())
                                on:input=move |ev| draft.update(|d| d.title = event_target_value(&ev)) />
                            <label class="pl-collab-label" for="pl-form-desc">"Description"</label>
                            <textarea id="pl-form-desc" class="pl-textarea pl-textarea--sm" rows="3" prop:value=move || draft.with(|d| d.description.clone())
                                on:input=move |ev| draft.update(|d| d.description = event_target_value(&ev))></textarea>
                            <label class="pl-collab-label" for="pl-form-thanks">"Confirmation message"</label>
                            <textarea id="pl-form-thanks" class="pl-textarea pl-textarea--sm" rows="2" prop:value=move || draft.with(|d| d.confirmation_message.clone())
                                on:input=move |ev| draft.update(|d| d.confirmation_message = event_target_value(&ev))></textarea>
                            <h3 class="pl-collab-subtitle">"New tasks"</h3>
                            <label class="pl-collab-label" for="pl-form-section">"Section"</label>
                            <Suspense fallback=|| ()>
                                {move || Suspend::new(async move {
                                    let list = sections.await;
                                    view! {
                                        <select id="pl-form-section" class="pl-collab-select"
                                            on:change=move |ev| { let v = event_target_value(&ev); draft.update(|d| d.section_id = (!v.is_empty()).then_some(v)); }>
                                            <option value="" selected=move || draft.with(|d| d.section_id.is_none())>"First section"</option>
                                            {list.into_iter().map(|s| {
                                                let sid = s.id.clone();
                                                view! { <option value=s.id.clone() selected=move || draft.with(|d| d.section_id.as_deref() == Some(sid.as_str()))>{s.name.clone()}</option> }
                                            }).collect_view()}
                                        </select>
                                    }
                                })}
                            </Suspense>
                            <label class="pl-collab-label" for="pl-form-assignee">"Assignee"</label>
                            <select id="pl-form-assignee" class="pl-collab-select"
                                on:change=move |ev| { let v = event_target_value(&ev); draft.update(|d| d.assignee_id = (!v.is_empty()).then_some(v)); }>
                                <option value="" selected=move || draft.with(|d| d.assignee_id.is_none())>"Nobody"</option>
                                {move || g.teammates.all().into_iter().map(|t| {
                                    let tid = t.id.clone();
                                    view! { <option value=t.id.clone() selected=move || draft.with(|d| d.assignee_id.as_deref() == Some(tid.as_str()))>{t.name.clone()}</option> }
                                }).collect_view()}
                            </select>
                            <span class="pl-collab-label">"Tags"</span>
                            <Suspense fallback=|| ()>
                                {move || Suspend::new(async move {
                                    let list = tags.await;
                                    view! {
                                        <div class="pl-form-editor__tags">
                                            {list.into_iter().map(|t| {
                                                let (tid, tid2) = (t.id.clone(), t.id.clone());
                                                view! {
                                                    <Checkbox
                                                        size="sm"
                                                        checked=Signal::derive(move || draft.with(|d| d.tag_ids.contains(&tid)))
                                                        on_change=Callback::new(move |v: bool| draft.update(|d| {
                                                            d.tag_ids.retain(|x| *x != tid2);
                                                            if v { d.tag_ids.push(tid2.clone()); }
                                                        }))
                                                    >
                                                        {t.name.clone()}
                                                    </Checkbox>
                                                }
                                            }).collect_view()}
                                        </div>
                                    }
                                })}
                            </Suspense>
                        </section>
                        <section class="pl-form-editor__fields">
                            <FieldsEditor draft=draft />
                            <div class="pl-form-editor__actions">
                                <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost palette=Palette::Red on:click=move |_| delete()>"Delete form"</Button>
                                <span class="pl-flex-1"></span>
                                <Show when=move || dirty.get()>
                                    <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| draft.set(saved.get_untracked())>"Discard"</Button>
                                </Show>
                                <Button size=ButtonSize::Sm palette=Palette::Teal loading=saving disabled=Signal::derive(move || !dirty.get())
                                    on:click=move |_| persist(draft.get_untracked(), false)>
                                    "Save form"
                                </Button>
                            </div>
                        </section>
                    </div>
                }
                .into_any(),
            }}
        </div>
    }
}

/// The field list of the builder.
#[component]
fn FieldsEditor(draft: RwSignal<FormRow>) -> impl IntoView {
    let count = Memo::new(move |_| draft.with(|d| d.fields.len()));
    let set = move |i: usize, f: Box<dyn FnOnce(&mut Field)>| {
        draft.update(|d| {
            if let Some(x) = d.fields.get_mut(i) {
                f(x);
            }
        })
    };
    let add = move || {
        draft.update(|d| {
            d.fields.push(Field {
                id: String::new(),
                kind: "short_text".into(),
                label: format!("Question {}", d.fields.len() + 1),
                ..Default::default()
            })
        })
    };
    view! {
        <div class="pl-form-fields">
            <h3 class="pl-collab-subtitle">"Fields"</h3>
            <For each=move || 0..count.get() key=|i| *i let:i>
                {
                    let field = move || draft.with(|d| d.fields.get(i).cloned().unwrap_or_default());
                    let choice = move || matches!(field().kind.as_str(), "single_choice" | "multi_choice");
                    view! {
                        <div class="pl-form-field" data-testid="FormField">
                            <div class="pl-form-field__row">
                                <input class="pl-input pl-input--sm pl-form-field__label" aria-label="Field label" placeholder="Question"
                                    prop:value=move || field().label
                                    on:input=move |ev| { let v = event_target_value(&ev); set(i, Box::new(move |f| f.label = v)); } />
                                <select class="pl-collab-select" aria-label="Field type"
                                    on:change=move |ev| {
                                        let v = event_target_value(&ev);
                                        set(i, Box::new(move |f| {
                                            f.kind = v.clone();
                                            let ok = TARGETS.iter().any(|(t, _, kinds)| Some(*t) == f.map_to.as_deref() && kinds.contains(&v.as_str()));
                                            if !ok { f.map_to = None; }
                                        }));
                                    }>
                                    {KINDS.iter().map(|(k, label)| view! {
                                        <option value=*k selected=move || field().kind == *k>{*label}</option>
                                    }).collect_view()}
                                </select>
                                <IconButton label="Move up" variant=ButtonVariant::Ghost size=ButtonSize::Xs disabled=Signal::derive(move || i == 0)
                                    on:click=move |_| draft.update(|d| if i > 0 { d.fields.swap(i, i - 1) })>
                                    <Icon icon=IconName::ChevronDown size=IconSize::Xs class="pl-rotate-180" />
                                </IconButton>
                                <IconButton label="Move down" variant=ButtonVariant::Ghost size=ButtonSize::Xs disabled=Signal::derive(move || i + 1 >= count.get())
                                    on:click=move |_| draft.update(|d| if i + 1 < d.fields.len() { d.fields.swap(i, i + 1) })>
                                    <Icon icon=IconName::ChevronDown size=IconSize::Xs />
                                </IconButton>
                                <IconButton label="Remove field" variant=ButtonVariant::Ghost size=ButtonSize::Xs
                                    on:click=move |_| draft.update(|d| { if i < d.fields.len() { d.fields.remove(i); } })>
                                    <Icon icon=IconName::Trash size=IconSize::Xs />
                                </IconButton>
                            </div>
                            <div class="pl-form-field__row">
                                <input class="pl-input pl-input--sm pl-flex-1" aria-label="Help text" placeholder="Help text (optional)"
                                    prop:value=move || field().help
                                    on:input=move |ev| { let v = event_target_value(&ev); set(i, Box::new(move |f| f.help = v)); } />
                                <label class="pl-form-field__map">
                                    <span class="pl-collab-label">"Fills"</span>
                                    <select class="pl-collab-select" aria-label="Maps to"
                                        on:change=move |ev| { let v = event_target_value(&ev); set(i, Box::new(move |f| f.map_to = (!v.is_empty()).then_some(v))); }>
                                        {move || {
                                            let f = field();
                                            TARGETS.iter().filter(|(_, _, kinds)| kinds.contains(&f.kind.as_str())).map(|(t, label, _)| {
                                                let t = *t;
                                                view! { <option value=t selected=move || field().map_to.as_deref().unwrap_or_default() == t>{*label}</option> }
                                            }).collect_view()
                                        }}
                                    </select>
                                </label>
                                <Checkbox size="sm" checked=Signal::derive(move || field().required)
                                    on_change=Callback::new(move |v: bool| set(i, Box::new(move |f| f.required = v)))>
                                    "Required"
                                </Checkbox>
                            </div>
                            <Show when=choice>
                                <textarea class="pl-textarea pl-textarea--sm" rows="3" aria-label="Choices, one per line" placeholder="One choice per line"
                                    prop:value=move || field().options.join("\n")
                                    on:input=move |ev| {
                                        let v = event_target_value(&ev);
                                        set(i, Box::new(move |f| f.options = v.lines().map(str::to_owned).collect()));
                                    }></textarea>
                            </Show>
                        </div>
                    }
                }
            </For>
            <Button size=ButtonSize::Sm variant=ButtonVariant::Outline on:click=move |_| add()>
                <Icon icon=IconName::Plus size=IconSize::Xs />
                "Add field"
            </Button>
            <p class="pl-settings__hint">
                "Answers not mapped to a task field are listed in the task description. Uploaded files become attachments."
            </p>
        </div>
    }
}

#[component]
fn Submissions(form_id: String, project_id: String, on_new: Callback<()>) -> impl IntoView {
    let refresh = RwSignal::new(0u32);
    let id = StoredValue::new(form_id);
    let rows = Resource::new(
        move || (id.get_value(), refresh.get()),
        |(f, _)| async move {
            fetch::<Vec<SubmissionRow>>(
                q::FORM_SUBMISSIONS,
                "intakeFormSubmissions",
                json!({ "f": f }),
            )
            .await
        },
    );
    use_subscription::<Value, _, _>(
        q::FORM_SUBMITTED,
        move || Some(json!({ "f": id.get_value() })),
        move |_| {
            refresh.update(|n| *n += 1);
            on_new.run(());
        },
    );
    view! {
        <Suspense fallback=|| view! { <div class="pl-collab-loading"><Spinner size=SpinnerSize::Sm /></div> }>
            {move || {
                let project_id = project_id.clone();
                Suspend::new(async move {
                    let list = rows.await.unwrap_or_default();
                    if list.is_empty() {
                        return view! { <div class="pl-collab-empty"><p>"No submissions yet. Share the link to start collecting requests."</p></div> }.into_any();
                    }
                    view! {
                        <div class="pl-collab-table pl-form-submissions" data-testid="FormSubmissions">
                            {list.into_iter().map(|s| {
                                let task = s.task_id.clone().map(|t| format!("/projects/{project_id}/task/{t}"));
                                view! {
                                    <div class="pl-collab-table__row pl-form-submissions__row">
                                        <span class="pl-form-submissions__when">{when(&s.created_at)}</span>
                                        <span class="pl-form-submissions__who pl-truncate">{if s.submitter_email.is_empty() { "—".to_owned() } else { s.submitter_email.clone() }}</span>
                                        <span class="pl-form-submissions__answers">
                                            {s.answers.iter().take(4).map(|a| {
                                                let mut v = a.value.clone();
                                                if !a.files.is_empty() { v = format!("{v} 📎 {}", a.files.join(", ")); }
                                                view! { <span><b>{format!("{}: ", a.label)}</b>{v}</span> }
                                            }).collect_view()}
                                        </span>
                                        {task.map(|href| view! { <a class="pl-text-link pl-text--sm" href=href>"Open task"</a> })}
                                    </div>
                                }
                            }).collect_view()}
                        </div>
                    }
                    .into_any()
                })
            }}
        </Suspense>
    }
}

/// The fields of a public form (also the builder's preview).
#[component]
fn PublicFormBody(
    #[prop(into)] form: Signal<PublicForm>,
    #[prop(optional)] preview: bool,
) -> impl IntoView {
    let field_view = move |f: Field| {
        let name = format!("f_{}", f.id);
        let input_id = format!("pl-f-{}", f.id);
        let control = match f.kind.as_str() {
            "long_text" => view! { <textarea id=input_id.clone() name=name class="pl-textarea" rows="4" required=f.required></textarea> }.into_any(),
            "number" => view! { <input id=input_id.clone() name=name class="pl-input" type="number" step="any" required=f.required /> }.into_any(),
            "date" => view! { <input id=input_id.clone() name=name class="pl-input" type="date" required=f.required /> }.into_any(),
            "email" => view! { <input id=input_id.clone() name=name class="pl-input" type="email" autocomplete="email" required=f.required /> }.into_any(),
            "file" => view! { <input id=input_id.clone() name=format!("file_{}", f.id) class="pl-public-form__file" type="file" required=f.required /> }.into_any(),
            "single_choice" => view! {
                <div class="pl-public-form__choices" role="radiogroup">
                    {f.options.iter().map(|o| view! {
                        <label class="pl-public-form__choice"><input type="radio" name=name.clone() value=o.clone() required=f.required />{o.clone()}</label>
                    }).collect_view()}
                </div>
            }.into_any(),
            "multi_choice" => view! {
                <div class="pl-public-form__choices">
                    {f.options.iter().map(|o| view! {
                        <label class="pl-public-form__choice"><input type="checkbox" name=name.clone() value=o.clone() />{o.clone()}</label>
                    }).collect_view()}
                </div>
            }.into_any(),
            _ => view! { <input id=input_id.clone() name=name class="pl-input" type="text" maxlength="500" required=f.required /> }.into_any(),
        };
        view! {
            <div class="pl-public-form__field">
                <label class="pl-public-form__label" for=input_id>
                    {f.label.clone()}
                    {f.required.then(|| view! { <span class="pl-public-form__required" aria-hidden="true">" *"</span> })}
                </label>
                {(!f.help.is_empty()).then(|| view! { <p class="pl-public-form__help">{f.help.clone()}</p> })}
                {control}
            </div>
        }
    };
    view! {
        <div class="pl-public-form__card">
            <h1 class="pl-public-form__title">{move || form.with(|f| f.title.clone())}</h1>
            <p class="pl-public-form__description">{move || form.with(|f| f.description.clone())}</p>
            <form
                class="pl-public-form__form"
                method="post"
                enctype="multipart/form-data"
                action=move || format!("/api/forms/{}/submit", form.with(|f| f.id.clone()))
                on:submit=move |ev| {
                    if preview {
                        ev.prevent_default();
                    }
                }
            >
                {move || form.get().fields.into_iter().map(field_view).collect_view()}
                // Honeypot: off-screen, skipped by keyboard and autofill.
                <div class="pl-public-form__hp" aria-hidden="true">
                    <label>"Website" <input type="text" name="website" tabindex="-1" autocomplete="off" /></label>
                </div>
                {move || {
                    let f = form.get();
                    match f.captcha_provider.as_str() {
                        "hcaptcha" => Some(view! {
                            <div class="h-captcha" data-sitekey=f.captcha_site_key.clone()></div>
                            <leptos_meta::Script src="https://js.hcaptcha.com/1/api.js" async_="true" defer="true" />
                        }.into_any()),
                        "turnstile" => Some(view! {
                            <div class="cf-turnstile" data-sitekey=f.captcha_site_key.clone()></div>
                            <leptos_meta::Script src="https://challenges.cloudflare.com/turnstile/v0/api.js" async_="true" defer="true" />
                        }.into_any()),
                        _ => None,
                    }
                }}
                <div class="pl-public-form__submit">
                    <button type="submit" class="pl-button pl-button--solid pl-button--teal pl-button--md" disabled=preview>
                        {if preview { "Submit (preview)" } else { "Submit" }}
                    </button>
                </div>
            </form>
        </div>
    }
}

async fn fetch_public(id: String) -> Result<PublicForm, String> {
    fetch::<PublicForm>(q::PUBLIC_FORM, "publicIntakeForm", json!({ "id": id })).await
}

/// `/forms/:formId`: the public form (no sign-in needed).
#[component]
pub fn PublicFormPage() -> impl IntoView {
    let params = use_params_map();
    let query = use_query_map();
    let session = crate::auth::use_session();
    let id = Memo::new(move |_| params.with(|p| p.get("formId")).unwrap_or_default());
    let form = Resource::new(move || id.get(), fetch_public);
    view! {
        <div class="pl-public-form" data-testid="PublicForm">
            <Suspense fallback=|| view! { <div class="pl-public-form__card"><Spinner /></div> }>
                {move || Suspend::new(async move {
                    let f = match form.await {
                        Ok(f) => f,
                        Err(_) => return view! {
                            <leptos_meta::Title text="Form not found | Planio" />
                            <div class="pl-public-form__card"><h1 class="pl-public-form__title">"Form not found"</h1>
                            <p>"This link doesn't lead to a form."</p></div>
                        }.into_any(),
                    };
                    let title = format!("{} | Planio", f.title);
                    if !f.available {
                        return view! {
                            <leptos_meta::Title text=title />
                            <div class="pl-public-form__card">
                                <h1 class="pl-public-form__title">{f.title.clone()}</h1>
                                <p>"This form isn't accepting responses right now."</p>
                            </div>
                        }.into_any();
                    }
                    if f.members_only && !session.signed_in.get_untracked() {
                        let next = format!("/login?next={}", crate::auth::urlencode(&format!("/forms/{}", f.id)));
                        return view! {
                            <leptos_meta::Title text=title />
                            <div class="pl-public-form__card">
                                <h1 class="pl-public-form__title">{f.title.clone()}</h1>
                                <p>"Only members of this workspace can fill in this form."</p>
                                <a class="pl-button pl-button--solid pl-button--teal pl-button--md" href=next>"Sign in"</a>
                            </div>
                        }.into_any();
                    }
                    let error = query.with_untracked(|q| q.get("error"));
                    view! {
                        <leptos_meta::Title text=title />
                        {error.map(|e| view! { <div class="pl-public-form__error" role="alert">{e}</div> })}
                        <PublicFormBody form=Signal::derive(move || f.clone()) />
                    }
                    .into_any()
                })}
            </Suspense>
            <a class="pl-public-form__brand" href="/" aria-label="Planio"><Logo /></a>
        </div>
    }
}

/// `/forms/:formId/thanks`.
#[component]
pub fn FormThanksPage() -> impl IntoView {
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|p| p.get("formId")).unwrap_or_default());
    let form = Resource::new(move || id.get(), fetch_public);
    view! {
        <div class="pl-public-form" data-testid="FormThanks">
            <Suspense fallback=|| view! { <div class="pl-public-form__card"><Spinner /></div> }>
                {move || Suspend::new(async move {
                    let f = form.await.unwrap_or_default();
                    let message = if f.confirmation_message.trim().is_empty() {
                        "Thanks! Your response was submitted.".to_owned()
                    } else {
                        f.confirmation_message.clone()
                    };
                    view! {
                        <leptos_meta::Title text="Thanks | Planio" />
                        <div class="pl-public-form__card pl-public-form__card--thanks">
                            <Icon icon=IconName::CheckCircleFilled size=IconSize::Xl2 color="teal.500" />
                            <h1 class="pl-public-form__title">{f.title.clone()}</h1>
                            <p class="pl-public-form__description">{message}</p>
                            <a class="pl-text-link" href=format!("/forms/{}", id.get_untracked())>"Submit another response"</a>
                        </div>
                    }
                })}
            </Suspense>
            <a class="pl-public-form__brand" href="/" aria-label="Planio"><Logo /></a>
        </div>
    }
}
