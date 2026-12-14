//! Two-factor authentication: TOTP (RFC 6238: HMAC-SHA1, 6 digits, 30-second
//! steps, ±1 step of clock skew), ten one-time recovery codes, remembered
//! devices, and a per-teammate limit on wrong codes.
//!
//! - Enrollment: [`begin_enrollment`] stores a new encrypted secret (pending)
//!   and returns it with an `otpauth://` URL and a QR code (SVG);
//!   [`confirm_enrollment`] checks a first code, enables 2FA and returns the
//!   recovery codes (shown once; only their SHA-256 is stored).
//! - Log-in: [`verify`] accepts a current TOTP code (each time step only once,
//!   so a code can't be replayed) or an unused recovery code.
//! - [`MAX_FAILURES`] wrong codes within [`FAILURE_WINDOW_MINUTES`] lock the
//!   second step for the rest of the window.

use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha1::Sha1;

use super::{crypto, new_id, prefix};
use crate::{Error, Result, db::Db};

pub const STEP_SECS: u64 = 30;
pub const DIGITS: u32 = 6;
/// Accepted steps before and after the current one.
pub const SKEW: u64 = 1;
pub const RECOVERY_CODE_COUNT: usize = 10;
pub const MAX_FAILURES: i64 = 5;
pub const FAILURE_WINDOW_MINUTES: i64 = 15;
pub const TRUSTED_DEVICE_DAYS: i64 = 30;
pub const ISSUER: &str = "Planio";

/// HOTP (RFC 4226) value for `counter`.
fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(secret).expect("any key length");
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    bin % 10u32.pow(DIGITS)
}

/// The TOTP code for a time step.
pub fn code_for_step(secret: &[u8], step: u64) -> String {
    format!("{:0width$}", hotp(secret, step), width = DIGITS as usize)
}

/// The TOTP code at a Unix time (used by tests and tools).
pub fn code_at(secret: &[u8], unix_secs: u64) -> String {
    code_for_step(secret, unix_secs / STEP_SECS)
}

fn now_secs() -> u64 {
    Utc::now().timestamp().max(0) as u64
}

/// The time step a code matches (current ±[`SKEW`]), compared in constant time.
pub fn matching_step(secret: &[u8], code: &str, unix_secs: u64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != DIGITS as usize || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now = unix_secs / STEP_SECS;
    let mut found = None;
    for step in now.saturating_sub(SKEW)..=now + SKEW {
        if crypto::constant_time_eq(code_for_step(secret, step).as_bytes(), code.as_bytes()) {
            found = Some(step);
        }
    }
    found
}

pub fn base32(secret: &[u8]) -> String {
    data_encoding::BASE32_NOPAD.encode(secret)
}

pub fn decode_base32(s: &str) -> Option<Vec<u8>> {
    let clean: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect::<String>()
        .to_ascii_uppercase();
    data_encoding::BASE32_NOPAD.decode(clean.as_bytes()).ok()
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

/// `otpauth://totp/Planio:<account>?secret=…&issuer=Planio&…`.
pub fn otpauth_url(secret: &[u8], account: &str) -> String {
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECS}",
        enc(ISSUER),
        enc(account),
        base32(secret),
        enc(ISSUER)
    )
}

/// A QR code of `data` as a standalone SVG document.
pub fn qr_svg(data: &str) -> Result<String> {
    use qrcode::{EcLevel, QrCode, render::svg};
    let code = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M)
        .map_err(|e| Error::Internal(format!("qr: {e}")))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

/// What the settings page shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub enabled: bool,
    pub enabled_at: Option<DateTime<Utc>>,
    /// An enrollment waiting for its first code.
    pub pending: bool,
    pub recovery_codes_remaining: i64,
    pub trusted_devices: i64,
}

pub async fn status(db: &Db, teammate_id: &str) -> Result<Status> {
    let row: Option<(Option<DateTime<Utc>>,)> =
        sqlx::query_as("SELECT enabled_at FROM two_factor_totp WHERE teammate_id = $1")
            .bind(teammate_id)
            .fetch_optional(db)
            .await?;
    let (remaining, devices): (i64, i64) = sqlx::query_as(
        r#"SELECT
             (SELECT count(*) FROM two_factor_recovery_codes WHERE teammate_id = $1 AND used_at IS NULL),
             (SELECT count(*) FROM two_factor_trusted_devices WHERE teammate_id = $1 AND expires_at > now())"#,
    )
    .bind(teammate_id)
    .fetch_one(db)
    .await?;
    let enabled_at = row.as_ref().and_then(|r| r.0);
    Ok(Status {
        enabled: enabled_at.is_some(),
        enabled_at,
        pending: row.is_some() && enabled_at.is_none(),
        recovery_codes_remaining: if enabled_at.is_some() { remaining } else { 0 },
        trusted_devices: if enabled_at.is_some() { devices } else { 0 },
    })
}

