//! Global client state: reactive stores shared across the app.
//!
//! # Pattern
//!
//! - **One store per entity type**, keyed by id: [`EntityStore<T>`] (a `RwSignal<HashMap>`
//!   plus an ordered id list). Stores are `Copy` handles, grouped in a context struct
//!   (see [`global::GlobalState`]) that is provided once and read with `use_context`/`expect_context`.
//!   Feature areas add their own stores the same way (e.g. `features/task/state.rs` with
//!   `TaskState { tasks: EntityStore<Task>, … }` provided by the page/layout that owns it).
//! - **Reads** are reactive: `store.get(&id)`, `store.ids()`, `store.with(&id, |t| …)`.
//!   Every read tracks the whole map; for large lists derive a `Memo` per row.
//! - **Writes** from query results use `set_all` / `upsert_many`; subscription payloads
//!   use `upsert` / `remove` (the server skips events carrying this tab's
//!   `request_id`, so a tab never re-applies its own change).
//! - **Mutations are optimistic**: apply locally, run the mutation, roll back and toast on
//!   error. Use [`EntityStore::optimistic_update`] for one entity, or [`optimistic`] for
//!   any other signal (ids lists, singletons):
//!
//! ```ignore
//! let g = expect_context::<GlobalState>();
//! g.projects.optimistic_update(&id, |p| p.name = name.clone(), async move {
//!     gql::<serde_json::Value>(UPDATE_PROJECT, json!({ "input": { "id": id, "name": name,
//!         "requestId": request_id() } })).await.map(|_| ())
//! }, "Couldn't rename the project");
//! ```
//!
//! Rollback restores only the touched entity (or the whole signal for [`optimistic`]),
//! shows an error toast, and sends the user to `/login` if the session is gone.

pub mod entities;
pub mod global;

use std::{collections::HashMap, future::Future};

use leptos::{prelude::*, task::spawn_local};

use crate::{
    api::{ApiError, handle_error},
    components::ui::use_toasts,
};

/// Anything with a string id.
pub trait HasId {
    fn id(&self) -> &str;

    /// Called by [`EntityStore::upsert`] with the value being replaced: keep
    /// fields the new value does not carry (e.g. a `position` the response's
    /// document did not select). Default: replace everything.
    fn keep_missing(&mut self, _prev: &Self) {}
}

/// Reactive id → entity map with a stable order.
pub struct EntityStore<T: Send + Sync + 'static> {
    map: RwSignal<HashMap<String, T>>,
    order: RwSignal<Vec<String>>,
}

impl<T: Send + Sync + 'static> Clone for EntityStore<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Send + Sync + 'static> Copy for EntityStore<T> {}

impl<T: Send + Sync + 'static> Default for EntityStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + Sync + 'static> EntityStore<T> {
    pub fn new() -> Self {
        Self {
            map: RwSignal::new(HashMap::new()),
            order: RwSignal::new(Vec::new()),
        }
    }

    /// Ids in insertion (query) order. Tracked.
    pub fn ids(&self) -> Vec<String> {
        self.order.get()
    }

    pub fn len(&self) -> usize {
        self.order.with(Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, id: &str) -> bool {
        self.map.with(|m| m.contains_key(id))
    }

    /// Borrow one entity. Tracked.
    pub fn with<R>(&self, id: &str, f: impl FnOnce(Option<&T>) -> R) -> R {
        self.map.with(|m| f(m.get(id)))
    }

    pub fn remove(&self, id: &str) {
        self.map.update(|m| {
            m.remove(id);
        });
        self.order.update(|o| o.retain(|x| x != id));
    }

    /// Mutate one entity in place; returns false if it is not loaded.
    pub fn update(&self, id: &str, f: impl FnOnce(&mut T)) -> bool {
        let mut found = false;
        self.map.update(|m| {
            if let Some(t) = m.get_mut(id) {
                f(t);
                found = true;
            }
        });
        found
    }
}

impl<T: HasId + Clone + Send + Sync + 'static> EntityStore<T> {
    /// Clone one entity. Tracked.
    pub fn get(&self, id: &str) -> Option<T> {
        self.map.with(|m| m.get(id).cloned())
    }

