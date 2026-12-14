//! Profile: name, email (unique; also the sign-in address) and photo. The photo
//! is uploaded with `features::media::ImageUpload` and saved with `updateMe`
//! right away; "Remove photo" goes back to initials.

use leptos::{prelude::*, task::spawn_local};
use planio_core::models::Teammate;
use serde::Deserialize;
use serde_json::json;

use super::widgets::Section;
use crate::{
    api::{gql, handle_error},
    components::ui::{Button, ButtonSize, Field, Input, Palette, Toasts, use_toasts},
    features::{
        me::{apply_me, graphql as me_gql},
        media::{ImagePurpose, ImageUpload},
    },
    state::global::GlobalState,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateMeData {
    update_me: Teammate,
}

/// A plausible email address (the server normalizes and checks it too).
pub fn valid_email(s: &str) -> bool {
    let s = s.trim();
    match s.split_once('@') {
        Some((a, b)) => {
            !a.is_empty()
                && b.contains('.')
                && !b.starts_with('.')
                && !b.ends_with('.')
                && !s.contains(' ')
        }
        None => false,
    }
}

/// Save some `updateMe` fields optimistically; `Ok` closes nothing, errors
/// roll back and toast.
fn update_me(
    g: GlobalState,
    toasts: Toasts,
    change: impl FnOnce(&mut Teammate),
    on_done: impl Fn(bool) + 'static,
) {
    let Some(prev) = g.me.get_untracked() else {
        return;
    };
    let mut next = prev.clone();
    change(&mut next);
    if next == prev {
        on_done(true);
        return;
    }
    apply_me(g, next.clone());
    let input = json!({ "input": { "id": next.id, "name": next.name, "email": next.email, "image": next.image } });
    spawn_local(async move {
        match gql::<UpdateMeData>(me_gql::UPDATE_ME, input).await {
            Ok(d) => {
                apply_me(g, d.update_me);
                toasts.success("", "Your profile was updated.");
                on_done(true);
            }
            Err(e) => {
                apply_me(g, prev);
                let e = handle_error(e);
                toasts.error("Couldn't update your profile", e.to_string());
                on_done(false);
            }
        }
    });
}

#[component]
pub fn ProfileTab() -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let toasts = use_toasts();
    let name = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let saving = RwSignal::new(false);
    let submitted = RwSignal::new(false);
    // Fill the form from the profile (and refill on live changes).
    Effect::new(move |_| {
        if let Some(me) = g.me.get() {
            name.set(me.name.clone());
            email.set(me.email.clone());
        }
    });
    let image = Signal::derive(move || {
        g.me.with(|m| m.as_ref().map(|m| m.image.clone()))
            .unwrap_or_default()
    });
    let current_image = Signal::derive(move || Some(image.get()).filter(|i| !i.is_empty()));
    let name_error = Signal::derive(move || {
        (submitted.get() && name.with(|n| n.trim().is_empty()))
            .then(|| "Name is required".to_owned())
    });
    let email_error = Signal::derive(move || {
        (submitted.get() && !email.with(|e| valid_email(e)))
            .then(|| "Enter a valid email address".to_owned())
    });
    let dirty = Signal::derive(move || {
        g.me.with(|m| {
            m.as_ref().is_some_and(|m| {
                m.name != name.with(|n| n.trim().to_owned())
                    || m.email != email.with(|e| e.trim().to_owned())
            })
        })
    });
    let save = move || {
        submitted.set(true);
        if name_error.get_untracked().is_some() || email_error.get_untracked().is_some() {
            return;
        }
        let n = name.get_untracked().trim().to_owned();
        let e = email.get_untracked().trim().to_owned();
        saving.set(true);
        update_me(
            g,
            toasts,
            move |t| {
                t.name = n;
                t.email = e;
            },
            move |_| saving.set(false),
        );
    };
    let set_image = move |url: String| {
        update_me(g, toasts, move |t| t.image = url, |_| {});
    };
    view! {
        <Section title="Profile" description="How teammates see you across Planio.">
            <div class="pl-settings__photo">
                <div class="pl-settings__photo-actions">
                    <ImageUpload
                        purpose=ImagePurpose::Avatar
                        current=current_image
                        on_uploaded=Callback::new(move |url: String| set_image(url))
                        on_remove=Callback::new(move |_| set_image(String::new()))
                    />
                    <p class="pl-settings__hint">"Without a photo, your initials are shown."</p>
                </div>
            </div>
            <form
                class="pl-settings__form"
                on:submit=move |ev| {
                    ev.prevent_default();
                    save();
                }
            >
                <Field label="Full name" label_for="settings-name" error=name_error>
                    <Input id="settings-name" value=name autocomplete="name" invalid=Signal::derive(move || name_error.get().is_some()) />
                </Field>
                <Field label="Email" label_for="settings-email" error=email_error>
                    <Input
                        id="settings-email"
                        r#type="email"
                        value=email
                        autocomplete="email"
                        invalid=Signal::derive(move || email_error.get().is_some())
                        disabled=true
                    />
                </Field>
                <p class="pl-settings__hint">
                    "Your email is also the address you sign in with. Change it in "
                    <a class="pl-text-link" href="/settings/account">"Account & security"</a>
                    " (your password is needed)."
                </p>
                <div class="pl-settings__actions">
                    <Button r#type="submit" palette=Palette::Teal size=ButtonSize::Sm loading=saving disabled=Signal::derive(move || !dirty.get())>
                        "Save changes"
                    </Button>
                </div>
            </form>
        </Section>
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn emails() {
        assert!(super::valid_email("a@b.co"));
        assert!(!super::valid_email("a@b"));
        assert!(!super::valid_email("@b.co"));
        assert!(!super::valid_email("a b@c.de"));
    }
}
