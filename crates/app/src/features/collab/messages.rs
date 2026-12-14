//! The workspace page's Messages tab (`/workspaces/:id/messages`,
//! `?thread=<id>` selects a thread): workspace-wide threads with a title and a
//! rich-text body (the shared editor, @mentions included), replies, likes and
//! editing your own messages. Images pasted or dropped into the composer, a
//! reply or an edit are uploaded as message images of the workspace
//! ([`InlineImages::Workspace`]) and shown inline; only workspace members can
//! load them. Live over `workspaceMessageChanged`; writes are optimistic.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_query_map;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    CollabState,
    common::{Empty, fetch, mutate, person_name},
    graphql as q,
    model::{Message, MessageEvent, is_admin},
};
use crate::{
    components::ui::{
        AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, IconSize, Input,
        Palette, Spinner,
        dates::{format_created_at, tz_offset},
    },
    features::{
        editor::{
            AtMentionButton, Editor, EditorHandle, EditorPlaceholder, EmojiButton, InlineImages,
            RichText, default_doc, doc_text, is_doc_empty,
        },
        teammate::TeammateAvatar,
    },
    realtime::{request_id, use_subscription},
    state::global::GlobalState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Changed {
    workspace_message_changed: MessageEvent,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Thread {
    thread: Message,
    replies: Vec<Message>,
}

fn upsert(list: &mut Vec<Message>, m: Message) {
    if let Some(x) = list.iter_mut().find(|x| x.id == m.id) {
        *x = m;
    } else {
        list.push(m);
    }
}

/// The Messages tab.
#[component]
pub fn WorkspaceMessages() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let query = use_query_map();
    let navigate = crate::nav::stored_navigate();
    let threads = RwSignal::new(Vec::<Message>::new());
    let loaded = RwSignal::new(false);
    let replies = RwSignal::new(Vec::<Message>::new());
    let selected = Memo::new(move |_| query.with(|q| q.get("thread")));
    let composing = RwSignal::new(query.with_untracked(|q| q.get("new").is_some()));
    // Images pasted or dropped into any editor here belong to the workspace.
    provide_context(InlineImages::Workspace(Signal::derive(move || {
        g.workspace_id().unwrap_or_default()
    })));
    Effect::new(move |_| {
        if let Some(ws) = g.workspace_id() {
            spawn_local(async move {
                if let Ok(l) = fetch::<Vec<Message>>(
                    q::WORKSPACE_MESSAGES,
                    "workspaceMessages",
                    json!({ "workspaceId": ws }),
                )
                .await
                {
                    threads.set(l);
                }
                loaded.set(true);
            });
        }
    });
    Effect::new(move |_| {
        replies.set(Vec::new());
        if let Some(id) = selected.get() {
            spawn_local(async move {
                if let Ok(t) = fetch::<Thread>(
                    q::MESSAGE_THREAD,
                    "workspaceMessageThread",
                    json!({ "id": id }),
                )
                .await
                {
                    threads.update(|l| upsert(l, t.thread));
                    replies.set(t.replies);
                }
            });
        }
    });
    use_subscription::<Changed, _, _>(
        q::MESSAGE_CHANGED,
        move || {
            g.workspace_id()
                .map(|id| json!({ "workspaceId": id, "requestId": request_id() }))
        },
        move |d| {
            let ev = d.workspace_message_changed;
            let is_thread = ev.thread_id == ev.id;
            match (ev.message, ev.deleted) {
                (Some(m), false) if is_thread => {
                    threads.update(|l| upsert(l, m));
                    threads
                        .update(|l| l.sort_by(|a, b| b.last_activity_at.cmp(&a.last_activity_at)));
                }
                (Some(m), false) => {
                    if untrack(|| selected.get()).as_deref() == Some(ev.thread_id.as_str()) {
                        replies.update(|l| upsert(l, m));
                    }
                }
                _ if is_thread => threads.update(|l| l.retain(|x| x.id != ev.id)),
                _ => replies.update(|l| l.retain(|x| x.id != ev.id)),
            }
        },
    );
    let select = move |id: String| {
        composing.set(false);
        let ws = g.workspace_id().unwrap_or_default();
        navigate.with_value(|n| {
            n(
                &format!("/workspaces/{ws}/messages?thread={id}"),
                Default::default(),
            )
        });
    };
    let can_start = Signal::derive(move || {
        let r = cs.role.get();
        !r.is_empty() && r != "GUEST"
    });
    // Only the selected id (not the thread's content) re-renders the main pane,
    // so the reply composer survives likes and live updates.
    let current = Memo::new(move |_| {
        let id = selected.get()?;
        threads.with(|l| l.iter().any(|t| t.id == id)).then_some(id)
    });
    view! {
        <div class="pl-collab-messages" data-testid="WorkspaceMessages">
            <aside class="pl-collab-messages__list">
                <div class="pl-collab-messages__list-head">
                    <span class="pl-text pl-text--sm pl-text--medium">"Messages"</span>
                    <Show when=move || can_start.get()>
                        <Button size=ButtonSize::Xs palette=Palette::Teal on:click=move |_| composing.set(true)>
                            <Icon icon=IconName::Plus size=IconSize::Xs />
                            "New message"
                        </Button>
                    </Show>
                </div>
                {move || {
                    if !loaded.get() {
                        view! { <div class="pl-collab-loading"><Spinner /></div> }.into_any()
                    } else if threads.with(Vec::is_empty) {
                        view! { <p class="pl-text pl-text--sm pl-collab-muted" style="padding:var(--spacing-4)">"No messages yet."</p> }.into_any()
                    } else {
                        view! {
                            <For each=move || threads.get() key=|t| (t.id.clone(), t.updated_at.clone(), t.reply_count, t.like_teammate_ids.len()) let:t>
                                <ThreadItem
                                    thread=t
                                    selected=Signal::derive(move || selected.get())
                                    on_select=Callback::new(move |id: String| select(id))
                                />
                            </For>
                        }
                            .into_any()
                    }
                }}
            </aside>
            <section class="pl-collab-messages__main">
                {move || {
                    if composing.get() {
                        view! { <NewThread threads=threads composing=composing on_posted=Callback::new(move |id: String| select(id)) /> }.into_any()
                    } else if let Some(id) = current.get() {
                        view! { <ThreadView thread_id=id threads=threads replies=replies /> }.into_any()
                    } else if selected.get().is_some() && loaded.get() {
                        view! { <Empty icon=IconName::MessageRoundedDots text="This message was deleted." /> }.into_any()
                    } else {
                        view! {
                            <Empty icon=IconName::MessageRoundedDots text="Messages are for announcements and discussions with the whole workspace. Pick one, or start a new one." />
                        }
                            .into_any()
                    }
                }}
            </section>
        </div>
    }
}

#[component]
fn ThreadItem(
    thread: Message,
    #[prop(into)] selected: Signal<Option<String>>,
    #[prop(into)] on_select: Callback<String>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = thread.id.clone();
    let is_sel = {
        let id = id.clone();
        move || selected.get().as_deref() == Some(id.as_str())
    };
    let mentions_me = untrack(|| g.me_id()).is_some_and(|me| thread.mention_ids.contains(&me));
    let author = untrack(|| person_name(g, &thread.author_id));
    let preview: String = doc_text(&thread.body).chars().take(120).collect();
    view! {
        <button
            type="button"
            class="pl-collab-thread"
            data-selected=move || is_sel().then_some("")
            data-testid="MessageThread"
            on:click=move |_| on_select.run(id.clone())
        >
            <TeammateAvatar teammate_id=thread.author_id.clone() size=AvatarSize::Sm show_profile=false />
            <span class="pl-flex-col pl-flex-1" style="min-width:0;text-align:left">
                <span class="pl-text pl-text--sm pl-text--medium pl-truncate">{thread.title.clone()}</span>
                <span class="pl-text pl-text--xs pl-collab-muted pl-truncate">{preview}</span>
                <span class="pl-collab-thread__meta">
                    {author}
                    " · "
                    {format_created_at(&thread.last_activity_at, tz_offset())}
                    {(thread.reply_count > 0).then(|| format!(" · {} repl{}", thread.reply_count, if thread.reply_count == 1 { "y" } else { "ies" }))}
                    {mentions_me.then(|| view! { <span class="pl-collab-mention-badge">"@you"</span> })}
                </span>
            </span>
        </button>
    }
}

/// The compose box shared by new threads and replies.
#[component]
fn Composer(
    handle: EditorHandle,
    #[prop(into)] placeholder: String,
    #[prop(into)] busy: Signal<bool>,
    #[prop(into)] label: String,
    #[prop(into)] on_post: Callback<()>,
    #[prop(optional)] on_cancel: Option<Callback<()>>,
) -> impl IntoView {
    let empty = Signal::derive(default_doc);
    view! {
        <div class="pl-collab-composer pl-collab-composer--editor">
            <div class="pl-collab-composer__box" on:click=move |_| if !handle.focused.get_untracked() { handle.focus() }>
                <Editor value=empty handle=handle />
                <EditorPlaceholder handle=handle text=placeholder class="pl-collab-composer__placeholder" />
            </div>
            <div class="pl-collab-row">
                <AtMentionButton handle=handle />
                <EmojiButton handle=handle />
                <div class="pl-flex-1"></div>
                {on_cancel.map(|c| view! { <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost on:click=move |_| c.run(())>"Cancel"</Button> })}
                <Button size=ButtonSize::Sm palette=Palette::Teal loading=busy on:click=move |_| on_post.run(())>{label}</Button>
            </div>
        </div>
    }
}

#[component]
fn NewThread(
    threads: RwSignal<Vec<Message>>,
    composing: RwSignal<bool>,
    #[prop(into)] on_posted: Callback<String>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let title = RwSignal::new(String::new());
    let handle = EditorHandle::new();
    let busy = RwSignal::new(false);
    let post = move || {
        handle.flush();
        let body = handle.doc();
        let t = title.get_untracked().trim().to_owned();
        let Some(ws) = g.workspace_id() else { return };
        if t.is_empty() || is_doc_empty(&body) {
            crate::components::ui::use_toasts().error("Add a title and a message", "");
            return;
        }
        busy.set(true);
        // Optimistic: listed first right away.
        let now = chrono::Utc::now().to_rfc3339();
        let temp = Message {
            id: format!("tmp-{}", request_id()),
            workspace_id: ws.clone(),
            title: t.clone(),
            body: body.clone(),
            author_id: g.me_id().unwrap_or_default(),
            last_activity_at: now.clone(),
            created_at: now.clone(),
            updated_at: now,
            ..Default::default()
        };
        let temp_id = temp.id.clone();
        threads.update(|l| l.insert(0, temp));
        spawn_local(async move {
            let r = mutate::<Message>(
                q::CREATE_MESSAGE,
                "createWorkspaceMessage",
                json!({ "input": { "workspaceId": ws, "title": t, "body": body, "requestId": request_id() } }),
                "Couldn't post the message",
            )
            .await;
            busy.set(false);
            match r {
                Some(m) => {
                    let id = m.id.clone();
                    threads.update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == temp_id) {
                            *x = m;
                        }
                    });
                    title.set(String::new());
                    handle.clear();
                    on_posted.run(id);
                }
                None => threads.update(|l| l.retain(|x| x.id != temp_id)),
            }
        });
    };
    view! {
        <div class="pl-collab-thread-view" data-testid="NewMessage">
            <h3 class="pl-collab-section__title">"New message to the workspace"</h3>
            <Input value=title placeholder="Title" />
            <Composer
                handle=handle
                placeholder="Write your message… Type @ to mention someone."
                busy=busy
                label="Post"
                on_post=Callback::new(move |_| post())
                on_cancel=Callback::new(move |_| composing.set(false))
            />
        </div>
    }
}