    /// All entities in order. Tracked.
    pub fn all(&self) -> Vec<T> {
        let ids = self.order.get();
        self.map
            .with(|m| ids.iter().filter_map(|id| m.get(id).cloned()).collect())
    }

    /// Replace the whole store (a query result).
    pub fn set_all(&self, items: Vec<T>) {
        self.order
            .set(items.iter().map(|t| t.id().to_owned()).collect());
        self.map
            .set(items.into_iter().map(|t| (t.id().to_owned(), t)).collect());
    }

    /// Insert or replace one entity (appended to the order if new). Fields the
    /// new value lacks are kept from the old one ([`HasId::keep_missing`]).
    pub fn upsert(&self, mut item: T) {
        let id = item.id().to_owned();
        if !self.map.with_untracked(|m| m.contains_key(&id)) {
            self.order.update(|o| o.push(id.clone()));
        }
        self.map.update(|m| {
            if let Some(prev) = m.get(&id) {
                item.keep_missing(prev);
            }
            m.insert(id, item);
        });
    }

    pub fn upsert_many(&self, items: impl IntoIterator<Item = T>) {
        for item in items {
            self.upsert(item);
        }
    }

    /// Apply `apply` to entity `id` now, run `mutation`; on error restore the previous
    /// value and show `error_title` in a toast. Must be called inside the app (needs the toaster).
    pub fn optimistic_update<Fut>(
        &self,
        id: &str,
        apply: impl FnOnce(&mut T),
        mutation: Fut,
        error_title: impl Into<String>,
    ) where
        Fut: Future<Output = Result<(), ApiError>> + 'static,
    {
        let snapshot = self.map.with_untracked(|m| m.get(id).cloned());
        self.update(id, apply);
        let store = *self;
        let id = id.to_owned();
        let toasts = use_toasts();
        let title = error_title.into();
        spawn_local(async move {
            if let Err(err) = mutation.await {
                match snapshot {
                    Some(prev) => {
                        store.map.update(|m| {
                            m.insert(id, prev);
                        });
                    }
                    None => store.remove(&id),
                }
                let err = handle_error(err);
                toasts.error(title, err.to_string());
            }
        });
    }
}

/// Optimistically update any signal: snapshot, `apply`, run `mutation`, restore the
/// snapshot and toast on error.
pub fn optimistic<S, Fut>(
    signal: RwSignal<S>,
    apply: impl FnOnce(&mut S),
    mutation: Fut,
    error_title: impl Into<String>,
) where
    S: Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<(), ApiError>> + 'static,
{
    let snapshot = signal.get_untracked();
    signal.update(apply);
    let toasts = use_toasts();
    let title = error_title.into();
    spawn_local(async move {
        if let Err(err) = mutation.await {
            signal.set(snapshot);
            let err = handle_error(err);
            toasts.error(title, err.to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Item {
        id: String,
        n: u32,
    }
    impl HasId for Item {
        fn id(&self) -> &str {
            &self.id
        }
    }

    #[test]
    fn store_basics() {
        let owner = Owner::new();
        owner.with(|| {
            let s = EntityStore::<Item>::new();
            s.set_all(vec![
                Item {
                    id: "a".into(),
                    n: 1,
                },
                Item {
                    id: "b".into(),
                    n: 2,
                },
            ]);
            assert_eq!(s.ids(), vec!["a", "b"]);
            s.upsert(Item {
                id: "c".into(),
                n: 3,
            });
            assert!(s.update("a", |i| i.n = 10));
            assert_eq!(s.get("a").unwrap().n, 10);
            s.remove("b");
            assert_eq!(s.all().iter().map(|i| i.n).collect::<Vec<_>>(), vec![10, 3]);
        });
    }
}
