//! Email/password authentication with short-lived JWT access tokens and
//! revocable refresh sessions.

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{Duration, Utc};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use std::{
    collections::HashMap,
    sync::{Arc, OnceLock, RwLock},
    time::{Duration as StdDuration, Instant},
};

use crate::{Error, Result, db::Db, id::new_id};

pub const ACCESS_TOKEN_TTL_MINUTES: i64 = 15;
pub const REFRESH_TOKEN_TTL_DAYS: i64 = 30;
const SESSION_PREFIX: &str = "0SE";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// Teammate id.
    pub sub: String,
    /// Session id, so revoking a session invalidates its access tokens on refresh.
    pub sid: String,
    pub exp: i64,
    pub iat: i64,
}

/// Recently revoked session ids: their access tokens are refused at once
/// instead of working until they expire (≤ [`ACCESS_TOKEN_TTL_MINUTES`]).
///
/// Fed locally by the revoke functions and, across instances, by the event
/// bus listener (`events::EventBus::connect`), which receives a NOTIFY from the
/// `sessions_notify_revoked` trigger (migration `0012`) for every revoked or
/// deleted live session. Entries are kept only while an access token of the
/// session could still be valid, so the set stays small.
#[derive(Default)]
pub struct Revocations {
    revoked: RwLock<HashMap<String, Instant>>,
}

impl Revocations {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The process-wide set that [`AuthKeys::new`] checks.
    pub fn global() -> &'static Arc<Revocations> {
        static GLOBAL: OnceLock<Arc<Revocations>> = OnceLock::new();
        GLOBAL.get_or_init(Revocations::new)
    }

    /// How long an entry is kept: the access token lifetime plus clock slack.
    fn ttl() -> StdDuration {
        StdDuration::from_secs(ACCESS_TOKEN_TTL_MINUTES as u64 * 60 + 120)
    }

    pub fn insert(&self, session_id: &str) {
        let mut map = self.revoked.write().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, at| now.duration_since(*at) < Self::ttl());
        map.insert(session_id.to_owned(), now);
    }

    pub fn contains(&self, session_id: &str) -> bool {
        let map = self.revoked.read().unwrap_or_else(|e| e.into_inner());
        map.get(session_id)
            .is_some_and(|at| at.elapsed() < Self::ttl())
    }

    pub fn len(&self) -> usize {
        self.revoked.read().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reload the sessions revoked while their access tokens may still be
    /// valid (at startup and after the listener reconnects, when
    /// notifications may have been missed).
    pub async fn resync(&self, db: &Db) -> Result<usize> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM sessions WHERE revoked_at > now() - make_interval(secs => $1)",
        )
        .bind(Self::ttl().as_secs_f64())
        .fetch_all(db)
        .await?;
        for id in &ids {
            self.insert(id);
        }
        Ok(ids.len())
    }
}

/// Record locally that these sessions were revoked (other instances learn it
/// from the `sessions` trigger's NOTIFY).
pub fn note_revoked<S: AsRef<str>>(session_ids: impl IntoIterator<Item = S>) {
    for id in session_ids {
        Revocations::global().insert(id.as_ref());
    }
}

#[derive(Clone)]
pub struct AuthKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
    revocations: Arc<Revocations>,
}

impl AuthKeys {
    /// Keys that check the process-wide [`Revocations::global`] set.
    pub fn new(secret: &[u8]) -> Result<Self> {
        Self::with_revocations(secret, Revocations::global().clone())
    }

    /// Keys that check their own revocation set (tests run several
    /// "instances" in one process).
    pub fn with_revocations(secret: &[u8], revocations: Arc<Revocations>) -> Result<Self> {
        if secret.len() < 32 {
            return Err(Error::Invalid(
                "AUTH_SECRET must be at least 32 bytes".into(),
            ));
        }
        let bad_key = |e: jsonwebtoken::errors::Error| Error::Internal(format!("auth key: {e}"));
        Ok(Self {
            encoding: EncodingKey::from_secret(secret).map_err(bad_key)?,
            decoding: DecodingKey::from_secret(secret).map_err(bad_key)?,
            revocations,
        })
    }

