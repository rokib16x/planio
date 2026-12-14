//! Single sign-on with OpenID Connect (authorization code flow with PKCE
//! S256, `state` and `nonce`).
//!
//! Providers are configured from the environment and only offered when
//! their variables are set ([`SsoConfig::from_env`]):
//!
//! | provider    | variables                                                              |
//! |-------------|------------------------------------------------------------------------|
//! | `google`    | `GOOGLE_OIDC_CLIENT_ID`, `GOOGLE_OIDC_CLIENT_SECRET`                    |
//! | `microsoft` | `MICROSOFT_OIDC_CLIENT_ID`, `MICROSOFT_OIDC_CLIENT_SECRET`, optional `MICROSOFT_OIDC_TENANT` (default `organizations`) |
//! | `oidc`      | `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, optional `OIDC_DISPLAY_NAME` |
//!
//! The redirect URI to register is `<PUBLIC_URL>/auth/sso/<provider>/callback`.
//!
//! **ID token validation**: signature against the issuer's JWKS (fetched via
//! discovery, cached for an hour and refetched at most once a minute when a
//! token names an unknown key), asymmetric algorithms only (RS*, PS*, ES*),
//! `iss` (Microsoft's multi-tenant `{tenantid}` template is resolved from
//! the token's `tid`), `aud` contains our client id (and `azp` is ours when
//! there are several audiences), `exp`/`iat` with 60 s leeway, and `nonce`.
//!
//! **Account linking** ([`resolve_account`]):
//! 1. an identity already linked (provider + subject) signs in that teammate;
//! 2. a signed-in teammate who started the flow from Settings links it;
//! 3. otherwise the email must be verified by the provider (`email_verified`;
//!    for Microsoft, the `xms_edov` claim, since its `email` claim is not
//!    verified by default);
//! 4. an existing teammate with that email is linked only if the account has
//!    no password (else they must log in with the password and link from
//!    Settings: whoever controls the IdP account shouldn't silently take over
//!    a password account);
//! 5. a new email creates the account and runs onboarding.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration as StdDuration, Instant},
};

use chrono::{Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, jwk::JwkSet};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{crypto, new_id, prefix};
use crate::{Error, Result, db::Db, id::Prefixed, models, onboarding};

/// How long a started sign-in may take.
pub const STATE_TTL_MINUTES: i64 = 10;
const DISCOVERY_TTL: StdDuration = StdDuration::from_secs(3600);
const JWKS_REFETCH_MIN: StdDuration = StdDuration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// `google`, `microsoft` or `oidc`.
    pub id: String,
    pub display_name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub scopes: String,
}

#[derive(Debug, Clone, Default)]
pub struct SsoConfig {
    pub providers: Vec<ProviderConfig>,
}

static GLOBAL: OnceLock<SsoConfig> = OnceLock::new();

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

impl SsoConfig {
    pub fn from_env() -> Self {
        let mut providers = vec![];
        let scopes = "openid email profile".to_owned();
        if let (Some(id), Some(secret)) = (
            env("GOOGLE_OIDC_CLIENT_ID"),
            env("GOOGLE_OIDC_CLIENT_SECRET"),
        ) {
            providers.push(ProviderConfig {
                id: "google".into(),
                display_name: "Google".into(),
                issuer: "https://accounts.google.com".into(),
                client_id: id,
                client_secret: secret,
                scopes: scopes.clone(),
            });
        }
        if let (Some(id), Some(secret)) = (
            env("MICROSOFT_OIDC_CLIENT_ID"),
            env("MICROSOFT_OIDC_CLIENT_SECRET"),
        ) {
            let tenant = env("MICROSOFT_OIDC_TENANT").unwrap_or_else(|| "organizations".into());
            providers.push(ProviderConfig {
                id: "microsoft".into(),
                display_name: "Microsoft".into(),
                issuer: format!("https://login.microsoftonline.com/{tenant}/v2.0"),
                client_id: id,
                client_secret: secret,
                scopes: scopes.clone(),
            });
        }
        if let (Some(issuer), Some(id), Some(secret)) = (
            env("OIDC_ISSUER"),
            env("OIDC_CLIENT_ID"),
            env("OIDC_CLIENT_SECRET"),
        ) {
            providers.push(ProviderConfig {
                id: "oidc".into(),
                display_name: env("OIDC_DISPLAY_NAME").unwrap_or_else(|| "SSO".into()),
                issuer: issuer.trim_end_matches('/').to_owned(),
                client_id: id,
                client_secret: secret,
                scopes,
            });
        }
        Self { providers }
    }

