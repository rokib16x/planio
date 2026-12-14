//! The signed-in teammate (`features/me`): applying profile changes
//! ([`apply_me`]) and the `updateMe` / `meUpdated` / favorite-workspace
//! documents used by the shell. Editing the profile lives in Settings →
//! Profile (`features::settings::profile`).

pub mod graphql;

use leptos::prelude::*;
use planio_core::models::Teammate;

use crate::state::global::GlobalState;

/// Apply a profile change everywhere the app shows the signed-in teammate.
pub fn apply_me(g: GlobalState, me: Teammate) {
    if untrack(|| g.teammates.contains(&me.id)) {
        g.teammates.upsert(me.clone());
    }
    g.me.set(Some(me));
}
