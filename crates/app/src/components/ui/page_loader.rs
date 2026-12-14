//! `components/ui/page_loader`: full-screen loader shown while global data loads.

use leptos::prelude::*;

use super::{Logo, Spinner, SpinnerSize};

#[component]
pub fn PageLoader() -> impl IntoView {
    view! {
        <div class="pl-page-loader" data-testid="PageLoader">
            <div class="pl-page-loader__spinner">
                <Spinner size=SpinnerSize::Xl color="gray.50" />
            </div>
            <div class="pl-page-loader__logo">
                <Logo style="width:200px;height:36px;margin-left:-30px;color:var(--colors-gray-50)" />
            </div>
        </div>
    }
}