    /// Make `cfg` the process-wide configuration (first call wins).
    pub fn install(cfg: SsoConfig) -> &'static SsoConfig {
        GLOBAL.get_or_init(|| cfg)
    }

    /// The process-wide configuration (from the environment unless installed).
    pub fn global() -> &'static SsoConfig {
        GLOBAL.get_or_init(Self::from_env)
    }

    pub fn provider(&self, id: &str) -> Result<&ProviderConfig> {
        self.providers
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("sign-in provider {id}")))
    }
}

/// Public view of a configured provider (for the login buttons).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub display_name: String,
}

pub fn providers(cfg: &SsoConfig) -> Vec<ProviderInfo> {
    cfg.providers
        .iter()
        .map(|p| ProviderInfo {
            id: p.id.clone(),
            display_name: p.display_name.clone(),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Discovery and JWKS (cached)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct Discovery {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub jwks_uri: String,
}

struct Cached {
    discovery: Discovery,
    fetched: Instant,
    jwks: Option<(Arc<JwkSet>, Instant)>,
}

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(StdDuration::from_secs(10))
            .redirect(reqwest::redirect::Policy::limited(3))
            .user_agent("Planio-SSO/1")
            .build()
            .expect("http client")
    })
}

/// Only https, except for loopback issuers (development and tests).
fn check_url(url: &str) -> Result<()> {
    let parsed = url::Url::parse(url).map_err(|_| Error::Internal(format!("bad URL {url}")))?;
    let loopback = matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback) {
        Ok(())
    } else {
        Err(Error::Internal(format!("refusing non-https URL {url}")))
    }
}

async fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    check_url(url)?;
    let res = http()
        .get(url)
        .send()
        .await
        .map_err(|e| Error::Internal(format!("fetch {url}: {e}")))?;
    if !res.status().is_success() {
        return Err(Error::Internal(format!("fetch {url}: {}", res.status())));
    }
    let bytes = res
        .bytes()
        .await
        .map_err(|e| Error::Internal(format!("fetch {url}: {e}")))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Internal(format!("parse {url}: {e}")))
}

pub async fn discovery(p: &ProviderConfig) -> Result<Discovery> {
    if let Some(c) = cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&p.issuer)
        && c.fetched.elapsed() < DISCOVERY_TTL
    {
        return Ok(c.discovery.clone());
    }
    let d: Discovery = get_json(&format!(
        "{}/.well-known/openid-configuration",
        p.issuer.trim_end_matches('/')
    ))
    .await?;
    for url in [&d.authorization_endpoint, &d.token_endpoint, &d.jwks_uri] {
        check_url(url)?;
    }
    cache().lock().unwrap_or_else(|e| e.into_inner()).insert(
        p.issuer.clone(),
        Cached {
            discovery: d.clone(),
            fetched: Instant::now(),
            jwks: None,
        },
    );
    Ok(d)
}

/// The issuer's keys; `refresh` refetches unless fetched within a minute.
async fn jwks(p: &ProviderConfig, d: &Discovery, refresh: bool) -> Result<Arc<JwkSet>> {
    if let Some(c) = cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&p.issuer)
        && let Some((set, at)) = &c.jwks
        && (!refresh || at.elapsed() < JWKS_REFETCH_MIN)
        && at.elapsed() < DISCOVERY_TTL
    {
        return Ok(set.clone());
    }
    let set: Arc<JwkSet> = Arc::new(get_json(&d.jwks_uri).await?);
    if let Some(c) = cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_mut(&p.issuer)
    {
        c.jwks = Some((set.clone(), Instant::now()));
    }
    Ok(set)
}

