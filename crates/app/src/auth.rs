//! Session handling for the app.
//!
//! The server sets HttpOnly cookies, so the client never sees tokens:
//! - SSR knows the viewer (`ServerApi::viewer_id()`); [`provide_session`] captures it in
//!   a `SharedValue` so the hydrated client starts with the same answer.
//! - Protected routes render `<RequireAuth>`, which redirects to `/login?next=…`
//!   (an HTTP redirect during SSR, a navigation in the browser).
//! - After log in / sign up / log out the browser does a full navigation so the
//!   next page is server-rendered with the new cookies.

use leptos::prelude::*;
use leptos_router::{components::Redirect, hooks::use_location};
use serde_json::json;

use crate::api::{ApiError, post_json};

/// Whether the current visitor has a session (as seen by the server on page load).
#[derive(Clone, Copy)]
pub struct Session {
    pub signed_in: RwSignal<bool>,
    /// The teammate id from the access token (SSR only; `None` after hydration
    /// unless the server rendered it).
    pub viewer_id: RwSignal<Option<String>>,
}

pub fn provide_session() -> Session {
    let viewer = SharedValue::new(|| {
        #[cfg(feature = "ssr")]
        {
            use_context::<crate::api::ServerApi>().and_then(|api| api.viewer_id())
        }
        #[cfg(not(feature = "ssr"))]
        {
            None::<String>
        }
    })
    .into_inner();
    let session = Session {
        signed_in: RwSignal::new(viewer.is_some()),
        viewer_id: RwSignal::new(viewer),
    };
    provide_context(session);
    session
}

pub fn use_session() -> Session {
    expect_context::<Session>()
}

/// Renders `children` for signed-in visitors, otherwise redirects to the login page.
#[component]
pub fn RequireAuth(children: ChildrenFn) -> impl IntoView {
    let session = use_session();
    let location = use_location();
    let children = StoredValue::new(children);
    move || {
        if session.signed_in.get() {
            children.with_value(|c| c()).into_any()
        } else {
            // `location.search` has no leading `?`.
            let search = location.search.get_untracked();
            let here = if search.is_empty() {
                location.pathname.get_untracked()
            } else {
                format!(
                    "{}?{}",
                    location.pathname.get_untracked(),
                    search.trim_start_matches('?')
                )
            };
            let path = if here == "/" || here.is_empty() {
                "/login".to_owned()
            } else {
                format!("/login?next={}", urlencode(&here))
            };
            view! { <Redirect path=path /> }.into_any()
        }
    }
}

/// Minimal percent-encoding for a path in a query string.
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Only follow same-site relative paths from `?next=` (no `//host`, no
/// backslashes or control characters, which browsers may turn into `//`).
pub fn safe_next(next: Option<String>) -> String {
    match next {
        Some(n)
            if n.starts_with('/')
                && !n.starts_with("//")
                && !n.contains('\\')
                && !n.chars().any(char::is_control)
                && !n.starts_with("/login")
                && !n.starts_with("/signup") =>
        {
            n
        }
        _ => "/my_tasks/list".to_owned(),
    }
}

/// What a password log-in led to.
#[derive(Debug, Clone, PartialEq)]
pub enum LoginOutcome {
    SignedIn,
    /// Continue at `/login/2fa` (`setup`: a workspace requires 2FA and it is off).
    TwoFactor {
        setup: bool,
    },
}

pub async fn login(email: String, password: String) -> Result<LoginOutcome, ApiError> {
    let v = post_json(
        "/api/auth/login",
        &json!({ "email": email, "password": password }),
    )
    .await?;
    Ok(
        if v.get("twoFactorRequired").and_then(|b| b.as_bool()) == Some(true) {
            LoginOutcome::TwoFactor {
                setup: v.get("purpose").and_then(|p| p.as_str()) == Some("two_factor_setup"),
            }
        } else {
            LoginOutcome::SignedIn
        },
    )
}

pub async fn signup(name: String, email: String, password: String) -> Result<(), ApiError> {
    post_json(
        "/api/auth/signup",
        &json!({ "name": name, "email": email, "password": password }),
    )
    .await
    .map(|_| ())
}

/// End the session and go to the login page.
pub async fn logout() {
    let _ = post_json("/api/auth/logout", &json!({})).await;
    hard_navigate("/login");
}

/// Full-page navigation (re-runs SSR with the current cookies).
pub fn hard_navigate(path: &str) {
    #[cfg(feature = "hydrate")]
    {
        let _ = window().location().set_href(path);
    }
    #[cfg(not(feature = "hydrate"))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_param() {
        assert_eq!(
            safe_next(Some("/projects/1/list".into())),
            "/projects/1/list"
        );
        assert_eq!(safe_next(Some("//evil.com".into())), "/my_tasks/list");
        assert_eq!(safe_next(Some("https://evil.com".into())), "/my_tasks/list");
        assert_eq!(safe_next(None), "/my_tasks/list");
        assert_eq!(urlencode("/a b?x=1"), "/a%20b%3Fx%3D1");
    }
}
