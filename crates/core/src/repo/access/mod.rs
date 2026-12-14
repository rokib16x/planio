//! API access: personal access tokens (`tokens`) and the OAuth 2.1
//! authorization server used by MCP clients (`oauth`).
//!
//! Every credential has the form `plnio_<kind>_<row id>_<secret>`: the row is
//! found by its primary key and the SHA-256 of the secret is compared in
//! constant time, so a database lookup never depends on secret bytes. Only the
//! hash is stored; the plaintext is returned once, when it is issued.

pub mod oauth;
pub mod tokens;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Error, Result, db::Db};

pub use oauth::*;
pub use tokens::*;

/// Personal access token prefix.
pub const PAT_PREFIX: &str = "plnio_pat_";
/// OAuth access token prefix.
pub const OAUTH_ACCESS_PREFIX: &str = "plnio_oat_";
/// OAuth refresh token prefix.
pub const OAUTH_REFRESH_PREFIX: &str = "plnio_ort_";
/// OAuth authorization code prefix.
pub const OAUTH_CODE_PREFIX: &str = "plnio_oac_";
/// OAuth client secret prefix.
pub const OAUTH_CLIENT_SECRET_PREFIX: &str = "plnio_ocs_";

/// Scope that allows queries and subscriptions.
pub const SCOPE_READ: &str = "read";
/// Scope that also allows mutations.
pub const SCOPE_WRITE: &str = "write";
/// Every scope, in canonical order.
pub const ALL_SCOPES: [&str; 2] = [SCOPE_READ, SCOPE_WRITE];

/// How long `last_used_at` may lag behind, to avoid a write per request.
const LAST_USED_GRANULARITY_SECS: f64 = 60.0;

/// Normalize requested scopes: known values only, `write` implies `read`,
/// canonical order, no duplicates. Empty input is an error.
pub fn normalize_scopes<S: AsRef<str>>(scopes: &[S]) -> Result<Vec<String>> {
    let mut read = false;
    let mut write = false;
    for s in scopes {
        match s.as_ref().trim() {
            SCOPE_READ => read = true,
            SCOPE_WRITE => write = true,
            "" => {}
            other => return Err(Error::Invalid(format!("unknown scope `{other}`"))),
        }
    }
    if !read && !write {
        return Err(Error::Invalid("choose at least one scope".into()));
    }
    let mut out = vec![SCOPE_READ.to_owned()];
    if write {
        out.push(SCOPE_WRITE.to_owned());
    }
    Ok(out)
}

/// Space-separated scope string (OAuth `scope` parameter) → normalized scopes.
pub fn parse_scope_param(scope: Option<&str>) -> Result<Vec<String>> {
    match scope.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => normalize_scopes(&s.split_whitespace().collect::<Vec<_>>()),
        None => Ok(ALL_SCOPES.iter().map(|s| (*s).to_owned()).collect()),
    }
}

/// What kind of credential authenticated a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TokenKind {
    /// A personal access token (`plnio_pat_…`).
    Personal,
    /// An OAuth access token (`plnio_oat_…`).
    OAuth,
}

/// The teammate and scopes behind an API token. Requests authenticated with a
/// token carry this (alongside the `Viewer`); browser sessions don't.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenIdentity {
    pub teammate_id: String,
    pub token_id: String,
    pub kind: TokenKind,
    pub scopes: Vec<String>,
    /// The OAuth client, for OAuth access tokens.
    pub client_id: Option<String>,
}

impl TokenIdentity {
    pub fn can_read(&self) -> bool {
        self.scopes
            .iter()
            .any(|s| s == SCOPE_READ || s == SCOPE_WRITE)
    }
    pub fn can_write(&self) -> bool {
        self.scopes.iter().any(|s| s == SCOPE_WRITE)
    }
}

/// SHA-256 of a secret, hex encoded.
pub fn hash_secret(secret: &str) -> String {
    hex::encode(Sha256::digest(secret.as_bytes()))
}

/// Constant-time equality of two byte strings (length is not secret).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    // `black_box` keeps the optimizer from short-circuiting the fold.
    std::hint::black_box(diff) == 0
}

/// Does `secret` hash to `stored_hash`? (constant time)
pub fn verify_secret(secret: &str, stored_hash: &str) -> bool {
    constant_time_eq(hash_secret(secret).as_bytes(), stored_hash.as_bytes())
}

/// 256 random bits, hex encoded.
pub fn random_secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(hex::encode(bytes))
}

/// Split `<prefix><id>_<secret>` into `(id, secret)`.
pub fn split_token<'a>(token: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let rest = token.strip_prefix(prefix)?;
    let (id, secret) = rest.split_once('_')?;
    let id_ok = !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric());
    let secret_ok = secret.len() == 64 && secret.bytes().all(|b| b.is_ascii_hexdigit());
    (id_ok && secret_ok).then_some((id, secret))
}

/// Is this string shaped like one of Planio's API credentials (rather than a
/// session JWT)?
pub fn is_api_token(token: &str) -> bool {
    token.starts_with(PAT_PREFIX) || token.starts_with(OAUTH_ACCESS_PREFIX)
}

fn stale(last_used: Option<DateTime<Utc>>) -> bool {
    last_used.is_none_or(|t| {
        (Utc::now() - t).num_milliseconds() as f64 / 1000.0 >= LAST_USED_GRANULARITY_SECS
    })
}

/// Resolve a bearer credential (personal access token or OAuth access token).
/// `Ok(None)` for anything that isn't a valid, live token; updates
/// `last_used_at` (at most once a minute).
pub async fn authenticate_token(db: &Db, token: &str) -> Result<Option<TokenIdentity>> {
    if let Some((id, secret)) = split_token(token, PAT_PREFIX) {
        return tokens::authenticate_pat(db, id, secret).await;
    }
    if let Some((id, secret)) = split_token(token, OAUTH_ACCESS_PREFIX) {
        return oauth::authenticate_access_token(db, id, secret).await;
    }
    Ok(None)
}

async fn touch(db: &Db, table: &str, id: &str, last_used: Option<DateTime<Utc>>) -> Result<()> {
    if stale(last_used) {
        let sql = format!(r#"UPDATE "{table}" SET last_used_at = now() WHERE id = $1"#);
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .execute(db)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_normalize() {
        assert_eq!(normalize_scopes(&["write"]).unwrap(), vec!["read", "write"]);
        assert_eq!(normalize_scopes(&["read", "read"]).unwrap(), vec!["read"]);
        assert!(normalize_scopes::<&str>(&[]).is_err());
        assert!(normalize_scopes(&["admin"]).is_err());
        assert_eq!(parse_scope_param(None).unwrap(), vec!["read", "write"]);
        assert_eq!(parse_scope_param(Some("read")).unwrap(), vec!["read"]);
    }

    #[test]
    fn tokens_split() {
        let secret = "a".repeat(64);
        let t = format!("{PAT_PREFIX}0XA01ABC_{secret}");
        assert_eq!(
            split_token(&t, PAT_PREFIX),
            Some(("0XA01ABC", secret.as_str()))
        );
        assert_eq!(split_token(&t, OAUTH_ACCESS_PREFIX), None);
        assert_eq!(split_token("plnio_pat_x_short", PAT_PREFIX), None);
        assert!(verify_secret("abc", &hash_secret("abc")));
        assert!(!verify_secret("abd", &hash_secret("abc")));
        assert!(constant_time_eq(b"", b""));
        assert!(!constant_time_eq(b"a", b"ab"));
    }
}