pub async fn is_enabled(db: &Db, teammate_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM two_factor_totp WHERE teammate_id = $1 AND enabled_at IS NOT NULL)",
    )
    .bind(teammate_id)
    .fetch_one(db)
    .await?)
}

/// A started enrollment: what the authenticator app needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Enrollment {
    /// Base32, for manual entry.
    pub secret: String,
    pub otpauth_url: String,
    pub qr_svg: String,
}

/// Start (or restart) enrollment with a fresh secret. `Conflict` when 2FA is
/// already on (disable it first).
pub async fn begin_enrollment(db: &Db, teammate_id: &str) -> Result<Enrollment> {
    if is_enabled(db, teammate_id).await? {
        return Err(Error::Conflict(
            "two-factor authentication is already on".into(),
        ));
    }
    let email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
        .bind(teammate_id)
        .fetch_one(db)
        .await?;
    let secret = crypto::random_bytes::<20>()?;
    sqlx::query(
        r#"INSERT INTO two_factor_totp (teammate_id, secret) VALUES ($1, $2)
           ON CONFLICT (teammate_id) DO UPDATE
             SET secret = EXCLUDED.secret, enabled_at = NULL, last_step = 0, updated_at = now()"#,
    )
    .bind(teammate_id)
    .bind(crypto::encrypt(&secret)?)
    .execute(db)
    .await?;
    let url = otpauth_url(&secret, &email);
    Ok(Enrollment {
        secret: base32(&secret),
        qr_svg: qr_svg(&url)?,
        otpauth_url: url,
    })
}

/// Like [`begin_enrollment`], but keeps an enrollment started in the last
/// ten minutes (the log-in setup page may be reloaded after scanning).
pub async fn resume_enrollment(db: &Db, teammate_id: &str) -> Result<Enrollment> {
    let row: Option<String> = sqlx::query_scalar(
        r#"SELECT secret FROM two_factor_totp
           WHERE teammate_id = $1 AND enabled_at IS NULL AND updated_at > now() - interval '10 minutes'"#,
    )
    .bind(teammate_id)
    .fetch_optional(db)
    .await?;
    let Some(secret) = row else {
        return begin_enrollment(db, teammate_id).await;
    };
    let secret = crypto::decrypt(&secret)?;
    let email: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
        .bind(teammate_id)
        .fetch_one(db)
        .await?;
    let url = otpauth_url(&secret, &email);
    Ok(Enrollment {
        secret: base32(&secret),
        qr_svg: qr_svg(&url)?,
        otpauth_url: url,
    })
}

/// Turn 2FA on with a first code from the app; returns the recovery codes.
pub async fn confirm_enrollment(db: &Db, teammate_id: &str, code: &str) -> Result<Vec<String>> {
    let row: Option<(String, Option<DateTime<Utc>>)> =
        sqlx::query_as("SELECT secret, enabled_at FROM two_factor_totp WHERE teammate_id = $1")
            .bind(teammate_id)
            .fetch_optional(db)
            .await?;
    let Some((secret, None)) = row else {
        return Err(Error::Invalid(
            "start setting up two-factor authentication first".into(),
        ));
    };
    if too_many_failures(db, teammate_id).await? {
        return Err(Error::Invalid(TOO_MANY.into()));
    }
    let secret = crypto::decrypt(&secret)?;
    let Some(step) = matching_step(&secret, code, now_secs()) else {
        record_failure(db, teammate_id).await?;
        return Err(Error::Invalid(
            "that code didn't match; check the time on your phone and try again".into(),
        ));
    };
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE two_factor_totp SET enabled_at = now(), last_step = $2, updated_at = now() WHERE teammate_id = $1",
    )
    .bind(teammate_id)
    .bind(step as i64)
    .execute(&mut *tx)
    .await?;
    let codes = replace_recovery_codes(&mut tx, teammate_id).await?;
    tx.commit().await?;
    clear_failures(db, teammate_id).await?;
    Ok(codes)
}

pub const TOO_MANY: &str = "too many wrong codes; try again in a few minutes";

/// `xxxxx-xxxxx` from an unambiguous alphabet (no 0/O, 1/I/L).
fn new_recovery_code() -> Result<String> {
    const ALPHABET: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyz";
    let bytes = crypto::random_bytes::<10>()?;
    let chars: String = bytes
        .iter()
        .map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char)
        .collect();
    Ok(format!("{}-{}", &chars[..5], &chars[5..]))
}

