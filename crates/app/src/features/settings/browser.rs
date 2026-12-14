//! Desktop notifications (the browser's Notification API): permission and
//! showing one. `features::notify::NotifySync` shows one per new Inbox entry
//! (live, from `notificationEvents`) when the preference is on and permission
//! is granted.

#[cfg(feature = "hydrate")]
use leptos::prelude::*;

/// `Notification.permission`: "default", "granted", "denied" or "unsupported".
pub fn permission() -> String {
    #[cfg(feature = "hydrate")]
    {
        let Some(n) = notification_class() else {
            return "unsupported".into();
        };
        js_sys::Reflect::get(&n, &"permission".into())
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_else(|| "default".into())
    }
    #[cfg(not(feature = "hydrate"))]
    {
        "default".into()
    }
}

#[cfg(feature = "hydrate")]
fn notification_class() -> Option<wasm_bindgen::JsValue> {
    let v = js_sys::Reflect::get(&js_sys::global(), &"Notification".into()).ok()?;
    (!v.is_undefined()).then_some(v)
}

/// Ask for permission; `done` gets the resulting permission.
pub fn request_permission(done: impl Fn(String) + 'static) {
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::{JsCast, closure::Closure};
        let Some(n) = notification_class() else {
            done("unsupported".into());
            return;
        };
        let Ok(f) = js_sys::Reflect::get(&n, &"requestPermission".into())
            .and_then(|f| f.dyn_into::<js_sys::Function>())
        else {
            done(permission());
            return;
        };
        match f.call0(&n).map(js_sys::Promise::from) {
            Ok(p) => {
                let cb = Closure::once(move |v: wasm_bindgen::JsValue| {
                    done(v.as_string().unwrap_or_else(permission))
                });
                let _ = p.then(&cb);
                cb.forget();
            }
            Err(_) => done(permission()),
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = done;
}

/// Show a desktop notification (no-op without permission). Clicking it focuses
/// the tab and opens `href`.
pub fn show(title: &str, body: &str, href: &str) {
    #[cfg(feature = "hydrate")]
    {
        use wasm_bindgen::{JsCast, closure::Closure};
        if permission() != "granted" {
            return;
        }
        let Some(n) = notification_class().and_then(|n| n.dyn_into::<js_sys::Function>().ok())
        else {
            return;
        };
        let opts = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&opts, &"body".into(), &body.into());
        let _ = js_sys::Reflect::set(&opts, &"icon".into(), &"/favicon.svg".into());
        let _ = js_sys::Reflect::set(&opts, &"tag".into(), &href.into());
        let args = js_sys::Array::of2(&title.into(), &opts);
        if let Ok(notification) = js_sys::Reflect::construct(&n, &args) {
            let href = href.to_owned();
            let on_click = Closure::<dyn FnMut()>::new(move || {
                let w = window();
                let _ = w.focus();
                let _ = w.location().set_href(&href);
            });
            let _ = js_sys::Reflect::set(&notification, &"onclick".into(), on_click.as_ref());
            on_click.forget();
        }
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = (title, body, href);
}
