//! Task detail footer: the comment composer (rich text, attachments) and the
//! collaborators row.

use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::JsValue;

use super::{
    Ctx,
    attachments::{AttachMenu, Upload, UploadingBox, upload_files},
    data::Cmd,
    form::{teammate_items, teammate_of},
    search::{SearchList, search_keydown},
    use_click_outside,
};
use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName,
        IconSize, Palette, Placement, Tooltip, TooltipSize,
    },
    features::{
        editor::{
            AtMentionButton, Editor, EditorHandle, EditorPlaceholder, EmojiButton, FormatButton,
            default_doc, is_doc_empty,
        },
        file_viewer::{file_icon, kind_from_name},
    },
};

#[component]
pub fn Footer() -> impl IntoView {
    view! {
        <div class="pl-td-footer">
            <Comment />
            <Collaborators />
        </div>
    }
}

/// A file picked in the composer, uploaded when the comment is posted.
#[derive(Clone)]
struct Draft {
    key: u64,
    name: String,
    file: SendWrapper<JsValue>,
}

/// The comment composer.
#[component]
fn Comment() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let me = move || teammate_of(cmd, &cmd.g.me_id().unwrap_or_default());
    let focused = RwSignal::new(false);
    let container = NodeRef::<html::Div>::new();
    use_click_outside(container, move || focused.set(false));
    let handle = EditorHandle::new();
    let empty_doc = Signal::derive(default_doc);
    let drafts = RwSignal::new(Vec::<Draft>::new());
    let next_key = StoredValue::new(1u64);
    let uploads = RwSignal::new(Vec::<Upload>::new());
    let busy = Signal::derive(move || !uploads.with(Vec::is_empty));
    let has_files = Signal::derive(move || !drafts.with(Vec::is_empty) || busy.get());

    // A different task: start over.
    Effect::new(move |prev: Option<String>| {
        let id = ctx.task_id.get();
        if prev.is_some_and(|p| p != id) {
            drafts.set(Vec::new());
            handle.clear();
        }
        id
    });

    let attach = Callback::new(move |files: Vec<JsValue>| {
        focused.set(true);
        drafts.update(|d| {
            for f in files {
                let key = next_key.get_value();
                next_key.set_value(key + 1);
                #[cfg(feature = "hydrate")]
                let name = crate::features::editor::bindings::pl_file_name(&f);
                #[cfg(not(feature = "hydrate"))]
                let name = String::new();
                d.push(Draft {
                    key,
                    name,
                    file: SendWrapper::new(f),
                });
            }
        });
    });

    let post = move || {
        if busy.get_untracked() {
            return;
        }
        handle.flush();
        let doc = handle.doc();
        let task_id = ctx.task_id.get_untracked();
        let text_empty = is_doc_empty(&doc);
        let files: Vec<JsValue> = drafts
            .get_untracked()
            .into_iter()
            .map(|d| (*d.file).clone())
            .collect();
        if text_empty && files.is_empty() {
            return;
        }
        let description = if text_empty {
            serde_json::json!({ "type": "doc", "content": [] })
        } else {
            doc
        };
        if files.is_empty() {
            cmd.add_feed(&task_id, description, |_| {});
        } else {
            // Post the comment, then upload its files (progress shown in the composer).
            let project_id = ctx.first_project_id();
            cmd.add_feed(&task_id.clone(), description, move |feed| {
                let fid = feed.id.clone();
                upload_files(
                    cmd,
                    task_id,
                    fid.clone(),
                    project_id,
                    files,
                    uploads,
                    move |ids| {
                        // Other tabs get the files through `taskFileCreated` (sent by the upload).
                        if ids.is_empty() && !feed_has_text_id(cmd, &fid) {
                            cmd.delete_feed_silently(&fid);
                        }
                    },
                );
            });
            drafts.set(Vec::new());
        }
        handle.clear();
        focused.set(false);
        handle.blur();
        ctx.scroll_to_bottom();
    };

    view! {
        <div class="pl-td-comment">
            <div class="pl-td-comment__avatar">
                {move || {
                    let (name, image) = me().map(|t| (t.0, t.1)).unwrap_or_default();
                    view! { <Avatar name=name src=image size=AvatarSize::Xs /> }
                }}
            </div>
            <div
                node_ref=container
                class="pl-td-comment__box"
                data-focused=move || focused.get().then_some("")
                on:focusin=move |_| focused.set(true)
                on:click=move |_| {
                    if !handle.focused.get_untracked() {
                        handle.focus();
                    }
                }
            >
                <Editor value=empty_doc handle=handle />
                <EditorPlaceholder
                    handle=handle
                    text="Ask a question or post an update..."
                    hidden=Signal::derive(move || focused.get() || has_files.get())
                    class="pl-td-comment__placeholder"
                />
                <Show when=move || has_files.get()>
                    <div class="pl-td-comment__files">
                        <For each=move || drafts.get() key=|d| d.key let:d>
                            {
                                let key = d.key;
                                let icon = file_icon(kind_from_name(&d.name));
                                view! {
                                    <div class="pl-file-box pl-file-box--draft" title=d.name.clone()>
                                        <Icon icon=icon color="fg.muted" size=IconSize::Xl2 />
                                        <div class="pl-file-box__text">
                                            <p class="pl-file-box__name">{d.name.clone()}</p>
                                            <span class="pl-file-box__meta">"Attached when you comment"</span>
                                        </div>
                                        <span
                                            class="pl-td-clear"
                                            role="button"
                                            aria-label="Remove file"
                                            on:click=move |ev| {
                                                ev.stop_propagation();
                                                drafts.update(|v| v.retain(|x| x.key != key));
                                            }
                                        >
                                            <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                                        </span>
                                    </div>
                                }
                            }
                        </For>
                        <For each=move || uploads.get() key=|u| u.key let:u>
                            {
                                let key = u.key;
                                let progress = Signal::derive(move || {
                                    uploads.with(|v| v.iter().find(|x| x.key == key).map(|x| x.progress)).unwrap_or(100)
                                });
                                view! { <UploadingBox name=u.name.clone() progress=progress /> }
                            }
                        </For>
                    </div>
                </Show>
                <div class="pl-td-comment__toolbar" data-open=move || focused.get().then_some("")>
                    <div class="pl-td-comment__tools">
                        <FormatButton handle=handle />
                        <AtMentionButton handle=handle />
                        <EmojiButton handle=handle />
                        <AttachMenu
                            label="Attach a file or paste an image."
                            placement=Placement::TopStart
                            on_files=attach
                        >
                            <IconButton label="Attachment button" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                                <Icon icon=IconName::Attach color="fg.muted" />
                            </IconButton>
                        </AttachMenu>
                    </div>
                    <Button
                        palette=Palette::Teal
                        size=ButtonSize::Sm
                        class="pl-td-comment__post"
                        loading=busy
                        on:click=move |ev| {
                            ev.stop_propagation();
                            post();
                        }
                    >
                        "Comment"
                    </Button>
                </div>
            </div>
        </div>
    }
}

