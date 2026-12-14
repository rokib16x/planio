//! `/` (+ `/task/:taskId`): Home: Tasks Due Soon,
//! Favorite Projects and Recent Projects.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::components::Outlet;

use crate::{
    components::{
        layout::MainHeader,
        ui::{Heading, HeadingSize},
    },
    features::home::{HomeContent, SkeletonHome, load_home, seed_home},
    state::global::GlobalState,
};

#[component]
pub fn HomePage() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let due_soon = RwSignal::new(Vec::<String>::new());
    let scrolling = RwSignal::new(false);
    let data = Resource::new(
        move || (g.me_id(), g.workspace_id()),
        |(me, ws)| load_home(me, ws),
    );
    view! {
        <Title text="Home | Planio" />
        <div class="pl-page" data-testid="Home">
            <MainHeader sticky=true scrolling=scrolling>
                <Heading level=2 size=HeadingSize::Lg>
                    "Home"
                </Heading>
            </MainHeader>
            <div class="pl-home-scroll" on:scroll=move |ev| {
                let top = event_target::<web_sys::Element>(&ev).scroll_top();
                scrolling.set(top > 0);
            }>
                <Suspense fallback=|| view! { <SkeletonHome /> }>
                    {move || Suspend::new(async move {
                        match data.await {
                            Ok(d) => {
                                due_soon.set(seed_home(d));
                            }
                            Err(e) => leptos::logging::warn!("home query failed: {e}"),
                        }
                        view! { <HomeContent due_soon=due_soon /> }
                    })}
                </Suspense>
            </div>
            <Outlet />
        </div>
    }
}