    pub fn revocations(&self) -> &Arc<Revocations> {
        &self.revocations
    }

    pub fn issue_access_token(&self, teammate_id: &str, session_id: &str) -> Result<String> {
        let now = Utc::now();
        let claims = Claims {
            sub: teammate_id.to_owned(),
            sid: session_id.to_owned(),
            iat: now.timestamp(),
            exp: (now + Duration::minutes(ACCESS_TOKEN_TTL_MINUTES)).timestamp(),
        };
        encode(&Header::default(), &claims, &self.encoding)
            .map_err(|e| Error::Internal(format!("token encode: {e}")))
    }

    /// Check an access token: signature, expiry, and that its session has not
    /// been revoked.
    pub fn verify_access_token(&self, token: &str) -> Result<Claims> {
        let claims = decode::<Claims>(token, &self.decoding, &Validation::default())
            .map(|d| d.claims)
            .map_err(|_| Error::Unauthorized)?;
        if self.revocations.contains(&claims.sid) {
            return Err(Error::Unauthorized);
        }
        Ok(claims)
    }
}

/// How long the "password accepted, second step pending" state lasts.
pub const PENDING_LOGIN_TTL_MINUTES: i64 = 10;
const PENDING_AUDIENCE: &str = "planio:pending-login";

/// A signed, short-lived "first factor passed" state (the `planio_2fa`
/// cookie, or the `challenge` JSON clients send back). It can't be used as
/// an access token: it has an audience access tokens don't accept and no
/// session id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingLogin {
    pub sub: String,
    /// `two_factor` (enter a code) or `two_factor_setup` (a workspace
    /// requires 2FA and it is off).
    pub purpose: String,
    /// How the first factor was proven: `password` or `sso:<provider>`.
    pub method: String,
    pub aud: String,
    pub exp: i64,
    pub iat: i64,
}

impl AuthKeys {
    pub fn issue_pending_login(
        &self,
        teammate_id: &str,
        purpose: &str,
        method: &str,
    ) -> Result<String> {
        let now = Utc::now();
        let claims = PendingLogin {
            sub: teammate_id.to_owned(),
            purpose: purpose.to_owned(),
            method: method.to_owned(),
            aud: PENDING_AUDIENCE.to_owned(),
            iat: now.timestamp(),
            exp: (now + Duration::minutes(PENDING_LOGIN_TTL_MINUTES)).timestamp(),
        };
        encode(&Header::default(), &claims, &self.encoding)
            .map_err(|e| Error::Internal(format!("token encode: {e}")))
    }

    pub fn verify_pending_login(&self, token: &str) -> Result<PendingLogin> {
        let mut v = Validation::default();
        v.set_audience(&[PENDING_AUDIENCE]);
        v.leeway = 0;
        decode::<PendingLogin>(token, &self.decoding, &v)
            .map(|d| d.claims)
            .map_err(|_| Error::Unauthorized)
    }
}

pub fn hash_password(password: &str) -> Result<String> {
    validate_password(password)?;
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| Error::Internal(format!("hash: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

pub fn validate_password(password: &str) -> Result<()> {
    if password.chars().count() < 8 {
        return Err(Error::Invalid(
            "password must be at least 8 characters".into(),
        ));
    }
    Ok(())
}

pub fn normalize_email(email: &str) -> Result<String> {
    let email = email.trim().to_lowercase();
    let valid = email
        .split_once('@')
        .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'));
    if !valid {
        return Err(Error::Invalid("enter a valid email address".into()));
    }
    Ok(email)
}

fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

fn random_secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Internal(format!("rng: {e}")))?;
    Ok(hex::encode(bytes))
}

/// Tokens returned after sign-up, log-in or refresh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub teammate_id: String,
    pub access_token: String,
    /// `<session id>.<secret>`; only its hash is stored.
    pub refresh_token: String,
    pub refresh_expires_at: chrono::DateTime<Utc>,
}