/// Like / unlike optimistically.
fn toggle_like(list: RwSignal<Vec<Message>>, id: String, me: String) {
    let liked = list.with_untracked(|l| {
        l.iter()
            .find(|m| m.id == id)
            .is_some_and(|m| m.like_teammate_ids.contains(&me))
    });
    let before = list.get_untracked();
    list.update(|l| {
        if let Some(m) = l.iter_mut().find(|m| m.id == id) {
            if liked {
                m.like_teammate_ids.retain(|x| *x != me);
            } else {
                m.like_teammate_ids.push(me.clone());
            }
        }
    });
    spawn_local(async move {
        let r = mutate::<Message>(
            q::LIKE_MESSAGE,
            "likeWorkspaceMessage",
            json!({ "input": { "id": id, "liked": !liked, "requestId": request_id() } }),
            "Couldn't update the like",
        )
        .await;
        match r {
            Some(m) => list.update(|l| upsert(l, m)),
            None => list.set(before),
        }
    });
}

/// Delete optimistically.
fn delete_message(list: RwSignal<Vec<Message>>, id: String) {
    let before = list.get_untracked();
    list.update(|l| l.retain(|m| m.id != id));
    spawn_local(async move {
        let r = mutate::<Value>(
            q::DELETE_MESSAGE,
            "deleteWorkspaceMessage",
            json!({ "input": { "id": id, "requestId": request_id() } }),
            "Couldn't delete the message",
        )
        .await;
        if r.is_none() {
            list.set(before);
        }
    });
}

