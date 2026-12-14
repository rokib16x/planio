#![recursion_limit = "256"]
//! Planio GraphQL API.
//!
//! The full schema is snapshotted in `schema/planio.graphql`
//! (`tests/schema_snapshot.rs` fails when it changes unexpectedly):
//! - `generated/`: entity object types, `*WhereInput` filters, the per-entity
//!   `x(where:)` / `xs(...)` Relay queries. Produced by `scripts/gen_graphql.py`
//!   from `schema/graphql/*.graphql` and `schema/edges.json`.
//! - `domains/`: hand-written mutations, subscriptions and custom queries.

pub mod context;
pub mod domains;
pub mod filter;
pub mod generated;
pub mod relay;
pub mod scalars;
pub mod subscription;
pub mod visibility;

use async_graphql::{MergedObject, MergedSubscription, Schema};
use planio_core::{db::Db, events::EventBus};

pub use context::{ApiState, Viewer};

#[derive(MergedObject, Default)]
#[graphql(name = "Query")]
pub struct QueryRoot(generated::GeneratedQuery, domains::DomainQuery);

#[derive(MergedObject, Default)]
#[graphql(name = "Mutation")]
pub struct MutationRoot(domains::DomainMutation);

#[derive(MergedSubscription, Default)]
#[graphql(name = "Subscription")]
pub struct SubscriptionRoot(domains::DomainSubscription);

pub type PlanioSchema = Schema<QueryRoot, MutationRoot, SubscriptionRoot>;

pub fn build_schema(db: Db, bus: EventBus) -> PlanioSchema {
    Schema::build(
        QueryRoot::default(),
        MutationRoot::default(),
        SubscriptionRoot::default(),
    )
    .data(generated::loaders::data_loader(db.clone()))
    .data(ApiState { db, bus })
    .extension(visibility::VisibilityFilter)
    // Database triggers see who made a change (notifications, task history).
    .extension(domains::notify::actor::ActorScope)
    // Read-only API tokens may not run mutations.
    .extension(domains::access::ScopeGuard)
    // Records security-relevant operations (`domains::security::audit`).
    .extension(domains::security::audit::AuditLog)
    .limit_depth(16)
    .limit_complexity(20_000)
    .finish()
}