fn feed_has_text_id(cmd: Cmd, feed_id: &str) -> bool {
    cmd.e.task_feeds.with(feed_id, |f| {
        f.is_some_and(|f| super::data::feed_has_text(&f.description))
    })
}

/// The collaborators row.
#[component]
fn Collaborators() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let editing = RwSignal::new(false);
    let ids = Memo::new(move |_| {
        let id = ctx.task_id.get();
        cmd.e
            .task_collaborators
            .all()
            .into_iter()
            .filter(|c| c.task_id == id)
            .map(|c| c.teammate_id)
            .collect::<Vec<_>>()
    });
    let me_in = move || ids.with(|v| v.contains(&cmd.me_id()));
    view! {
        <div class="pl-td-collaborators">
            <span class="pl-td-collaborators__label">"Collaborators"</span>
            {move || {
                if editing.get() {
                    view! { <CollaboratorInput ids=ids on_close=Callback::new(move |_| editing.set(false)) /> }.into_any()
                } else {
                    view! {
                        <div class="pl-td-collaborators__avatars">
                            <For each=move || ids.get() key=|id| id.clone() let:id>
                                {
                                    let (name, image, _) = teammate_of(cmd, &id).unwrap_or_default();
                                    view! {
                                        <Tooltip content=name.clone() size=TooltipSize::Sm open_delay=300>
                                            <Avatar name=name src=image size=AvatarSize::Xs />
                                        </Tooltip>
                                    }
                                }
                            </For>
                            <IconButton
                                label="add collaborators"
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Sm
                                on:click=move |_| editing.set(true)
                            >
                                <Icon icon=IconName::Plus color="fg.muted" />
                            </IconButton>
                        </div>
                        <div class="pl-td-collaborators__leave">
                            <Tooltip content="Stop getting notifications about activity on this task." size=TooltipSize::Md>
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Xs
                                    class="pl-td-leave"
                                    disabled=Signal::derive(move || !me_in())
                                    on:click=move |_| cmd.remove_collaborator(&ctx.task_id.get_untracked(), &cmd.me_id())
                                >
                                    <Icon icon=IconName::Bell size=IconSize::Xs inherit=true />
                                    "Leave task"
                                </Button>
                            </Tooltip>
                        </div>
                    }
                        .into_any()
                }
            }}
        </div>
    }
}