#[component]
fn MessageItem(
    message: Message,
    list: RwSignal<Vec<Message>>,
    #[prop(optional)] title: bool,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let cs = expect_context::<CollabState>();
    let me = untrack(|| g.me_id()).unwrap_or_default();
    let author = untrack(|| person_name(g, &message.author_id));
    let id = StoredValue::new(message.id.clone());
    let liked = message.like_teammate_ids.contains(&me);
    let likes = message.like_teammate_ids.len();
    let can_delete = message.author_id == me || is_admin(&cs.role.get_untracked());
    let can_edit = message.author_id == me && !message.id.starts_with("tmp-");
    let editing = RwSignal::new(false);
    let me2 = me.clone();
    let body = message.body.clone();
    let original = StoredValue::new(message.clone());
    view! {
        <article class="pl-collab-message" data-testid="Message">
            <TeammateAvatar teammate_id=message.author_id.clone() size=AvatarSize::Sm />
            <div class="pl-flex-col pl-flex-1" style="min-width:0">
                <span class="pl-text pl-text--sm">
                    <strong>{author}</strong>
                    <span class="pl-collab-muted">
                        {format!(" · {}", format_created_at(&message.created_at, tz_offset()))}
                        {message.edited.then_some(" · edited")}
                    </span>
                </span>
                <Show
                    when=move || editing.get()
                    fallback=move || {
                        let body = body.clone();
                        let t = original.with_value(|m| m.title.clone());
                        view! {
                            {title.then(|| view! { <h2 class="pl-collab-message__title">{t}</h2> })}
                            <RichText value=Signal::derive(move || body.clone()) class="pl-collab-message__body" />
                        }
                    }
                >
                    <EditMessage message=original.get_value() list=list with_title=title on_done=Callback::new(move |_| editing.set(false)) />
                </Show>
                <div class="pl-collab-message__actions">
                    <button
                        type="button"
                        class="pl-collab-like"
                        data-liked=liked.then_some("")
                        aria-pressed=liked.to_string()
                        aria-label=if liked { "Unlike" } else { "Like" }
                        on:click=move |_| toggle_like(list, id.get_value(), me2.clone())
                    >
                        <Icon icon=if liked { IconName::FillLike } else { IconName::OutlineLike } size=IconSize::Sm />
                        {(likes > 0).then(|| likes.to_string())}
                    </button>
                    {can_edit.then(|| view! {
                        <IconButton label="Edit message" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| editing.set(true)>
                            <Icon icon=IconName::Pencil size=IconSize::Xs color="fg.muted" />
                        </IconButton>
                    })}
                    {can_delete.then(|| view! {
                        <IconButton label="Delete message" variant=ButtonVariant::Ghost size=ButtonSize::Xs on:click=move |_| delete_message(list, id.get_value())>
                            <Icon icon=IconName::TrashAlt size=IconSize::Xs color="fg.muted" />
                        </IconButton>
                    })}
                </div>
            </div>
        </article>
    }
}

