//! The feed: the task's stories and comments (pinned ones first), with
//! likes, pin, edit, delete (+ Undo), copy link, attachments, and the
//! `…/feed/:feedId` deep link (scroll + highlight for 3 s).

use std::{collections::HashSet, time::Duration};

use leptos::{html, prelude::*};
use serde_json::Value;

use super::{
    Ctx,
    attachments::FileBox,
    data::{Cmd, feed_has_text, is_temp},
    form::teammate_of,
    header::{LikeButton, copy_with_toast},
    time,
};
use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconButton, IconName, Menu,
        MenuItem, MenuTrigger, Palette, Placement,
    },
    features::{
        editor::{AtMentionButton, Editor, EditorHandle, EmojiButton, FormatButton, default_doc},
        file_viewer::{FileKind, display_name, file_kind, use_file_viewer},
    },
    state::entities::TaskFeed,
};

#[component]
pub fn FeedList() -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let feeds = Memo::new(move |_| {
        let id = ctx.task_id.get();
        let hidden = ctx.hidden_feeds.get();
        // A story without text whose files were all deleted (or are still uploading) is not shown.
        let with_files: HashSet<String> = cmd
            .e
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_id == id)
            .map(|f| f.task_feed_id)
            .collect();
        let mut v: Vec<TaskFeed> = cmd
            .e
            .task_feeds
            .all()
            .into_iter()
            .filter(|f| f.task_id == id && !hidden.contains(&f.id))
            .filter(|f| f.is_first || feed_has_text(&f.description) || with_files.contains(&f.id))
            .collect();
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        v
    });
    let ids =
        Memo::new(move |_| feeds.with(|v| v.iter().map(|f| f.id.clone()).collect::<Vec<_>>()));
    let pinned = Memo::new(move |_| {
        feeds.with(|v| {
            v.iter()
                .filter(|f| f.is_pinned)
                .map(|f| f.id.clone())
                .collect::<Vec<_>>()
        })
    });
    view! {
        <div class="pl-td-feeds" data-any=move || (!ids.with(Vec::is_empty)).then_some("")>
            <For each=move || pinned.get() key=|id| format!("pin-{id}") let:id>
                <FeedItem feed_id=id pinned_copy=true />
            </For>
            <For each=move || ids.get() key=|id| id.clone() let:id>
                <FeedItem feed_id=id pinned_copy=false />
            </For>
        </div>
    }
}

