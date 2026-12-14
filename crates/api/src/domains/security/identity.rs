//! Sign-in identities: the configured SSO providers (public, for the login
//! page), the viewer's linked identities, unlinking, and changing the
//! sign-in email (password and, with 2FA on, a code).

use async_graphql::{Context, ID, InputObject, Object, SimpleObject};
use planio_core::{
    Error, auth,
    repo::security::{
        self as sec,
        audit::{self, NewEvent, action},
        sso, two_factor,
    },
};
use serde_json::json;

use super::{audit_ctx, session_viewer};
use crate::{
    context::{CtxExt, GqlResult, gql_error},
    scalars::Time,
};

#[derive(SimpleObject)]
pub struct SsoProvider {
    /// `google`, `microsoft` or `oidc`.
    pub id: String,
    pub display_name: String,
    /// Where the browser starts signing in (`/auth/sso/<id>/start`).
    pub start_path: String,
}

#[derive(SimpleObject)]
pub struct SsoIdentity {
    pub id: ID,
    pub provider: String,
    pub email: String,
    pub created_at: Time,
    pub last_login_at: Option<Time>,
}

#[derive(InputObject)]
pub struct ChangeMyEmailInput {
    pub new_email: String,
    /// The current password.
    pub password: String,
    /// A two-factor code (required when 2FA is on).
    pub code: Option<String>,
}

#[derive(Default)]
pub struct IdentityQuery;

#[Object]
impl IdentityQuery {
    /// Single sign-on providers configured on this server (no sign-in needed).
    async fn sso_providers(&self) -> Vec<SsoProvider> {
        sso::providers(sso::SsoConfig::global())
            .into_iter()
            .map(|p| SsoProvider {
                start_path: format!("/auth/sso/{}/start", p.id),
                id: p.id,
                display_name: p.display_name,
            })
            .collect()
    }

    async fn my_sso_identities(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<SsoIdentity>> {
        let viewer = ctx.viewer_id()?;
        Ok(sso::identities(ctx.db(), &viewer)
            .await
            .gql()?
            .into_iter()
            .map(|i| SsoIdentity {
                id: ID(i.id),
                provider: i.provider,
                email: i.email,
                created_at: Time(i.created_at),
                last_login_at: i.last_login_at.map(Time),
            })
            .collect())
    }

    /// Whether the viewer's account has a password (SSO-only accounts don't).
    async fn my_account_has_password(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let viewer = ctx.viewer_id()?;
        sec::has_password(ctx.db(), &viewer).await.gql()
    }
}

#[derive(Default)]
pub struct IdentityMutation;

#[Object]
impl IdentityMutation {
    async fn unlink_sso_identity(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<ID> {
        let viewer = session_viewer(ctx)?;
        let identity = sso::unlink(ctx.db(), &viewer, &id).await.gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::SSO_UNLINKED)
                .target("teammate", &viewer)
                .meta(json!({ "provider": identity.provider, "email": identity.email })),
        )
        .await;
        Ok(id)
    }

    /// Change the sign-in email (also the address shown to teammates).
    async fn change_my_email(
        &self,
        ctx: &Context<'_>,
        input: ChangeMyEmailInput,
    ) -> async_graphql::Result<String> {
        let viewer = session_viewer(ctx)?;
        let db = ctx.db();
        let email = auth::normalize_email(&input.new_email).gql()?;
        if !sec::has_password(db, &viewer).await.gql()? {
            return Err(gql_error(Error::Invalid(
                "your account signs in with single sign-on; its email comes from your provider"
                    .into(),
            )));
        }
        if !sec::check_password(db, &viewer, &input.password)
            .await
            .gql()?
        {
            return Err(gql_error(Error::Invalid("incorrect password".into())));
        }
        if two_factor::is_enabled(db, &viewer).await.gql()? {
            two_factor::require_code(db, &viewer, input.code.as_deref().unwrap_or(""))
                .await
                .gql()?;
        }
        let old: String = sqlx::query_scalar("SELECT email FROM teammates WHERE id = $1")
            .bind(&viewer)
            .fetch_one(db)
            .await
            .gql()?;
        if old.eq_ignore_ascii_case(&email) {
            return Ok(email);
        }
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM teammates WHERE lower(email) = $1 AND id <> $2)",
        )
        .bind(&email)
        .bind(&viewer)
        .fetch_one(db)
        .await
        .gql()?;
        if taken {
            return Err(gql_error(Error::Conflict(
                "that email is already in use".into(),
            )));
        }
        sqlx::query("UPDATE teammates SET email = $2, updated_at = now() WHERE id = $1")
            .bind(&viewer)
            .bind(&email)
            .execute(db)
            .await
            .gql()?;
        audit::record_quietly(
            db,
            &audit_ctx(ctx),
            NewEvent::new(action::EMAIL_CHANGED)
                .target("teammate", &viewer)
                .meta(json!({ "from": old, "to": email })),
        )
        .await;
        // Tell the old address.
        super::mail::send(
            db,
            &viewer,
            Some(old.clone()),
            "sign-in email changed",
            format!("The sign-in email of your Planio account was changed to {email}."),
        );
        Ok(email)
    }
}