/// Edit your own message in place (body, and the title of a thread).
#[component]
fn EditMessage(
    message: Message,
    list: RwSignal<Vec<Message>>,
    with_title: bool,
    #[prop(into)] on_done: Callback<()>,
) -> impl IntoView {
    let handle = EditorHandle::new();
    let busy = RwSignal::new(false);
    let title = RwSignal::new(message.title.clone());
    let initial = message.body.clone();
    let value = Signal::derive(move || initial.clone());
    let id = message.id.clone();
    let save = move || {
        handle.flush();
        let body = handle.doc();
        if is_doc_empty(&body) || busy.get_untracked() {
            return;
        }
        let t = title.get_untracked().trim().to_owned();
        if with_title && t.is_empty() {
            crate::components::ui::use_toasts().error("Add a title", "");
            return;
        }
        busy.set(true);
        let mut input = json!({ "id": id, "body": body, "requestId": request_id() });
        if with_title {
            input["title"] = json!(t);
        }
        spawn_local(async move {
            let r = mutate::<Message>(
                q::UPDATE_MESSAGE,
                "updateWorkspaceMessage",
                json!({ "input": input }),
                "Couldn't save the message",
            )
            .await;
            busy.set(false);
            if let Some(m) = r {
                list.update(|l| upsert(l, m));
                on_done.run(());
            }
        });
    };
    view! {
        <div class="pl-collab-message__edit" data-testid="EditMessage">
            {with_title.then(|| view! { <Input value=title placeholder="Title" /> })}
            <div class="pl-collab-composer pl-collab-composer--editor">
                <div class="pl-collab-composer__box" on:click=move |_| if !handle.focused.get_untracked() { handle.focus() }>
                    <Editor value=value handle=handle autofocus=true />
                </div>
                <div class="pl-collab-row">
                    <AtMentionButton handle=handle />
                    <EmojiButton handle=handle />
                    <div class="pl-flex-1"></div>
                    <Button size=ButtonSize::Sm variant=ButtonVariant::Ghost on:click=move |_| on_done.run(())>"Cancel"</Button>
                    <Button size=ButtonSize::Sm palette=Palette::Teal loading=busy on:click=move |_| save()>"Save"</Button>
                </div>
            </div>
        </div>
    }
}

