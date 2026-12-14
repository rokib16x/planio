//! The signed-in teammate.

use crate::{Error, Result, auth::normalize_email, db::Db, models::Teammate};

pub struct UpdateMe {
    pub id: String,
    pub name: Option<String>,
    pub image: Option<String>,
    pub email: Option<String>,
}

/// The viewer's teammate row.
pub async fn get(db: &Db, viewer: &str) -> Result<Teammate> {
    crate::repo::util::find::<Teammate>(db, viewer).await
}

/// Update the viewer's own profile. Only the viewer may update themselves; a
/// new email is normalized and must not belong to another teammate.
pub async fn update(db: &Db, viewer: &str, input: UpdateMe) -> Result<Teammate> {
    if input.id != viewer {
        return Err(Error::Forbidden);
    }
    let name = match input.name.as_deref().map(str::trim) {
        Some("") => return Err(Error::Invalid("name must not be empty".into())),
        Some(n) if n.chars().count() > 255 => {
            return Err(Error::Invalid("name is too long".into()));
        }
        n => n.map(str::to_owned),
    };
    let email = input.email.as_deref().map(normalize_email).transpose()?;
    if let Some(img) = &input.image
        && !img.is_empty()
    {
        crate::repo::social::task_files::validate_src(img).map_err(|_| {
            Error::Invalid("image must be an absolute path or an http(s) URL".into())
        })?;
    }

    let mut tx = db.begin().await?;
    if let Some(email) = &email {
        // The sign-in email changes only through `changeMyEmail` (password
        // and 2FA confirmed, audited); resending the current one is fine.
        let current: Option<String> =
            sqlx::query_scalar("SELECT lower(email) FROM teammates WHERE id = $1")
                .bind(viewer)
                .fetch_optional(&mut *tx)
                .await?;
        if current.as_deref() != Some(email.as_str()) {
            return Err(Error::Invalid(
                "change your sign-in email in Settings → Account & security".into(),
            ));
        }
        let taken: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM teammates WHERE lower(email) = $1 AND id <> $2)",
        )
        .bind(email)
        .bind(viewer)
        .fetch_one(&mut *tx)
        .await?;
        if taken {
            return Err(Error::Conflict("that email is already in use".into()));
        }
    }
    let row: Option<Teammate> = sqlx::query_as(
        r#"UPDATE teammates SET
             name = COALESCE($2, name),
             image = COALESCE($3, image),
             email = COALESCE($4, email),
             updated_at = now()
           WHERE id = $1
           RETURNING id, name, image, email, created_at, updated_at"#,
    )
    .bind(viewer)
    .bind(name.as_deref())
    .bind(input.image.as_deref())
    .bind(email.as_deref())
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| match Error::from(e) {
        Error::Conflict(_) => Error::Conflict("that email is already in use".into()),
        other => other,
    })?;
    let row = row.ok_or_else(|| Error::NotFound(format!("teammates {viewer}")))?;
    tx.commit().await?;
    Ok(row)
}