#[component]
fn FeedItem(feed_id: String, pinned_copy: bool) -> impl IntoView {
    let ctx = expect_context::<Ctx>();
    let cmd = expect_context::<Cmd>();
    let id = StoredValue::new(feed_id);
    let feed = Memo::new(move |_| cmd.e.task_feeds.get(&id.get_value()));
    let file_ids = Memo::new(move |_| {
        let fid = id.get_value();
        let mut v: Vec<_> = cmd
            .e
            .task_files
            .all()
            .into_iter()
            .filter(|f| f.task_feed_id == fid)
            .collect();
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        v.into_iter().map(|f| f.id).collect::<Vec<_>>()
    });
    let has_text = Memo::new(move |_| {
        feed.with(|f| {
            f.as_ref()
                .and_then(|f| {
                    f.description
                        .get("content")
                        .and_then(Value::as_array)
                        .map(|c| !c.is_empty())
                })
                .unwrap_or(false)
        })
    });
    let has_files = Memo::new(move |_| !file_ids.with(Vec::is_empty));
    let is_first = move || feed.with(|f| f.as_ref().is_some_and(|f| f.is_first));
    let is_pinned = move || feed.with(|f| f.as_ref().is_some_and(|f| f.is_pinned));
    let editing = RwSignal::new(false);
    let referenced = RwSignal::new(false);
    let el = NodeRef::<html::Div>::new();
    let handle = EditorHandle::new();

    // Deep link: scroll to and highlight the referenced comment.
    if !pinned_copy {
        Effect::new(move |_| {
            let target = ctx.feed_id.get();
            if target.as_deref() != Some(id.get_value().as_str()) {
                return;
            }
            referenced.set(true);
            set_timeout(
                move || {
                    referenced.try_set(false);
                },
                Duration::from_secs(3),
            );
            set_timeout(
                move || {
                    if let (Some(item), Some(body)) =
                        (el.get_untracked(), ctx.body_ref.get_untracked())
                    {
                        let top = item.offset_top() - 72 - 57;
                        body.set_scroll_top(top.max(0));
                    }
                },
                Duration::from_millis(500),
            );
        });
    }

    let author = move || {
        feed.with(|f| f.as_ref().map(|f| f.teammate_id.clone()))
            .unwrap_or_default()
    };
    let author_name = move || teammate_of(cmd, &author()).map(|t| t.0).unwrap_or_default();
    let author_image = move || teammate_of(cmd, &author()).map(|t| t.1).unwrap_or_default();
    let title = move || {
        if is_first() {
            view! { <span>{format!("{} created this task.", author_name())}</span> }.into_any()
        } else if has_files.get() {
            view! {
                <span class="pl-td-feed__attached">
                    <Icon icon=IconName::Attach color="fg.muted" />
                    <span>"attached"</span>
                </span>
            }
            .into_any()
        } else {
            view! { <span>{author_name()}</span> }.into_any()
        }
    };
    let created = move || {
        feed.with(|f| {
            f.as_ref()
                .map(|f| {
                    let edited =
                        !f.is_first && !f.updated_at.is_empty() && f.updated_at != f.created_at;
                    format!(
                        "{}{}",
                        time::format_feed_created_at(&f.created_at),
                        if edited { " (edited)" } else { "" }
                    )
                })
                .unwrap_or_default()
        })
    };
    let likers = Signal::derive(move || {
        let fid = id.get_value();
        cmd.e
            .task_feed_likes
            .all()
            .into_iter()
            .filter(|l| l.task_feed_id == fid)
            .map(|l| l.teammate_id)
            .collect::<Vec<_>>()
    });
    let value = Signal::derive(move || {
        feed.with(|f| f.as_ref().map(|f| f.description.clone()))
            .filter(|d| !d.is_null())
            .unwrap_or_else(default_doc)
    });

    let save = move || {
        handle.flush();
        let doc = handle.doc();
        editing.set(false);
        cmd.update_feed(
            &id.get_value(),
            {
                let d = doc.clone();
                move |f| f.description = d
            },
            serde_json::json!({ "description": doc }),
        );
    };
    let cancel = move || {
        editing.set(false);
        handle.set_doc(&value.get_untracked());
    };
    let viewer = use_file_viewer();
    let open_file = move |fid: String| {
        let all = ctx.task_file_ids();
        viewer.show(all, fid);
    };

    view! {
        <div
            node_ref=el
            id=move || if pinned_copy { String::new() } else { format!("feed-{}", id.get_value()) }
            class="pl-td-feed"
            data-referenced=move || referenced.get().then_some("")
            data-pinned-copy=pinned_copy.then_some("")
            data-pinned=move || is_pinned().then_some("")
            data-temp=move || is_temp(&id.get_value()).then_some("")
        >
            <div class="pl-td-feed__header">
                <Avatar name=Signal::derive(author_name) src=Signal::derive(author_image) size=AvatarSize::Xs />
                <span class="pl-td-feed__title">{title}</span>
                <crate::features::automation::RuleCommentBadge feed_id=id.get_value() />
                <span class="pl-td-feed__created">{created}</span>
                <span class="pl-td-feed__actions">
                    <Show when=move || !is_first()>
                        <LikeButton
                            liker_ids=likers
                            on_toggle=Callback::new(move |_| {
                                if let Some(f) = feed.get_untracked()
                                    && !is_temp(&f.id)
                                {
                                    cmd.toggle_feed_like(&f);
                                }
                            })
                        />
                        <Menu placement=Placement::BottomEnd>
                            <MenuTrigger slot>
                                <IconButton label="Feed option menu" variant=ButtonVariant::Ghost size=ButtonSize::Sm>
                                    <Icon icon=IconName::ChevronDown color="fg.muted" />
                                </IconButton>
                            </MenuTrigger>
                            {move || {
                                if is_pinned() {
                                    view! {
                                        <MenuItem on_select=move || cmd.update_feed(&id.get_value(), |f| f.is_pinned = false, serde_json::json!({ "isPinned": false }))>
                                            "Unpin from top"
                                        </MenuItem>
                                    }
                                        .into_any()
                                } else {
                                    view! {
                                        <MenuItem on_select=move || cmd.update_feed(&id.get_value(), |f| f.is_pinned = true, serde_json::json!({ "isPinned": true }))>
                                            "Pin to top"
                                        </MenuItem>
                                    }
                                        .into_any()
                                }
                            }}
                            <Show when=move || has_text.get()>
                                <MenuItem on_select=move || {
                                    editing.set(true);
                                    set_timeout(move || handle.focus(), Duration::from_millis(30));
                                }>"Edit comment"</MenuItem>
                                <MenuItem class="pl-menu-item--alert" on_select=move || cmd.delete_feed(&id.get_value())>
                                    "Delete comment"
                                </MenuItem>
                            </Show>
                            <Show when=move || !has_text.get() && has_files.get()>
                                <MenuItem class="pl-menu-item--alert" on_select=move || cmd.delete_feed(&id.get_value())>
                                    "Delete Story"
                                </MenuItem>
                            </Show>
                            <Show when=move || has_text.get()>
                                <MenuItem on_select=move || {
                                    let url = ctx.task_url(&ctx.task_id.get_untracked(), Some(&id.get_value()));
                                    copy_with_toast(cmd, url, "The comment link was copied to your clipboard.");
                                }>"Copy comment link"</MenuItem>
                            </Show>
                        </Menu>
                    </Show>
                </span>
            </div>
            <div class="pl-td-feed__content">
                <Show when=move || has_text.get()>
                    <div class="pl-td-feed__text" data-editing=move || editing.get().then_some("")>
                        <Editor value=value handle=handle editable=Signal::derive(move || editing.get()) />
                        <Show when=move || editing.get()>
                            <div class="pl-td-feed__toolbar">
                                <div class="pl-td-feed__tools">
                                    <FormatButton handle=handle />
                                    <AtMentionButton handle=handle />
                                    <EmojiButton handle=handle />
                                </div>
                                <div class="pl-td-feed__buttons">
                                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| cancel()>
                                        "Cancel"
                                    </Button>
                                    <Button palette=Palette::Teal size=ButtonSize::Sm class="pl-td-feed__save" on:click=move |_| save()>
                                        "Save"
                                    </Button>
                                </div>
                            </div>
                        </Show>
                    </div>
                </Show>
                <Show when=move || has_files.get()>
                    <div class="pl-td-feed__files">
                        <For each=move || file_ids.get() key=|id| id.clone() let:fid>
                            {
                                let f = Signal::derive({
                                    let fid = fid.clone();
                                    move || cmd.e.task_files.get(&fid)
                                });
                                let open = {
                                    let fid = fid.clone();
                                    move |_| open_file(fid.clone())
                                };
                                move || {
                                    let open = open.clone();
                                    match f.with(|f| f.as_ref().map(file_kind)) {
                                        Some(FileKind::Image) => view! {
                                            <div class="pl-td-feed__image">
                                                <img src=f.with(|f| f.as_ref().map(|f| f.src.clone())).unwrap_or_default() alt="" on:click=open />
                                                <span class="pl-td-feed__image-name">
                                                    {f.with(|f| f.as_ref().map(|f| display_name(&f.name))).unwrap_or_default()}
                                                    "・"
                                                    <a
                                                        href=f.with(|f| f.as_ref().map(|f| f.src.clone())).unwrap_or_default()
                                                        download=f.with(|f| f.as_ref().map(|f| display_name(&f.name))).unwrap_or_default()
                                                    >
                                                        "Download"
                                                    </a>
                                                </span>
                                            </div>
                                        }
                                            .into_any(),
                                        _ => view! {
                                            <div class="pl-td-feed__file" on:click=open>
                                                <FileBox file=f large=true />
                                            </div>
                                        }
                                            .into_any(),
                                    }
                                }
                            }
                        </For>
                    </div>
                </Show>
            </div>
        </div>
    }
}