/// Start a new session for a teammate.
pub async fn create_session(
    db: &Db,
    keys: &AuthKeys,
    teammate_id: &str,
    user_agent: Option<&str>,
) -> Result<Tokens> {
    let session_id = new_id(SESSION_PREFIX);
    let secret = random_secret()?;
    let expires_at = Utc::now() + Duration::days(REFRESH_TOKEN_TTL_DAYS);
    sqlx::query(
        r#"INSERT INTO sessions (id, teammate_id, refresh_token_hash, user_agent, expires_at)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(&session_id)
    .bind(teammate_id)
    .bind(sha256_hex(&secret))
    .bind(user_agent)
    .bind(expires_at)
    .execute(db)
    .await?;
    Ok(Tokens {
        teammate_id: teammate_id.to_owned(),
        access_token: keys.issue_access_token(teammate_id, &session_id)?,
        refresh_token: format!("{session_id}.{secret}"),
        refresh_expires_at: expires_at,
    })
}

/// Exchange a refresh token for a new access token and extend the session.
///
/// The refresh secret is not rotated: server rendering and the browser may
/// refresh concurrently with the same cookie, and rotation would make one of
/// them look like token reuse. Sessions stay revocable (`revoke_session`).
pub async fn refresh_session(db: &Db, keys: &AuthKeys, refresh_token: &str) -> Result<Tokens> {
    let (session_id, secret) = refresh_token.split_once('.').ok_or(Error::Unauthorized)?;
    let expires_at = Utc::now() + Duration::days(REFRESH_TOKEN_TTL_DAYS);
    let teammate_id: Option<String> = sqlx::query_scalar(
        r#"UPDATE sessions SET expires_at = $3, last_used_at = now()
           WHERE id = $1 AND refresh_token_hash = $2 AND revoked_at IS NULL AND expires_at > now()
           RETURNING teammate_id"#,
    )
    .bind(session_id)
    .bind(sha256_hex(secret))
    .bind(expires_at)
    .fetch_optional(db)
    .await?;
    let teammate_id = teammate_id.ok_or(Error::Unauthorized)?;
    // A workspace requires 2FA and the grace period for setting it up ended:
    // sign in again (and set it up). See `repo::security::policy`.
    if !crate::repo::security::policy::refresh_allowed(db, &teammate_id).await? {
        return Err(Error::Unauthorized);
    }
    Ok(Tokens {
        access_token: keys.issue_access_token(&teammate_id, session_id)?,
        refresh_token: refresh_token.to_owned(),
        refresh_expires_at: expires_at,
        teammate_id,
    })
}

pub async fn revoke_session(db: &Db, session_id: &str) -> Result<()> {
    sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
        .bind(session_id)
        .execute(db)
        .await?;
    note_revoked([session_id]);
    Ok(())
}

/// Revoke every session of a teammate ("log out everywhere").
pub async fn revoke_all_sessions(db: &Db, teammate_id: &str) -> Result<()> {
    let ids: Vec<String> = sqlx::query_scalar(
        "UPDATE sessions SET revoked_at = now() WHERE teammate_id = $1 AND revoked_at IS NULL RETURNING id",
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?;
    note_revoked(&ids);
    Ok(())
}

/// Look up a teammate by email and check the password.
pub async fn authenticate(db: &Db, email: &str, password: &str) -> Result<String> {
    let email = normalize_email(email)?;
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT id, password_hash FROM teammates WHERE lower(email) = $1")
            .bind(&email)
            .fetch_optional(db)
            .await?;
    match row {
        Some((id, Some(hash))) if verify_password(password, &hash) => Ok(id),
        _ => Err(Error::Invalid("incorrect email or password".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_login_is_not_an_access_token() {
        let keys = AuthKeys::new(&[7u8; 32]).unwrap();
        let pending = keys
            .issue_pending_login("0ACx", "two_factor", "password")
            .unwrap();
        assert!(keys.verify_access_token(&pending).is_err());
        assert_eq!(keys.verify_pending_login(&pending).unwrap().sub, "0ACx");
        let access = keys.issue_access_token("0ACx", "0SEy").unwrap();
        assert!(keys.verify_pending_login(&access).is_err());
    }
}