fn normalize_recovery_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

async fn replace_recovery_codes(
    conn: &mut sqlx::PgConnection,
    teammate_id: &str,
) -> Result<Vec<String>> {
    sqlx::query("DELETE FROM two_factor_recovery_codes WHERE teammate_id = $1")
        .bind(teammate_id)
        .execute(&mut *conn)
        .await?;
    let mut codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let code = new_recovery_code()?;
        sqlx::query(
            "INSERT INTO two_factor_recovery_codes (id, teammate_id, code_hash) VALUES ($1, $2, $3)",
        )
        .bind(new_id(prefix::RECOVERY_CODE))
        .bind(teammate_id)
        .bind(crypto::sha256_hex(&normalize_recovery_code(&code)))
        .execute(&mut *conn)
        .await?;
        codes.push(code);
    }
    Ok(codes)
}

/// How a second factor was proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    Totp,
    RecoveryCode,
}

/// The result of checking a code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok(Method),
    Wrong,
    TooManyAttempts,
    /// 2FA is off for this teammate.
    NotEnabled,
}

pub async fn too_many_failures(db: &Db, teammate_id: &str) -> Result<bool> {
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM two_factor_failures WHERE teammate_id = $1 AND created_at > now() - make_interval(mins => $2)",
    )
    .bind(teammate_id)
    .bind(FAILURE_WINDOW_MINUTES as i32)
    .fetch_one(db)
    .await?;
    Ok(n >= MAX_FAILURES)
}

async fn record_failure(db: &Db, teammate_id: &str) -> Result<()> {
    sqlx::query("INSERT INTO two_factor_failures (teammate_id) VALUES ($1)")
        .bind(teammate_id)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM two_factor_failures WHERE created_at < now() - interval '1 day'")
        .execute(db)
        .await?;
    Ok(())
}

async fn clear_failures(db: &Db, teammate_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM two_factor_failures WHERE teammate_id = $1")
        .bind(teammate_id)
        .execute(db)
        .await?;
    Ok(())
}

/// Check a TOTP code or a recovery code. A TOTP code's time step must be
/// newer than the last accepted one; a recovery code is used up.
pub async fn verify(db: &Db, teammate_id: &str, code: &str) -> Result<Outcome> {
    let secret: Option<String> = sqlx::query_scalar(
        "SELECT secret FROM two_factor_totp WHERE teammate_id = $1 AND enabled_at IS NOT NULL",
    )
    .bind(teammate_id)
    .fetch_optional(db)
    .await?;
    let Some(secret) = secret else {
        return Ok(Outcome::NotEnabled);
    };
    if too_many_failures(db, teammate_id).await? {
        return Ok(Outcome::TooManyAttempts);
    }
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let outcome = if digits.len() == DIGITS as usize && digits.bytes().all(|b| b.is_ascii_digit()) {
        let secret = crypto::decrypt(&secret)?;
        match matching_step(&secret, &digits, now_secs()) {
            Some(step) => {
                // Atomic: two requests with the same code can't both win.
                let n = sqlx::query(
                    "UPDATE two_factor_totp SET last_step = $2, updated_at = now() WHERE teammate_id = $1 AND last_step < $2",
                )
                .bind(teammate_id)
                .bind(step as i64)
                .execute(db)
                .await?
                .rows_affected();
                if n == 1 {
                    Outcome::Ok(Method::Totp)
                } else {
                    Outcome::Wrong
                }
            }
            None => Outcome::Wrong,
        }
    } else {
        let hash = crypto::sha256_hex(&normalize_recovery_code(code));
        let used: Option<String> = sqlx::query_scalar(
            r#"UPDATE two_factor_recovery_codes SET used_at = now()
               WHERE teammate_id = $1 AND code_hash = $2 AND used_at IS NULL RETURNING id"#,
        )
        .bind(teammate_id)
        .bind(hash)
        .fetch_optional(db)
        .await?;
        if used.is_some() {
            Outcome::Ok(Method::RecoveryCode)
        } else {
            Outcome::Wrong
        }
    };
    match outcome {
        Outcome::Ok(_) => clear_failures(db, teammate_id).await?,
        _ => record_failure(db, teammate_id).await?,
    }
    Ok(outcome)
}

