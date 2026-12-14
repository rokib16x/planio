//! Two-factor authentication settings: status, enrollment (QR code +
//! manual secret, confirmed with a first code), recovery codes, disabling
//! (password + code) and forgetting remembered devices.

use async_graphql::{Context, InputObject, Object, SimpleObject};
use planio_core::repo::security::{
    audit::{self, NewEvent, action},
    policy, two_factor as repo,
};
use serde_json::json;

use super::{audit_ctx, session_viewer};
use crate::{context::CtxExt, context::GqlResult, scalars::Time};

#[derive(SimpleObject)]
pub struct TwoFactorStatus {
    pub enabled: bool,
    pub enabled_at: Option<Time>,
    /// An enrollment was started and waits for its first code.
    pub pending: bool,
    pub recovery_codes_remaining: i32,
    pub trusted_devices: i32,
    /// Names of the viewer's workspaces that require 2FA.
    pub required_by: Vec<String>,
    /// Until when the viewer may still skip setting it up (when required).
    pub required_grace_until: Option<Time>,
}

#[derive(SimpleObject)]
pub struct TwoFactorEnrollment {
    /// Base32 secret for manual entry.
    pub secret: String,
    pub otpauth_url: String,
    /// The `otpauth://` URL as a QR code (SVG document).
    pub qr_svg: String,
}

#[derive(SimpleObject)]
pub struct RecoveryCodes {
    /// Shown once; each works one time.
    pub codes: Vec<String>,
}

#[derive(InputObject)]
pub struct DisableTwoFactorInput {
    /// The account password (ignored for SSO-only accounts).
    pub password: String,
    /// A current code from the app, or a recovery code.
    pub code: String,
}

#[derive(Default)]
pub struct TwoFactorQuery;

#[Object]
impl TwoFactorQuery {
    async fn my_two_factor(&self, ctx: &Context<'_>) -> async_graphql::Result<TwoFactorStatus> {
        let viewer = ctx.viewer_id()?;
        let s = repo::status(ctx.db(), &viewer).await.gql()?;
        let req = policy::two_factor_requirement(ctx.db(), &viewer)
            .await
            .gql()?;
        Ok(TwoFactorStatus {
            enabled: s.enabled,
            enabled_at: s.enabled_at.map(Time),
            pending: s.pending,
            recovery_codes_remaining: s.recovery_codes_remaining as i32,
            trusted_devices: s.trusted_devices as i32,
            required_by: req
                .as_ref()
                .map(|r| r.workspaces.clone())
                .unwrap_or_default(),
            required_grace_until: req.map(|r| Time(r.grace_until)),
        })
    }
}

#[derive(Default)]
pub struct TwoFactorMutation;

#[Object]
impl TwoFactorMutation {
    /// Start (or restart) setting up an authenticator app.
    async fn begin_two_factor_enrollment(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<TwoFactorEnrollment> {
        let viewer = session_viewer(ctx)?;
        let e = repo::begin_enrollment(ctx.db(), &viewer).await.gql()?;
        Ok(TwoFactorEnrollment {
            secret: e.secret,
            otpauth_url: e.otpauth_url,
            qr_svg: e.qr_svg,
        })
    }

    /// Finish setup with a code from the app; returns the recovery codes.
    async fn confirm_two_factor_enrollment(
        &self,
        ctx: &Context<'_>,
        code: String,
    ) -> async_graphql::Result<RecoveryCodes> {
        let viewer = session_viewer(ctx)?;
        let codes = repo::confirm_enrollment(ctx.db(), &viewer, &code)
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::TWO_FACTOR_ENABLED).target("teammate", &viewer),
        )
        .await;
        super::mail::send(
            ctx.db(),
            &viewer,
            None,
            "two-factor authentication turned on",
            "Two-factor authentication was turned on for your account.".into(),
        );
        Ok(RecoveryCodes { codes })
    }

    /// Turn 2FA off (password + a current or recovery code).
    async fn disable_two_factor(
        &self,
        ctx: &Context<'_>,
        input: DisableTwoFactorInput,
    ) -> async_graphql::Result<bool> {
        let viewer = session_viewer(ctx)?;
        repo::disable(ctx.db(), &viewer, &input.password, &input.code)
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::TWO_FACTOR_DISABLED).target("teammate", &viewer),
        )
        .await;
        super::mail::send(
            ctx.db(),
            &viewer,
            None,
            "two-factor authentication turned off",
            "Two-factor authentication was turned off for your account.".into(),
        );
        Ok(true)
    }

    /// Replace the recovery codes (needs a current code).
    async fn regenerate_recovery_codes(
        &self,
        ctx: &Context<'_>,
        code: String,
    ) -> async_graphql::Result<RecoveryCodes> {
        let viewer = session_viewer(ctx)?;
        let codes = repo::regenerate_recovery_codes(ctx.db(), &viewer, &code)
            .await
            .gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::RECOVERY_CODES_REGENERATED).target("teammate", &viewer),
        )
        .await;
        super::mail::send(
            ctx.db(),
            &viewer,
            None,
            "new recovery codes",
            "New two-factor recovery codes were generated; the old ones no longer work.".into(),
        );
        Ok(RecoveryCodes { codes })
    }

    /// Forget every browser remembered for 30 days; returns how many.
    async fn forget_trusted_devices(&self, ctx: &Context<'_>) -> async_graphql::Result<i32> {
        let viewer = session_viewer(ctx)?;
        let n = repo::forget_devices(ctx.db(), &viewer).await.gql()?;
        audit::record_quietly(
            ctx.db(),
            &audit_ctx(ctx),
            NewEvent::new(action::TRUSTED_DEVICES_FORGOTTEN)
                .target("teammate", &viewer)
                .meta(json!({ "count": n })),
        )
        .await;
        Ok(n as i32)
    }
}