/// Forget cached discovery documents and keys (tests).
pub fn clear_cache() {
    cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// ---------------------------------------------------------------------------
// The flow
// ---------------------------------------------------------------------------

fn random_urlsafe() -> Result<String> {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    Ok(URL_SAFE_NO_PAD.encode(crypto::random_bytes::<32>()?))
}

/// Start a sign-in: stores the one-time state and returns the provider URL
/// to redirect to. `link_teammate` is set when a signed-in teammate links
/// the provider from Settings.
pub async fn start(
    db: &Db,
    p: &ProviderConfig,
    redirect_uri: &str,
    next: Option<&str>,
    link_teammate: Option<&str>,
) -> Result<String> {
    let d = discovery(p).await?;
    let state = random_urlsafe()?;
    let nonce = random_urlsafe()?;
    let verifier = random_urlsafe()?;
    sqlx::query("DELETE FROM sso_login_states WHERE expires_at < now()")
        .execute(db)
        .await?;
    sqlx::query(
        r#"INSERT INTO sso_login_states (state_hash, provider, nonce, pkce_verifier, next, link_teammate_id, expires_at)
           VALUES ($1, $2, $3, $4, $5, $6, $7)"#,
    )
    .bind(crypto::sha256_hex(&state))
    .bind(&p.id)
    .bind(&nonce)
    .bind(crypto::encrypt(verifier.as_bytes())?)
    .bind(next)
    .bind(link_teammate)
    .bind(Utc::now() + Duration::minutes(STATE_TTL_MINUTES))
    .execute(db)
    .await?;
    let mut url = url::Url::parse(&d.authorization_endpoint)
        .map_err(|_| Error::Internal("bad authorization endpoint".into()))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &p.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", &p.scopes)
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair(
            "code_challenge",
            &crate::repo::access::oauth::pkce_s256(&verifier),
        )
        .append_pair("code_challenge_method", "S256");
    if p.id == "google" {
        url.query_pairs_mut()
            .append_pair("prompt", "select_account");
    }
    Ok(url.to_string())
}

/// A consumed state.
#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub provider: String,
    pub nonce: String,
    pub verifier: String,
    pub next: Option<String>,
    pub link_teammate_id: Option<String>,
}

/// `(provider, nonce, encrypted verifier, next, link teammate)`.
type StateRow = (String, String, String, Option<String>, Option<String>);

/// Consume a state (one use; must match the provider and not be expired).
pub async fn take_state(db: &Db, provider: &str, state: &str) -> Result<PendingLogin> {
    let row: Option<StateRow> = sqlx::query_as(
        r#"DELETE FROM sso_login_states WHERE state_hash = $1 AND expires_at > now()
           RETURNING provider, nonce, pkce_verifier, next, link_teammate_id"#,
    )
    .bind(crypto::sha256_hex(state))
    .fetch_optional(db)
    .await?;
    let Some((p, nonce, verifier, next, link)) = row else {
        return Err(Error::Invalid(
            "this sign-in link expired or was already used; try again".into(),
        ));
    };
    if p != provider {
        return Err(Error::Invalid("sign-in provider mismatch".into()));
    }
    Ok(PendingLogin {
        provider: p,
        nonce,
        verifier: String::from_utf8(crypto::decrypt(&verifier)?)
            .map_err(|_| Error::Internal("verifier".into()))?,
        next,
        link_teammate_id: link,
    })
}

/// The claims we use from a validated ID token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdentityClaims {
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub name: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
}

/// Exchange the code (client_secret_post + PKCE verifier) for tokens.
async fn exchange_code(
    p: &ProviderConfig,
    d: &Discovery,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<String> {
    check_url(&d.token_endpoint)?;
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("grant_type", "authorization_code")
        .append_pair("code", code)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("client_id", &p.client_id)
        .append_pair("client_secret", &p.client_secret)
        .append_pair("code_verifier", verifier)
        .finish();
    let res = http()
        .post(&d.token_endpoint)
        .header("accept", "application/json")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| Error::Internal(format!("token request: {e}")))?;
    let status = res.status();
    let bytes = res
        .bytes()
        .await
        .map_err(|e| Error::Internal(format!("token response: {e}")))?;
    if !status.is_success() {
        tracing::warn!(provider = %p.id, %status, "SSO code exchange refused");
        return Err(Error::Invalid(
            "the sign-in provider refused the request; try again".into(),
        ));
    }
    let tokens: TokenResponse = serde_json::from_slice(&bytes)
        .map_err(|e| Error::Internal(format!("token response: {e}")))?;
    tokens
        .id_token
        .ok_or_else(|| Error::Internal("no id_token in the token response".into()))
}

const ALLOWED_ALGS: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
];

fn bad_token(why: &str) -> Error {
    tracing::warn!(reason = why, "SSO ID token rejected");
    Error::Invalid("the sign-in provider's response could not be verified".into())
}