/// `verify` as a `Result` for settings actions that need a fresh code.
pub async fn require_code(db: &Db, teammate_id: &str, code: &str) -> Result<Method> {
    match verify(db, teammate_id, code).await? {
        Outcome::Ok(m) => Ok(m),
        Outcome::TooManyAttempts => Err(Error::Invalid(TOO_MANY.into())),
        Outcome::NotEnabled => Err(Error::Invalid("two-factor authentication is off".into())),
        Outcome::Wrong => Err(Error::Invalid("that code didn't match".into())),
    }
}

/// Turn 2FA off: needs the password (when the account has one) and a code.
pub async fn disable(db: &Db, teammate_id: &str, password: &str, code: &str) -> Result<()> {
    if super::has_password(db, teammate_id).await?
        && !super::check_password(db, teammate_id, password).await?
    {
        return Err(Error::Invalid("incorrect password".into()));
    }
    require_code(db, teammate_id, code).await?;
    let mut tx = db.begin().await?;
    for sql in [
        "DELETE FROM two_factor_totp WHERE teammate_id = $1",
        "DELETE FROM two_factor_recovery_codes WHERE teammate_id = $1",
        "DELETE FROM two_factor_trusted_devices WHERE teammate_id = $1",
    ] {
        sqlx::query(sql).bind(teammate_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// New recovery codes (the old ones stop working); needs a current code.
pub async fn regenerate_recovery_codes(
    db: &Db,
    teammate_id: &str,
    code: &str,
) -> Result<Vec<String>> {
    require_code(db, teammate_id, code).await?;
    let mut tx = db.begin().await?;
    let codes = replace_recovery_codes(&mut tx, teammate_id).await?;
    tx.commit().await?;
    Ok(codes)
}

/// Remember this browser for [`TRUSTED_DEVICE_DAYS`]: returns the cookie
/// token (only its hash is stored).
pub async fn trust_device(db: &Db, teammate_id: &str, user_agent: Option<&str>) -> Result<String> {
    let token = crypto::random_token()?;
    sqlx::query(
        r#"INSERT INTO two_factor_trusted_devices (id, teammate_id, token_hash, user_agent, expires_at)
           VALUES ($1, $2, $3, $4, $5)"#,
    )
    .bind(new_id(prefix::TRUSTED_DEVICE))
    .bind(teammate_id)
    .bind(crypto::sha256_hex(&token))
    .bind(user_agent)
    .bind(Utc::now() + Duration::days(TRUSTED_DEVICE_DAYS))
    .execute(db)
    .await?;
    Ok(token)
}

/// Is this cookie token a remembered device of the teammate?
pub async fn device_trusted(db: &Db, teammate_id: &str, token: &str) -> Result<bool> {
    let id: Option<String> = sqlx::query_scalar(
        r#"UPDATE two_factor_trusted_devices SET last_used_at = now()
           WHERE teammate_id = $1 AND token_hash = $2 AND expires_at > now() RETURNING id"#,
    )
    .bind(teammate_id)
    .bind(crypto::sha256_hex(token))
    .fetch_optional(db)
    .await?;
    Ok(id.is_some())
}

/// Forget every remembered device.
pub async fn forget_devices(db: &Db, teammate_id: &str) -> Result<u64> {
    Ok(
        sqlx::query("DELETE FROM two_factor_trusted_devices WHERE teammate_id = $1")
            .bind(teammate_id)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 appendix B (SHA1, 8 digits) truncated to 6 digits.
        let secret = b"12345678901234567890";
        assert_eq!(code_at(secret, 59), "287082");
        assert_eq!(code_at(secret, 1_111_111_109), "081804");
        assert_eq!(code_at(secret, 1_234_567_890), "005924");
        assert_eq!(code_at(secret, 2_000_000_000), "279037");
    }

    #[test]
    fn skew_and_format() {
        let secret = b"12345678901234567890";
        let t = 1_234_567_890;
        assert_eq!(matching_step(secret, &code_at(secret, t), t), Some(t / 30));
        assert_eq!(
            matching_step(secret, &code_at(secret, t - 30), t),
            Some(t / 30 - 1)
        );
        assert_eq!(matching_step(secret, &code_at(secret, t - 90), t), None);
        assert_eq!(matching_step(secret, "12345", t), None);
        assert_eq!(matching_step(secret, "abcdef", t), None);
        let s = base32(secret);
        assert_eq!(decode_base32(&s.to_lowercase()).unwrap(), secret);
        assert!(otpauth_url(secret, "a@b.c").starts_with("otpauth://totp/Planio:a%40b.c?secret="));
        assert!(qr_svg("otpauth://totp/x").unwrap().contains("<svg"));
        let c = new_recovery_code().unwrap();
        assert_eq!(c.len(), 11);
        assert_eq!(normalize_recovery_code(&c.to_uppercase()).len(), 10);
    }
}
