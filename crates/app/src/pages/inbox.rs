//! `/inbox` (+ `/inbox/task/:taskId`): tabs Activity / Archive.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::{components::Outlet, hooks::use_navigate};

use crate::{
    components::{
        layout::MainHeader,
        ui::{Heading, HeadingSize, Tab, TabList, Tabs},
    },
    features::{
        inbox::{
            InboxHeader, InboxList, InboxSkeleton, InboxState, InboxTab, apply_event, load_inbox,
            seed_tasks,
        },
        notify::use_notify,
    },
    state::global::GlobalState,
};

/// One tab's feed: loads fresh on every mount.
#[component]
fn InboxFeed(tab: InboxTab) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let state = expect_context::<InboxState>();
    let notify = use_notify();
    let data = Resource::new(move || g.workspace_id(), move |ws| load_inbox(ws, tab));
    view! {
        <Suspense fallback=|| view! { <InboxSkeleton /> }>
            {move || Suspend::new(async move {
                match data.await {
                    Ok((items, tasks, unread)) => {
                        seed_tasks(tasks);
                        match tab {
                            InboxTab::Activity => state.activity.set(items),
                            InboxTab::Archive => state.archive.set(items),
                        }
                        notify.unread.set(unread);
                    }
                    Err(e) => leptos::logging::warn!("inbox query failed: {e}"),
                }
                view! {
                    <div class="pl-inbox">
                        <div class="pl-inbox__left">
                            <InboxHeader tab=tab />
                            <div class="pl-inbox__scroll">
                                <InboxList tab=tab />
                            </div>
                        </div>
                        <div class="pl-inbox__right">
                            <div class="pl-inbox__hint">
                                <crate::components::ui::Icon icon=crate::components::ui::IconName::Bell size=crate::components::ui::IconSize::Lg color="fg.subtle" />
                                <p>"Pick a notification to open its task here."</p>
                            </div>
                        </div>
                    </div>
                }
            })}
        </Suspense>
    }
}

#[component]
pub fn InboxPage() -> impl IntoView {
    let state = InboxState::new();
    provide_context(state);
    let notify = use_notify();
    // Live changes (new entries, other tabs' read / archive), each applied once.
    let seen = StoredValue::new(
        notify
            .last_event
            .with_untracked(|e| e.as_ref().map(|e| e.0)),
    );
    Effect::new(move |_| {
        notify.last_event.with(|e| {
            if let Some((seq, ev)) = e
                && seen.get_value() != Some(*seq)
            {
                seen.set_value(Some(*seq));
                apply_event(state, ev);
            }
        });
    });
    let tab = RwSignal::new("activity".to_owned());
    let navigate = use_navigate();
    view! {
        <Title text="Inbox | Planio" />
        <div class="pl-page pl-page--fill" data-testid="Inbox">
            <MainHeader>
                <Tabs
                    value=tab
                    on_change=Callback::new(move |t: String| {
                        tab.set(t);
                        navigate("/inbox", Default::default());
                    })
                >
                    <div class="pl-page-header__col" style="margin-top:var(--spacing-3)">
                        <Heading level=2 size=HeadingSize::Lg>
                            "Inbox"
                        </Heading>
                        <TabList class="pl-page-header__tabs">
                            <Tab value="activity">"Activity"</Tab>
                            <Tab value="archive">"Archive"</Tab>
                        </TabList>
                    </div>
                </Tabs>
            </MainHeader>
            {move || {
                if tab.get() == "archive" {
                    view! { <InboxFeed tab=InboxTab::Archive /> }.into_any()
                } else {
                    view! { <InboxFeed tab=InboxTab::Activity /> }.into_any()
                }
            }}
            <Outlet />
        </div>
    }
}
