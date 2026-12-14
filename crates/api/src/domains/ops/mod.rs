//! Ops domain group. Owned by one area; register sub-modules in the merges below.

use async_graphql::{MergedObject, MergedSubscription, Object, Subscription};
use futures::Stream;

#[derive(MergedObject, Default)]
pub struct OpsQuery(PlaceholderOpsQuery);

#[derive(MergedObject, Default)]
pub struct OpsMutation(PlaceholderOpsMutation);

#[derive(MergedSubscription, Default)]
pub struct OpsSubscription(PlaceholderOpsSubscription);

// Placeholders keep the schema valid until real fields exist; remove them then.
#[derive(Default)]
pub struct PlaceholderOpsQuery;
#[Object]
impl PlaceholderOpsQuery {
    #[graphql(visible = false)]
    async fn _ops_placeholder(&self) -> bool {
        true
    }
}
#[derive(Default)]
pub struct PlaceholderOpsMutation;
#[Object]
impl PlaceholderOpsMutation {
    #[graphql(visible = false)]
    async fn _ops_placeholder(&self) -> bool {
        true
    }
}
#[derive(Default)]
pub struct PlaceholderOpsSubscription;
#[Subscription]
impl PlaceholderOpsSubscription {
    #[graphql(visible = false)]
    async fn _ops_placeholder(&self) -> impl Stream<Item = bool> {
        futures::stream::empty()
    }
}
