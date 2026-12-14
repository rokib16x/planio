//! Relay-style pagination shared by every `xs(after, first, before, last, where)`
//! query. Rows are ordered by id (ULIDs sort by creation time).

use async_graphql::SimpleObject;

use crate::scalars::Cursor;

#[derive(SimpleObject, Debug, Clone, Default)]
pub struct PageInfo {
    pub has_next_page: bool,
    pub has_previous_page: bool,
    pub start_cursor: Option<Cursor>,
    pub end_cursor: Option<Cursor>,
}

pub struct PageArgs {
    pub after: Option<Cursor>,
    pub first: Option<i32>,
    pub before: Option<Cursor>,
    pub last: Option<i32>,
}

pub const MAX_PAGE: i64 = 1000;

impl PageArgs {
    pub fn validate(&self) -> async_graphql::Result<()> {
        if self.first.is_some_and(|n| n < 0) || self.last.is_some_and(|n| n < 0) {
            return Err("first/last must be non-negative".into());
        }
        Ok(())
    }
}

/// Slice an id-ordered window. `rows` must already respect `after`/`before`
/// and be ordered ascending; at most `limit + 1` rows from the relevant end.
pub fn page<T>(
    mut rows: Vec<T>,
    args: &PageArgs,
    id_of: impl Fn(&T) -> &str,
) -> (Vec<(Cursor, T)>, PageInfo) {
    let mut info = PageInfo {
        has_previous_page: args.after.is_some(),
        has_next_page: args.before.is_some(),
        ..Default::default()
    };
    if let Some(first) = args.first
        && rows.len() > first as usize
    {
        rows.truncate(first as usize);
        info.has_next_page = true;
    }
    if let Some(last) = args.last
        && rows.len() > last as usize
    {
        rows.drain(..rows.len() - last as usize);
        info.has_previous_page = true;
    }
    let edges: Vec<(Cursor, T)> = rows
        .into_iter()
        .map(|r| (Cursor(id_of(&r).to_owned()), r))
        .collect();
    info.start_cursor = edges.first().map(|(c, _)| c.clone());
    info.end_cursor = edges.last().map(|(c, _)| c.clone());
    (edges, info)
}