/// Validate an ID token (see the module docs) and return its claims.
pub async fn validate_id_token(
    p: &ProviderConfig,
    d: &Discovery,
    id_token: &str,
    nonce: &str,
) -> Result<IdentityClaims> {
    let header = jsonwebtoken::decode_header(id_token).map_err(|_| bad_token("header"))?;
    if !ALLOWED_ALGS.contains(&header.alg) {
        return Err(bad_token("algorithm"));
    }
    let kid = header.kid.clone();
    let find = |set: &JwkSet| -> Option<jsonwebtoken::jwk::Jwk> {
        match &kid {
            Some(k) => set.find(k).cloned(),
            None if set.keys.len() == 1 => set.keys.first().cloned(),
            None => None,
        }
    };
    let mut set = jwks(p, d, false).await?;
    let jwk = match find(&set) {
        Some(j) => j,
        None => {
            set = jwks(p, d, true).await?;
            find(&set).ok_or_else(|| bad_token("unknown key"))?
        }
    };
    let key = DecodingKey::from_jwk(&jwk).map_err(|_| bad_token("key"))?;
    let mut v = Validation::new(header.alg);
    v.set_audience(&[&p.client_id]);
    v.set_required_spec_claims(&["exp", "iat", "iss", "aud", "sub"]);
    v.leeway = 60;
    let data = jsonwebtoken::decode::<Value>(id_token, &key, &v).map_err(|e| {
        tracing::warn!(error = %e, "ID token");
        bad_token("signature or claims")
    })?;
    let c = data.claims;
    let s = |k: &str| c.get(k).and_then(Value::as_str);
    // Issuer, with Microsoft's `{tenantid}` template.
    let expected = if d.issuer.contains("{tenantid}") {
        d.issuer.replace("{tenantid}", s("tid").unwrap_or("-"))
    } else {
        d.issuer.clone()
    };
    if s("iss") != Some(expected.as_str()) {
        return Err(bad_token("issuer"));
    }
    // Several audiences: the authorized party must be us.
    if c.get("aud")
        .and_then(Value::as_array)
        .is_some_and(|a| a.len() > 1)
        && s("azp") != Some(p.client_id.as_str())
    {
        return Err(bad_token("azp"));
    }
    match s("nonce") {
        Some(n) if crypto::constant_time_eq(n.as_bytes(), nonce.as_bytes()) => {}
        _ => return Err(bad_token("nonce")),
    }
    if c.get("iat")
        .and_then(Value::as_i64)
        .is_some_and(|iat| iat > Utc::now().timestamp() + 300)
    {
        return Err(bad_token("iat in the future"));
    }
    let truthy = |k: &str| match c.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(v)) => v == "true",
        _ => false,
    };
    let email_verified = if p.id == "microsoft" {
        truthy("xms_edov")
    } else {
        truthy("email_verified")
    };
    Ok(IdentityClaims {
        subject: s("sub").ok_or_else(|| bad_token("sub"))?.to_owned(),
        email: s("email").map(|e| e.trim().to_lowercase()),
        email_verified,
        name: s("name").map(str::to_owned),
    })
}

/// What a completed sign-in did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SsoOutcome {
    pub teammate_id: String,
    /// A new account was created (onboarding ran).
    pub created: bool,
    /// The identity was linked to an account in this sign-in.
    pub linked: bool,
    /// Linked from Settings by a signed-in teammate (no new session needed).
    pub link_only: bool,
    pub email: Option<String>,
    pub next: Option<String>,
}

/// Finish a sign-in: consume the state, exchange the code, validate the ID
/// token and resolve the account.
pub async fn callback(
    db: &Db,
    p: &ProviderConfig,
    redirect_uri: &str,
    state: &str,
    code: &str,
) -> Result<SsoOutcome> {
    let pending = take_state(db, &p.id, state).await?;
    let d = discovery(p).await?;
    let id_token = exchange_code(p, &d, redirect_uri, code, &pending.verifier).await?;
    let claims = validate_id_token(p, &d, &id_token, &pending.nonce).await?;
    let mut out = resolve_account(db, &p.id, &claims, pending.link_teammate_id.as_deref()).await?;
    out.next = pending.next;
    Ok(out)
}

