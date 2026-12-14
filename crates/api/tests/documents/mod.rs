//! GraphQL documents the integration tests run, one operation per
//! `<name>.graphql` file (with every fragment it spreads).
//!
//! Most are copies of the Planio app's documents (`crates/app/src/graphql.rs`
//! and `crates/app/src/features/*/graphql.rs`); the first line of each names
//! the const it was taken from, so the API keeps serving exactly what the app
//! sends. Refresh a copy when the app's document changes. Files marked
//! "Test-only document" cover operations the app does not use yet.
//!
//! (`planio-app` is not a dev-dependency of `planio-api`, so the tests can't
//! use the consts directly.)

/// The document `tests/documents/<name>.graphql`.
pub fn get(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/documents")
        .join(format!("{name}.graphql"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}