#[component]
fn ThreadView(
    thread_id: String,
    threads: RwSignal<Vec<Message>>,
    replies: RwSignal<Vec<Message>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let handle = EditorHandle::new();
    let busy = RwSignal::new(false);
    let thread_id = StoredValue::new(thread_id);
    let thread = Memo::new(move |_| {
        let id = thread_id.get_value();
        threads.with(|l| l.iter().find(|t| t.id == id).cloned())
    });
    let reply = move || {
        handle.flush();
        let body = handle.doc();
        if is_doc_empty(&body) {
            return;
        }
        let Some(ws) = g.workspace_id() else { return };
        let parent = thread_id.get_value();
        let now = chrono::Utc::now().to_rfc3339();
        let temp = Message {
            id: format!("tmp-{}", request_id()),
            workspace_id: ws.clone(),
            parent_id: Some(parent.clone()),
            body: body.clone(),
            author_id: g.me_id().unwrap_or_default(),
            created_at: now.clone(),
            updated_at: now.clone(),
            last_activity_at: now,
            ..Default::default()
        };
        let temp_id = temp.id.clone();
        replies.update(|l| l.push(temp));
        handle.clear();
        busy.set(true);
        let typed = body.clone();
        spawn_local(async move {
            let r = mutate::<Message>(
                q::CREATE_MESSAGE,
                "createWorkspaceMessage",
                json!({ "input": { "workspaceId": ws, "parentId": parent, "body": body, "requestId": request_id() } }),
                "Couldn't post the reply",
            )
            .await;
            busy.set(false);
            match r {
                Some(m) => {
                    replies.update(|l| {
                        if let Some(x) = l.iter_mut().find(|x| x.id == temp_id) {
                            *x = m;
                        }
                    });
                    threads.update(|l| {
                        if let Some(t) = l.iter_mut().find(|t| t.id == parent) {
                            t.reply_count += 1;
                        }
                    });
                }
                None => {
                    replies.update(|l| l.retain(|x| x.id != temp_id));
                    handle.set_doc(&typed);
                }
            }
        });
    };
    view! {
        <div class="pl-collab-thread-view" data-testid="ThreadView">
            {move || thread.get().map(|t| view! { <MessageItem message=t list=threads title=true /> })}
            <div class="pl-collab-replies">
                <For each=move || replies.get() key=|r| (r.id.clone(), r.updated_at.clone(), r.like_teammate_ids.len()) let:r>
                    <MessageItem message=r list=replies />
                </For>
            </div>
            <Composer handle=handle placeholder="Reply… Type @ to mention someone." busy=busy label="Reply" on_post=Callback::new(move |_| reply()) />
        </div>
    }
}
