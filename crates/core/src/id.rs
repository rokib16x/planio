//! Prefixed ULIDs used as global IDs: a 3-character
//! entity prefix followed by a 26-character ULID (e.g. `0BA01J...` for tasks).

/// A table whose primary key is a prefixed ULID.
pub trait Prefixed {
    const PREFIX: &'static str;
    const TABLE: &'static str;

    /// A new ID for this entity.
    #[cfg(feature = "server")]
    fn new_id() -> String {
        new_id(Self::PREFIX)
    }
}

/// A new prefixed ULID.
#[cfg(feature = "server")]
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", ulid::Ulid::new())
}

/// The table an ID belongs to, from its prefix (used by the `node` query).
pub fn table_for(id: &str) -> Option<&'static str> {
    crate::models::TABLE_PREFIXES
        .iter()
        .find(|(p, _)| id.starts_with(p))
        .map(|(_, t)| *t)
}
