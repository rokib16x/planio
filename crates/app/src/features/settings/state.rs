//! `PreferencesState`: the viewer's preferences, provided at the app root.
//!
//! - Starts from the `planio_prefs` cookie mirror (read the same way during SSR
//!   and in the browser, so hydration agrees), then the shell replaces it with
//!   `myPreferences` ([`load_preferences`]) and keeps it live with
//!   `myPreferencesUpdated` ([`PreferencesSync`]).
//! - Applied as attributes on `<html>` (`data-theme`, `data-accent`,
//!   `data-density`, `data-motion`, root font size; see `style/main.css` 1b).
//!   The server renders the same attributes from the cookie ([`html_attrs`]),
//!   so a reload paints the chosen theme and density without a flash.
//! - Changes are optimistic ([`PreferencesState::update`]): applied at once,
//!   sent as a partial `updateMyPreferences`, rolled back on error.

use leptos::{prelude::*, task::spawn_local};
use planio_core::models::{
    Accent, DateFormat, Density, LandingPage, Preferences, PreferencesPatch, Theme, TimeFormat,
    WeekStart,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::graphql as q;
use crate::{
    api::gql,
    components::ui::{
        Toasts,
        dates::{DatePrefs, DatePrefsCtx},
    },
    realtime::{request_id, use_subscription},
    state::global::read_cookie,
};

/// Cookie mirroring the preferences the server needs before any data loads.
pub const PREFS_COOKIE: &str = "planio_prefs";

#[derive(Clone, Copy)]
pub struct PreferencesState {
    pub prefs: RwSignal<Preferences>,
    /// The server's copy has been loaded (not just the cookie guess).
    pub loaded: RwSignal<bool>,
    seq: StoredValue<u64>,
    toasts: Option<Toasts>,
}

/// Provide the preferences (once, at the app root) and apply them to `<html>`.
pub fn provide_preferences() -> PreferencesState {
    let initial = read_cookie(PREFS_COOKIE)
        .map(|c| decode_cookie(&c))
        .unwrap_or_default();
    let state = PreferencesState {
        prefs: RwSignal::new(initial),
        loaded: RwSignal::new(false),
        seq: StoredValue::new(0),
        toasts: use_context::<Toasts>(),
    };
    provide_context(state);
    let dates = Memo::new(move |_| {
        state.prefs.with(|p| DatePrefs {
            week_start: p.week_start,
            date_format: p.date_format,
            time_format: p.time_format,
        })
    });
    provide_context(DatePrefsCtx(dates.into()));
    Effect::new(move |_| {
        let attrs = state.prefs.with(html_attrs);
        apply_html(&attrs);
    });
    state
}

/// The preferences state (a detached default outside the app).
pub fn use_prefs() -> PreferencesState {
    use_context::<PreferencesState>().unwrap_or_else(|| PreferencesState {
        prefs: RwSignal::new(Preferences::default()),
        loaded: RwSignal::new(false),
        seq: StoredValue::new(0),
        toasts: None,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MyPreferencesData {
    my_preferences: Preferences,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateData {
    update_my_preferences: Preferences,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdatedData {
    my_preferences_updated: Preferences,
}

/// `myPreferences` (None when it fails; the cookie guess stays).
pub async fn load_preferences() -> Option<Preferences> {
    match gql::<MyPreferencesData>(q::MY_PREFERENCES, json!({})).await {
        Ok(d) => Some(d.my_preferences),
        Err(e) => {
            leptos::logging::warn!("myPreferences failed: {e}");
            None
        }
    }
}

impl PreferencesState {
    /// Replace with the server's copy (load, live update, mutation result).
    pub fn set_from_server(&self, p: Preferences) {
        self.loaded.set(true);
        self.set_local(p);
    }

    fn set_local(&self, p: Preferences) {
        write_cookie(&encode_cookie(&p));
        if self.prefs.with_untracked(|cur| *cur != p) {
            self.prefs.set(p);
        }
    }

    /// Change some preferences: optimistic, then `updateMyPreferences`; rolled
    /// back with an error toast if the server refuses.
    pub fn update(&self, patch: PreferencesPatch) {
        let this = *self;
        let prev = self.prefs.get_untracked();
        let mut next = prev.clone();
        if let Err(e) = next.apply(patch.clone()) {
            if let Some(t) = self.toasts {
                t.error("Couldn't save your settings", e);
            }
            return;
        }
        self.set_local(next);
        self.seq.update_value(|s| *s += 1);
        let mine = self.seq.get_value();
        let input = patch_input(&patch, &request_id());
        spawn_local(async move {
            let r = gql::<UpdateData>(q::UPDATE_MY_PREFERENCES, json!({ "input": input })).await;
            // A later change is in flight; its answer wins.
            if this.seq.try_get_value() != Some(mine) {
                return;
            }
            match r {
                Ok(d) => this.set_from_server(d.update_my_preferences),
                Err(e) => {
                    this.set_local(prev);
                    let e = crate::api::handle_error(e);
                    if let Some(t) = this.toasts {
                        t.error("Couldn't save your settings", e.to_string());
                    }
                }
            }
        });
    }
}

/// Live changes from the viewer's other tabs and devices.
#[component]
pub fn PreferencesSync() -> impl IntoView {
    let state = use_prefs();
    use_subscription::<UpdatedData, _, _>(
        q::MY_PREFERENCES_UPDATED,
        move || Some(json!({ "requestId": request_id() })),
        move |d| state.set_from_server(d.my_preferences_updated),
    );
}

/// The `UpdateMyPreferencesInput` for a patch (omitted fields stay as they are).
pub fn patch_input(patch: &PreferencesPatch, request_id: &str) -> Value {
    let mut p = patch.clone();
    let layout = p.default_layout.take();
    let mut v = serde_json::to_value(&p).unwrap_or_else(|_| json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.retain(|_, x| !x.is_null());
        for key in ["inboxNotifications", "emailNotifications"] {
            if let Some(Value::Object(n)) = obj.get_mut(key) {
                n.retain(|_, x| !x.is_null());
            }
            if obj
                .get(key)
                .and_then(Value::as_object)
                .is_some_and(|n| n.is_empty())
            {
                obj.remove(key);
            }
        }
        match layout {
            Some(Some(l)) => {
                obj.insert(
                    "defaultLayout".into(),
                    serde_json::to_value(l).unwrap_or_default(),
                );
            }
            Some(None) => {
                obj.insert("clearDefaultLayout".into(), json!(true));
            }
            None => {}
        }
        obj.insert("requestId".into(), json!(request_id));
    }
    v
}

// ------------------------------------------------------------------ cookie mirror

/// `v1.<theme>.<accent>.<density>.<font>.<motion>.<landing>.<week>.<date>.<time>.<collapsed>`
pub fn encode_cookie(p: &Preferences) -> String {
    format!(
        "v1.{}.{}.{}.{}.{}.{}.{}.{}.{}.{}",
        p.theme.as_str(),
        p.accent.as_str(),
        p.density.as_str(),
        p.font_size,
        u8::from(p.reduce_motion),
        p.landing_page.as_str(),
        p.week_start.as_str(),
        p.date_format.as_str(),
        p.time_format.as_str(),
        u8::from(p.sidebar_collapsed),
    )
}

/// Inverse of [`encode_cookie`]; unknown or missing parts keep their default.
pub fn decode_cookie(s: &str) -> Preferences {
    let mut p = Preferences::default();
    let parts: Vec<&str> = s.split('.').collect();
    if parts.first() != Some(&"v1") {
        return p;
    }
    let at = |i: usize| parts.get(i).copied().unwrap_or_default();
    if let Some(v) = Theme::parse(at(1)) {
        p.theme = v;
    }
    if let Some(v) = Accent::parse(at(2)) {
        p.accent = v;
    }
    if let Some(v) = Density::parse(at(3)) {
        p.density = v;
    }
    if let Ok(v) = at(4).parse::<i32>()
        && planio_core::models::FONT_SIZES.contains(&v)
    {
        p.font_size = v;
    }
    p.reduce_motion = at(5) == "1";
    if let Some(v) = LandingPage::parse(at(6)) {
        p.landing_page = v;
    }
    if let Some(v) = WeekStart::parse(at(7)) {
        p.week_start = v;
    }
    if let Some(v) = DateFormat::parse(at(8)) {
        p.date_format = v;
    }
    if let Some(v) = TimeFormat::parse(at(9)) {
        p.time_format = v;
    }
    p.sidebar_collapsed = at(10) == "1";
    p
}

fn write_cookie(value: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(d) = web_sys::window().and_then(|w| w.document()) {
        let cookie = format!("{PREFS_COOKIE}={value}; Path=/; Max-Age=31536000; SameSite=Lax");
        let _ = js_sys::Reflect::set(&d, &"cookie".into(), &cookie.into());
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = value;
}

// ------------------------------------------------------------------ <html> attributes

/// Attributes of `<html>` for the preferences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlAttrs {
    pub theme: &'static str,
    pub accent: &'static str,
    pub density: &'static str,
    pub motion: Option<&'static str>,
    pub style: String,
}

pub fn html_attrs(p: &Preferences) -> HtmlAttrs {
    HtmlAttrs {
        theme: p.theme.as_str(),
        accent: p.accent.as_str(),
        density: p.density.as_str(),
        motion: p.reduce_motion.then_some("reduce"),
        style: format!("font-size:{}px", p.font_size),
    }
}

/// The `<html>` attributes for the current request (SSR) or document, from the
/// cookie mirror. Used by `shell()`.
pub fn request_html_attrs() -> HtmlAttrs {
    html_attrs(
        &read_cookie(PREFS_COOKIE)
            .map(|c| decode_cookie(&c))
            .unwrap_or_default(),
    )
}

fn apply_html(a: &HtmlAttrs) {
    #[cfg(feature = "hydrate")]
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = el.set_attribute("data-theme", a.theme);
        let _ = el.set_attribute("data-accent", a.accent);
        let _ = el.set_attribute("data-density", a.density);
        match a.motion {
            Some(m) => {
                let _ = el.set_attribute("data-motion", m);
            }
            None => {
                let _ = el.remove_attribute("data-motion");
            }
        }
        let _ = el.set_attribute("style", &a.style);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = a;
}

#[cfg(test)]
mod tests {
    use super::*;
    use planio_core::models::InboxNotificationsPatch;

    #[test]
    fn cookie_round_trip() {
        let p = Preferences {
            theme: Theme::Dark,
            accent: Accent::Purple,
            density: Density::Compact,
            font_size: 15,
            reduce_motion: true,
            landing_page: LandingPage::Inbox,
            week_start: WeekStart::Monday,
            date_format: DateFormat::Iso,
            time_format: TimeFormat::TwentyFourHour,
            sidebar_collapsed: true,
            ..Default::default()
        };
        let c = encode_cookie(&p);
        assert!(!c.contains([';', ',', ' ', '"']));
        assert_eq!(decode_cookie(&c), p);
        assert_eq!(decode_cookie("garbage"), Preferences::default());
        assert_eq!(decode_cookie("v1.dark").theme, Theme::Dark);
        let a = html_attrs(&p);
        assert_eq!(
            (a.theme, a.density, a.motion),
            ("dark", "compact", Some("reduce"))
        );
        assert_eq!(a.style, "font-size:15px");
    }

    #[test]
    fn partial_input() {
        let v = patch_input(
            &PreferencesPatch {
                theme: Some(Theme::System),
                inbox_notifications: InboxNotificationsPatch {
                    likes: Some(false),
                    ..Default::default()
                },
                default_layout: Some(None),
                ..Default::default()
            },
            "r1",
        );
        assert_eq!(
            v,
            json!({
                "theme": "SYSTEM",
                "inboxNotifications": { "likes": false },
                "clearDefaultLayout": true,
                "requestId": "r1"
            })
        );
        let v = patch_input(&PreferencesPatch::default(), "r");
        assert_eq!(v, json!({ "requestId": "r" }));
    }
}