async fn link(db: &Db, teammate_id: &str, provider: &str, c: &IdentityClaims) -> Result<()> {
    sqlx::query(
        r#"INSERT INTO sso_identities (id, teammate_id, provider, subject, email, last_login_at)
           VALUES ($1, $2, $3, $4, $5, now())"#,
    )
    .bind(new_id(prefix::SSO_IDENTITY))
    .bind(teammate_id)
    .bind(provider)
    .bind(&c.subject)
    .bind(c.email.clone().unwrap_or_default())
    .execute(db)
    .await?;
    Ok(())
}

/// The account linking rules (module docs).
pub async fn resolve_account(
    db: &Db,
    provider: &str,
    c: &IdentityClaims,
    link_teammate: Option<&str>,
) -> Result<SsoOutcome> {
    let existing: Option<String> = sqlx::query_scalar(
        "UPDATE sso_identities SET last_login_at = now(), email = coalesce($3, email) WHERE provider = $1 AND subject = $2 RETURNING teammate_id",
    )
    .bind(provider)
    .bind(&c.subject)
    .bind(&c.email)
    .fetch_optional(db)
    .await?;
    let outcome = |teammate_id: String, created, linked, link_only| SsoOutcome {
        teammate_id,
        created,
        linked,
        link_only,
        email: c.email.clone(),
        next: None,
    };
    if let Some(t) = existing {
        if let Some(l) = link_teammate
            && l != t
        {
            return Err(Error::Conflict(
                "this account is already linked to another Planio account".into(),
            ));
        }
        return Ok(outcome(t, false, false, link_teammate.is_some()));
    }
    if let Some(t) = link_teammate {
        let already: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM sso_identities WHERE teammate_id = $1 AND provider = $2)",
        )
        .bind(t)
        .bind(provider)
        .fetch_one(db)
        .await?;
        if already {
            return Err(Error::Conflict(
                "another account of this provider is already linked; unlink it first".into(),
            ));
        }
        link(db, t, provider, c).await?;
        return Ok(outcome(t.to_owned(), false, true, true));
    }
    let Some(email) = c.email.clone().filter(|_| c.email_verified) else {
        return Err(Error::Invalid(
            "your sign-in provider didn't confirm your email address, so it can't be used to sign in"
                .into(),
        ));
    };
    let email = crate::auth::normalize_email(&email)?;
    let found: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT id, password_hash FROM teammates WHERE lower(email) = $1")
            .bind(&email)
            .fetch_optional(db)
            .await?;
    match found {
        Some((_, Some(_))) => Err(Error::Invalid(
            "an account with this email already exists: log in with your password, then link this provider in Settings → Account & security"
                .into(),
        )),
        Some((id, None)) => {
            link(db, &id, provider, c).await?;
            Ok(outcome(id, false, true, false))
        }
        None => {
            let name = c
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| email.split('@').next().unwrap_or("New teammate").to_owned());
            let name: String = name.trim().chars().take(255).collect();
            let id = models::Teammate::new_id();
            sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, $2, $3, '')")
                .bind(&id)
                .bind(&name)
                .bind(&email)
                .execute(db)
                .await?;
            onboarding::provision_teammate(db, &id, &name).await?;
            link(db, &id, provider, c).await?;
            Ok(outcome(id, true, true, false))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub id: String,
    pub provider: String,
    pub email: String,
    pub created_at: chrono::DateTime<Utc>,
    pub last_login_at: Option<chrono::DateTime<Utc>>,
}

pub async fn identities(db: &Db, teammate_id: &str) -> Result<Vec<Identity>> {
    Ok(sqlx::query_as(
        "SELECT id, provider, email, created_at, last_login_at FROM sso_identities WHERE teammate_id = $1 ORDER BY created_at",
    )
    .bind(teammate_id)
    .fetch_all(db)
    .await?)
}

/// Unlink an identity; refused when it is the only way to sign in.
pub async fn unlink(db: &Db, teammate_id: &str, identity_id: &str) -> Result<Identity> {
    let all = identities(db, teammate_id).await?;
    let Some(identity) = all.iter().find(|i| i.id == identity_id).cloned() else {
        return Err(Error::NotFound(format!("identity {identity_id}")));
    };
    if all.len() == 1 && !super::has_password(db, teammate_id).await? {
        return Err(Error::Invalid(
            "set a password before unlinking your only sign-in method".into(),
        ));
    }
    sqlx::query("DELETE FROM sso_identities WHERE id = $1 AND teammate_id = $2")
        .bind(identity_id)
        .bind(teammate_id)
        .execute(db)
        .await?;
    Ok(identity)
}