/// Chips of the collaborators + a teammate search.
#[component]
fn CollaboratorInput(ids: Memo<Vec<String>>, on_close: Callback<()>) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let query = RwSignal::new(String::new());
    let index = RwSignal::new(0usize);
    let input = NodeRef::<html::Input>::new();
    let boxed = NodeRef::<html::Div>::new();
    use_click_outside(boxed, move || on_close.run(()));
    let items = Signal::derive(move || {
        if query.with(|q| q.trim().is_empty()) {
            return Vec::new();
        }
        teammate_items(cmd, &query.get(), &ids.get())
    });
    let open = Signal::derive(move || !query.with(|q| q.trim().is_empty()));
    Effect::new(move |_| {
        if let Some(el) = input.get() {
            let _ = el.focus();
        }
    });
    let select = Callback::new(move |id: String| {
        query.set(String::new());
        cmd.add_collaborator(&ctx.task_id.get_untracked(), &id);
    });
    view! {
        <div node_ref=boxed class="pl-td-collab-input" on:click=move |_| {
            if let Some(el) = input.get_untracked() {
                let _ = el.focus();
            }
        }>
            <For each=move || ids.get() key=|id| id.clone() let:id>
                {
                    let (name, image, _) = teammate_of(cmd, &id).unwrap_or_default();
                    let tid = id.clone();
                    view! {
                        <span class="pl-assignee-chip">
                            <Avatar name=name.clone() src=image size=AvatarSize::Xs />
                            <span class="pl-assignee-chip__name">{name}</span>
                            <span
                                class="pl-assignee-chip__x"
                                role="button"
                                aria-label="Remove collaborator"
                                on:click=move |ev| {
                                    ev.stop_propagation();
                                    cmd.remove_collaborator(&ctx.task_id.get_untracked(), &tid);
                                }
                            >
                                <Icon icon=IconName::X color="fg.muted" size=IconSize::Sm />
                            </span>
                        </span>
                    }
                }
            </For>
            <input
                node_ref=input
                class="pl-td-collab-input__input"
                placeholder="Name or email"
                prop:value=move || query.get()
                on:input=move |ev| {
                    query.set(event_target_value(&ev));
                    index.set(0);
                }
                on:keydown=move |ev| {
                    search_keydown(&ev, &items.get_untracked(), index, select, move || on_close.run(()));
                }
            />
            <SearchList
                anchor=input
                open=open
                items=items
                index=index
                on_select=select
                placement=Placement::TopStart
                empty_text="No teammates found"
            />
        </div>
    }
}
