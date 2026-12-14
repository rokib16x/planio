//! A navigate handle that can live in a `StoredValue`.
//!
//! `leptos_router::hooks::use_navigate()` returns a closure that is not
//! `Send`, so `StoredValue::new(use_navigate())` falls back to local storage,
//! which wraps it in a `SendWrapper`. During server rendering the multi-threaded
//! runtime may drop that owner on another worker thread, and `SendWrapper`
//! panics there ("Dropped SendWrapper<T> variable from a thread different to
//! the one it has been created with"), which also aborts the page.
//!
//! [`stored_navigate`] is `Send + Sync` on both sides: in the browser
//! (single-threaded wasm) it calls the router; on the server it does nothing,
//! since nothing navigates during server rendering.

use std::sync::Arc;

use leptos::prelude::*;
use leptos_router::NavigateOptions;

/// `Fn(path, options)`; call it as `navigate.with_value(|n| n("/inbox", Default::default()))`.
pub type Navigate = Arc<dyn Fn(&str, NavigateOptions) + Send + Sync>;

/// The router's navigate function in a thread-safe `StoredValue`.
pub fn stored_navigate() -> StoredValue<Navigate> {
    #[cfg(feature = "hydrate")]
    let navigate: Navigate = {
        let inner = send_wrapper::SendWrapper::new(leptos_router::hooks::use_navigate());
        Arc::new(move |path: &str, options: NavigateOptions| (*inner)(path, options))
    };
    #[cfg(not(feature = "hydrate"))]
    let navigate: Navigate = Arc::new(|_: &str, _: NavigateOptions| {});
    StoredValue::new(navigate)
}
