//! Personal access tokens (`api_tokens`).

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use super::{
    PAT_PREFIX, TokenIdentity, TokenKind, hash_secret, normalize_scopes, random_secret, touch,
    verify_secret,
};
use crate::{Error, Result, db::Db, id::new_id};

/// Id prefix of `api_tokens` rows.
pub const API_TOKEN_ID_PREFIX: &str = "0XA";
/// Longest allowed expiry.
pub const MAX_EXPIRY_DAYS: i32 = 366;
/// Most live tokens one teammate may have.
pub const MAX_TOKENS_PER_TEAMMATE: i64 = 50;

/// Row of `api_tokens` (without the hash).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ApiToken {
    pub id: String,
    pub teammate_id: String,
    pub name: String,
    pub hint: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
}

const COLUMNS: &str =
    "id, teammate_id, name, hint, scopes, created_at, last_used_at, expires_at, revoked_at";

/// A token as returned by `create_api_token`: the row and its plaintext,
/// which is never stored or shown again.
#[derive(Debug, Clone)]
pub struct CreatedApiToken {
    pub token: ApiToken,
    pub plaintext: String,
}

/// Create a personal access token for `teammate_id`.
pub async fn create_api_token(
    db: &Db,
    teammate_id: &str,
    name: &str,
    scopes: &[String],
    expires_in_days: Option<i32>,
) -> Result<CreatedApiToken> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Invalid(
            "give the token a name (up to 100 characters)".into(),
        ));
    }
    let scopes = normalize_scopes(scopes)?;
    let expires_at = match expires_in_days {
        None => None,
        Some(d) if (1..=MAX_EXPIRY_DAYS).contains(&d) => {
            Some(Utc::now() + Duration::days(d.into()))
        }
        Some(_) => {
            return Err(Error::Invalid(format!(
                "expiry must be between 1 and {MAX_EXPIRY_DAYS} days"
            )));
        }
    };
    let live: i64 = sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM api_tokens WHERE teammate_id = $1 AND revoked_at IS NULL
           AND (expires_at IS NULL OR expires_at > now())"#,
    )
    .bind(teammate_id)
    .fetch_one(db)
    .await?;
    if live >= MAX_TOKENS_PER_TEAMMATE {
        return Err(Error::Invalid(
            "too many tokens; revoke one you no longer use".into(),
        ));
    }
    let id = new_id(API_TOKEN_ID_PREFIX);
    let secret = random_secret()?;
    let plaintext = format!("{PAT_PREFIX}{id}_{secret}");
    let hint = secret[secret.len() - 4..].to_owned();
    let token: ApiToken = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO api_tokens (id, teammate_id, name, secret_hash, hint, scopes, expires_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING {COLUMNS}"#
    )))
    .bind(&id)
    .bind(teammate_id)
    .bind(name)
    .bind(hash_secret(&secret))
    .bind(&hint)
    .bind(&scopes)
    .bind(expires_at)
    .fetch_one(db)
    .await?;
    Ok(CreatedApiToken { token, plaintext })
}

/// The teammate's tokens that are not revoked (expired ones included, so they
/// can be seen and cleaned up), newest first.
pub async fn list_api_tokens(db: &Db, teammate_id: &str) -> Result<Vec<ApiToken>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {COLUMNS} FROM api_tokens WHERE teammate_id = $1 AND revoked_at IS NULL
           ORDER BY created_at DESC, id DESC"#
    )))
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// Revoke one of the teammate's tokens. Revoking twice is a no-op.
pub async fn revoke_api_token(db: &Db, teammate_id: &str, id: &str) -> Result<ApiToken> {
    let row: Option<ApiToken> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"UPDATE api_tokens SET revoked_at = COALESCE(revoked_at, now())
           WHERE id = $1 AND teammate_id = $2 RETURNING {COLUMNS}"#
    )))
    .bind(id)
    .bind(teammate_id)
    .fetch_optional(db)
    .await?;
    row.ok_or_else(|| Error::NotFound(format!("api token {id}")))
}

pub(super) async fn authenticate_pat(
    db: &Db,
    id: &str,
    secret: &str,
) -> Result<Option<TokenIdentity>> {
    type Row = (String, String, Vec<String>, Option<DateTime<Utc>>);
    let row: Option<Row> = sqlx::query_as(
        r#"SELECT teammate_id, secret_hash, scopes, last_used_at FROM api_tokens
           WHERE id = $1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > now())"#,
    )
    .bind(id)
    .fetch_optional(db)
    .await?;
    let Some((teammate_id, hash, scopes, last_used)) = row else {
        return Ok(None);
    };
    if !verify_secret(secret, &hash) {
        return Ok(None);
    }
    touch(db, "api_tokens", id, last_used).await?;
    Ok(Some(TokenIdentity {
        teammate_id,
        token_id: id.to_owned(),
        kind: TokenKind::Personal,
        scopes,
        client_id: None,
    }))
}
