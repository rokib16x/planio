//! The three demo teammates.
//!
//! Neutral demo identities with local placeholder avatars (`public/seed/avatars/*.svg`).
//! Every demo teammate can log in with `SEED_DEMO_PASSWORD`.

use sqlx::PgConnection;

use super::util::{Ids, insert};
use crate::{Result, auth, models::Teammate};

/// Natural keys used in [`Ids`].
pub const DEMO: &str = "demo";
pub const ALEX: &str = "alex";
pub const SAM: &str = "sam";

/// The demo user's email (the main demo account).
pub const DEMO_EMAIL: &str = "demo@planio.dev";

/// `(key, name, image, email)` in insertion order.
pub const TEAMMATES: &[(&str, &str, &str, &str)] = &[
    (DEMO, "Demo User", "/seed/avatars/demo-user.svg", DEMO_EMAIL),
    (
        ALEX,
        "Alex Rivera",
        "/seed/avatars/alex-rivera.svg",
        "alex.rivera@planio.dev",
    ),
    (
        SAM,
        "Sam Taylor",
        "/seed/avatars/sam-taylor.svg",
        "sam.taylor@planio.dev",
    ),
];

/// Insert the demo teammates.
pub(crate) async fn seed(conn: &mut PgConnection, ids: &mut Ids, password: &str) -> Result<()> {
    for (key, name, image, email) in TEAMMATES {
        let hash = auth::hash_password(password)?;
        let id = insert::<Teammate>(
            conn,
            vec![
                ("name", (*name).into()),
                ("image", (*image).into()),
                ("email", (*email).into()),
                ("password_hash", hash.into()),
            ],
        )
        .await?;
        ids.set("teammate", *key, id);
    }
    Ok(())
}
