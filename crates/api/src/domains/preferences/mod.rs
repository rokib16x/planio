//! Preferences group (settings page): the viewer's preferences and account
//! security (password, sessions, account deletion).
//!
//! - `prefs`: `myPreferences`, `updateMyPreferences`, `myPreferencesUpdated`.
//! - `account`: `mySessions`, `myAccountDeletionBlockers`, `changeMyPassword`,
//!   `revokeMySession`, `revokeMyOtherSessions`, `deleteMyAccount`.
//!
//! Business logic lives in `planio_core::repo::preferences`.

use async_graphql::{MergedObject, MergedSubscription};

pub mod account;
pub mod prefs;

/// The refresh session behind the request's access token (the JWT `sid`).
/// The server inserts it next to [`crate::Viewer`] so the API can mark the
/// current session and keep it when revoking the others.
#[derive(Clone, Debug)]
pub struct ViewerSession(pub String);

#[derive(MergedObject, Default)]
pub struct PreferencesQuery(prefs::PrefsQuery, account::AccountQuery);

#[derive(MergedObject, Default)]
pub struct PreferencesMutation(prefs::PrefsMutation, account::AccountMutation);

#[derive(MergedSubscription, Default)]
pub struct PreferencesSubscription(prefs::PrefsSubscription);
