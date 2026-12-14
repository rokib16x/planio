//! Snapshot of Planio's GraphQL schema.
//!
//! `schema/planio.graphql` (at the repo root) is the full SDL of
//! `planio_api::build_schema`. The test fails with a line diff whenever the
//! live schema changes, so every change to the wire contract shows up in
//! review. After an intended change, rewrite the snapshot with
//!
//! ```sh
//! UPDATE_SCHEMA=1 cargo test -p planio-api --test schema_snapshot
//! ```
//!
//! and commit it together with the code.

use std::path::PathBuf;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schema/planio.graphql")
}

/// Lines only in `old` are prefixed with `-`, lines only in `new` with `+`,
/// with up to `CONTEXT` unchanged lines around each change.
fn line_diff(old: &str, new: &str) -> String {
    const CONTEXT: usize = 3;
    const MAX_LCS: usize = 4000;
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (am, bm) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);

    // (tag, line) for the changed middle part, via a plain LCS table.
    let mut ops: Vec<(char, &str)> = vec![];
    if am.len() > MAX_LCS || bm.len() > MAX_LCS {
        ops.extend(am.iter().map(|l| ('-', *l)));
        ops.extend(bm.iter().map(|l| ('+', *l)));
    } else {
        let mut lcs = vec![vec![0u32; bm.len() + 1]; am.len() + 1];
        for i in (0..am.len()).rev() {
            for j in (0..bm.len()).rev() {
                lcs[i][j] = if am[i] == bm[j] {
                    lcs[i + 1][j + 1] + 1
                } else {
                    lcs[i + 1][j].max(lcs[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < am.len() || j < bm.len() {
            if i < am.len() && j < bm.len() && am[i] == bm[j] {
                ops.push((' ', am[i]));
                i += 1;
                j += 1;
            } else if i < am.len() && (j == bm.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
                ops.push(('-', am[i]));
                i += 1;
            } else {
                ops.push(('+', bm[j]));
                j += 1;
            }
        }
    }

    let mut all: Vec<(char, &str)> = a[..prefix].iter().map(|l| (' ', *l)).collect();
    all.extend(ops);
    all.extend(a[a.len() - suffix..].iter().map(|l| (' ', *l)));
    let changed: Vec<usize> = (0..all.len()).filter(|&k| all[k].0 != ' ').collect();
    let mut out = String::new();
    let mut last_printed: Option<usize> = None;
    for (k, (tag, line)) in all.iter().enumerate() {
        let near = changed
            .iter()
            .any(|&c| k + CONTEXT >= c && k <= c + CONTEXT);
        if !near {
            continue;
        }
        if last_printed.is_some_and(|p| p + 1 != k) {
            out.push_str("...\n");
        }
        out.push_str(&format!("{tag} {line}\n"));
        last_printed = Some(k);
    }
    out
}

#[tokio::test]
async fn schema_matches_snapshot() {
    let db = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://localhost/unused")
        .unwrap();
    let schema = planio_api::build_schema(db, planio_core::events::EventBus::new());
    let live = schema.sdl();
    let path = snapshot_path();

    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::write(&path, &live).unwrap();
        eprintln!("schema_snapshot: wrote {}", path.display());
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read {}: {e}\nrun `UPDATE_SCHEMA=1 cargo test -p planio-api --test schema_snapshot`",
            path.display()
        )
    });
    if committed != live {
        panic!(
            "the GraphQL schema differs from schema/planio.graphql \
             (- snapshot, + live schema):\n\n{}\n\
             If the change is intended, run \
             `UPDATE_SCHEMA=1 cargo test -p planio-api --test schema_snapshot` and commit the snapshot.",
            line_diff(&committed, &live)
        );
    }
}

#[test]
fn line_diff_shows_changes_with_context() {
    let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
    let new = "1\nX\n3\n4\n5\n6\n7\n8\n9\n10\nY\n12\n";
    assert_eq!(
        line_diff(old, new),
        "  1\n- 2\n+ X\n  3\n  4\n  5\n...\n  8\n  9\n  10\n- 11\n+ Y\n  12\n"
    );
}
