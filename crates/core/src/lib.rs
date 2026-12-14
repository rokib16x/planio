//! Planio domain layer.
//!
//! Data models are always available (they also compile to WebAssembly for the
//! Leptos front end). Persistence, auth and the event bus need the `server`
//! feature.

pub mod error;
pub mod fuzzy;
pub mod id;
pub mod models;

#[cfg(feature = "server")]
pub mod auth;
#[cfg(feature = "server")]
pub mod db;
#[cfg(feature = "server")]
pub mod events;
#[cfg(feature = "server")]
pub mod repo;

pub use error::{Error, Result};
#[cfg(feature = "server")]
pub mod onboarding;
#[cfg(feature = "server")]
pub mod seed;
