//! Database tests for media: upload authorization, download authorization,
//! workspace icons / project covers and link attachments. They need Postgres
//! (`PLANIO_TEST_DATABASE_URL`, e.g. `postgres://planio:planio@localhost:5433/`)
//! and create/drop their own `planio_media_*` database; skipped without it.

use std::{net::SocketAddr, sync::Arc};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::{
    Media, access, branding,
    images::tests::{jpeg_with_exif, png_bytes},
    links::{self, CreateTaskLink, Provider},
    objects::Purpose,
    ssrf::Policy,
};
use crate::{Error, db::Db, id::Prefixed, models, repo::social::files};

struct TempDb {
    admin: String,
    name: String,
    db: Db,
}

impl TempDb {
    async fn new() -> Option<Self> {
        let admin = std::env::var("PLANIO_TEST_DATABASE_URL").ok()?;
        let name = format!(
            "planio_media_{}",
            ulid::Ulid::new().to_string().to_lowercase()
        );
        let pool = sqlx::PgPool::connect(&admin).await.expect("connect admin");
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"CREATE DATABASE "{name}""#)))
            .execute(&pool)
            .await
            .expect("create database");
        pool.close().await;
        // `postgres://…:5433/` or `postgres://…:5433/postgres`.
        let base = if admin.ends_with('/') {
            admin.trim_end_matches('/')
        } else {
            admin.rsplit_once('/').map_or(admin.as_str(), |(b, _)| b)
        };
        let db = crate::db::connect(&format!("{base}/{name}"))
            .await
            .expect("connect");
        Some(Self { admin, name, db })
    }

    async fn drop(self) {
        self.db.close().await;
        let pool = sqlx::PgPool::connect(&self.admin)
            .await
            .expect("connect admin");
        let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
            r#"DROP DATABASE IF EXISTS "{}" WITH (FORCE)"#,
            self.name
        )))
        .execute(&pool)
        .await;
    }
}

async fn teammate(db: &Db, email: &str) -> (String, String) {
    let id = models::Teammate::new_id();
    sqlx::query("INSERT INTO teammates (id, name, email, image) VALUES ($1, 'Test', $2, '')")
        .bind(&id)
        .bind(email)
        .execute(db)
        .await
        .unwrap();
    let ws = crate::onboarding::provision_teammate(db, &id, "Test")
        .await
        .unwrap();
    (id, ws)
}

/// A project of `ws`.
async fn project(db: &Db, teammate_id: &str, ws: &str) -> String {
    let id = models::Project::new_id();
    sqlx::query(
        r#"INSERT INTO projects (id, name, description, description_title, project_base_color_id,
             project_icon_id, project_light_color_id, created_by, workspace_id)
           VALUES ($1, 'P', '{}'::jsonb, '',
             (SELECT id FROM project_base_colors LIMIT 1), (SELECT id FROM project_icons LIMIT 1),
             (SELECT id FROM project_light_colors LIMIT 1), $2, $3)"#,
    )
    .bind(&id)
    .bind(teammate_id)
    .bind(ws)
    .execute(db)
    .await
    .unwrap();
    id
}

/// A task in the teammate's My Tasks of `ws`.
async fn task(db: &Db, teammate_id: &str, ws: &str) -> String {
    let id = models::Task::new_id();
    sqlx::query(
        "INSERT INTO tasks (id, created_by, name, description) VALUES ($1, $2, 'T', '{}'::jsonb)",
    )
    .bind(&id)
    .bind(teammate_id)
    .execute(db)
    .await
    .unwrap();
    let section: String = sqlx::query_scalar(
        "SELECT id FROM teammate_task_sections WHERE teammate_id = $1 AND workspace_id = $2 LIMIT 1",
    )
    .bind(teammate_id)
    .bind(ws)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO teammate_tasks (id, task_id, teammate_id, teammate_task_section_id, workspace_id) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(models::TeammateTask::new_id())
    .bind(&id)
    .bind(teammate_id)
    .bind(section)
    .bind(ws)
    .execute(db)
    .await
    .unwrap();
    id
}

async fn feed(db: &Db, teammate_id: &str, task_id: &str) -> String {
    let id = models::TaskFeed::new_id();
    sqlx::query(
        "INSERT INTO task_feeds (id, task_id, teammate_id, description) VALUES ($1, $2, $3, '{}'::jsonb)",
    )
    .bind(&id)
    .bind(task_id)
    .bind(teammate_id)
    .execute(db)
    .await
    .unwrap();
    id
}

fn temp_media() -> (Media, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("planio_media_db_{}", ulid::Ulid::new()));
    (Media::local(&dir).unwrap(), dir)
}

fn files_in(dir: &std::path::Path) -> usize {
    walk(dir)
}

fn walk(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| {
                    let p = e.path();
                    if p.is_dir() { walk(&p) } else { 1 }
                })
                .sum()
        })
        .unwrap_or(0)
}

#[tokio::test]
async fn uploads_and_download_authorization() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db = &t.db;
    let (media, dir) = temp_media();
    let (me, ws) = teammate(db, "me@media.test").await;
    let (outsider, _) = teammate(db, "out@media.test").await;
    let task_id = task(db, &me, &ws).await;
    let feed_id = feed(db, &me, &task_id).await;
    let project_id = project(db, &me, &ws).await;

    // A photo with GPS EXIF: stored stripped, thumbnails recorded.
    let photo = jpeg_with_exif(1600, 400);
    let (row, row_ws) = files::upload_task_file(
        db,
        &media,
        &me,
        files::UploadTaskFile {
            task_id: task_id.clone(),
            project_id: project_id.clone(),
            task_feed_id: feed_id.clone(),
            original_name: "holiday.jpeg",
            bytes: &photo,
        },
    )
    .await
    .unwrap();
    assert_eq!(row_ws, ws);
    let key = media.key_from_src(&row.src).unwrap();
    let stored = std::fs::read(files::resolve(&media, &row.src).unwrap()).unwrap();
    assert!(!stored.windows(4).any(|w| w == b"Exif"));
    let obj = super::objects::find(db, &key).await.unwrap().unwrap();
    assert_eq!(obj.workspace_id.as_deref(), Some(ws.as_str()));
    assert_eq!(
        (obj.width, obj.height),
        (Some(400), Some(1600)),
        "auto-oriented"
    );
    assert_eq!(obj.thumbnails.0.len(), 3);
    assert_eq!(obj.variant_for(200).unwrap().size, 256);
    assert!(obj.variant_for(2000).is_none());

    // A task only in My Tasks (no project) can have attachments too.
    let (no_project, _) = files::upload_task_file(
        db,
        &media,
        &me,
        files::UploadTaskFile {
            task_id: task_id.clone(),
            project_id: String::new(),
            task_feed_id: feed_id.clone(),
            original_name: "notes.md",
            bytes: b"# notes",
        },
    )
    .await
    .unwrap();
    assert_eq!(no_project.project_id, "");

    // The image can be the task's board cover (members only).
    let covered = branding::set_task_cover(db, &media, &me, &task_id, Some(&row.src))
        .await
        .unwrap();
    assert_eq!(covered.task_covers.len(), 1);
    assert_eq!(covered.task_covers[0].src, row.src);
    assert!(matches!(
        branding::set_task_cover(db, &media, &outsider, &task_id, Some(&row.src)).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        branding::set_task_cover(db, &media, &me, &task_id, Some("/uploads/nothere.png")).await,
        Err(Error::Invalid(_))
    ));
    let cleared = branding::set_task_cover(db, &media, &me, &task_id, None)
        .await
        .unwrap();
    assert!(cleared.task_covers.is_empty());

    // Downloads: members only.
    assert!(access::authorize(db, &media, Some(&me), &key).await.is_ok());
    assert!(matches!(
        access::authorize(db, &media, Some(&outsider), &key).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        access::authorize(db, &media, None, &key).await,
        Err(Error::Unauthorized)
    ));
    assert!(matches!(
        access::authorize(db, &media, Some(&me), "nothere.png").await,
        Err(Error::NotFound(_))
    ));

    // Outsiders can't attach; nothing is left behind.
    let before = files_in(&dir);
    assert!(matches!(
        files::upload_task_file(
            db,
            &media,
            &outsider,
            files::UploadTaskFile {
                task_id: task_id.clone(),
                project_id: project_id.clone(),
                task_feed_id: feed_id.clone(),
                original_name: "a.png",
                bytes: &png_bytes(10, 10),
            },
        )
        .await,
        Err(Error::Forbidden)
    ));
    assert_eq!(files_in(&dir), before);

    // Files from before `media_objects`: authorized through `task_files`.
    sqlx::query("DELETE FROM media_objects WHERE key = $1")
        .bind(&key)
        .execute(db)
        .await
        .unwrap();
    assert!(access::authorize(db, &media, Some(&me), &key).await.is_ok());
    assert!(matches!(
        access::authorize(db, &media, Some(&outsider), &key).await,
        Err(Error::Forbidden)
    ));

    // Avatars: any signed-in teammate.
    let avatar = branding::upload_image(
        db,
        &media,
        &me,
        branding::UploadImage {
            purpose: Purpose::Avatar,
            workspace_id: None,
            project_id: None,
            original_name: "me.png",
            bytes: &png_bytes(900, 600),
            crop: None,
        },
    )
    .await
    .unwrap();
    assert_eq!((avatar.width, avatar.height), (512, 512));
    let akey = media.key_from_src(&avatar.src).unwrap();
    assert!(
        access::authorize(db, &media, Some(&outsider), &akey)
            .await
            .is_ok()
    );
    assert!(access::authorize(db, &media, None, &akey).await.is_err());
    // Images only.
    assert!(
        branding::upload_image(
            db,
            &media,
            &me,
            branding::UploadImage {
                purpose: Purpose::Avatar,
                workspace_id: None,
                project_id: None,
                original_name: "a.pdf",
                bytes: b"%PDF-1.7",
                crop: None,
            },
        )
        .await
        .is_err()
    );

    // Workspace icons: members upload and set; others can't.
    let icon = |who: String| {
        let (media, ws) = (media.clone(), ws.clone());
        async move {
            branding::upload_image(
                db,
                &media,
                &who,
                branding::UploadImage {
                    purpose: Purpose::WorkspaceIcon,
                    workspace_id: Some(&ws),
                    project_id: None,
                    original_name: "icon.png",
                    bytes: &png_bytes(300, 300),
                    crop: None,
                },
            )
            .await
        }
    };
    assert!(matches!(
        icon(outsider.clone()).await,
        Err(Error::Forbidden)
    ));
    let first = icon(me.clone()).await.unwrap();
    let ikey = media.key_from_src(&first.src).unwrap();
    assert!(matches!(
        access::authorize(db, &media, Some(&outsider), &ikey).await,
        Err(Error::Forbidden)
    ));
    let set = branding::set_workspace_icon(db, &media, &me, &ws, Some(&first.src))
        .await
        .unwrap();
    assert_eq!(set.icon_src.as_deref(), Some(first.src.as_str()));
    assert!(matches!(
        branding::set_workspace_icon(db, &media, &outsider, &ws, Some(&first.src)).await,
        Err(Error::Forbidden)
    ));
    // Only an icon uploaded for this workspace.
    assert!(matches!(
        branding::set_workspace_icon(db, &media, &me, &ws, Some(&avatar.src)).await,
        Err(Error::Invalid(_))
    ));
    // Replacing removes the old bytes.
    let second = icon(me.clone()).await.unwrap();
    branding::set_workspace_icon(db, &media, &me, &ws, Some(&second.src))
        .await
        .unwrap();
    assert!(!media.storage.exists(&ikey).await.unwrap());
    let cleared = branding::set_workspace_icon(db, &media, &me, &ws, None)
        .await
        .unwrap();
    assert!(cleared.icon_src.is_none());

    t.drop().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// A tiny HTTP server: `/` is a page with OpenGraph tags, `/og.png` an image,
/// `/favicon.ico` a PNG, everything else redirects to the metadata service.
async fn site() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let png = Arc::new(png_bytes(1200, 630));
    let icon = Arc::new(png_bytes(32, 32));
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let (png, icon) = (png.clone(), icon.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let (head, body): (String, Vec<u8>) = match path.as_str() {
                    "/" => {
                        let html = format!(
                            r#"<html><head><title>Fallback</title>
                               <meta property="og:title" content="Launch plan">
                               <meta property="og:description" content="Everything about the launch">
                               <meta property="og:site_name" content="Example Docs">
                               <meta property="og:image" content="http://{addr}/og.png">
                               <link rel="icon" href="/favicon.ico"></head><body></body></html>"#
                        );
                        ("content-type: text/html".into(), html.into_bytes())
                    }
                    "/og.png" => ("content-type: image/png".into(), (*png).clone()),
                    "/favicon.ico" => ("content-type: image/png".into(), (*icon).clone()),
                    _ => (
                        "location: http://169.254.169.254/latest/meta-data/".into(),
                        Vec::new(),
                    ),
                };
                let status = if head.starts_with("location") {
                    "302 Found"
                } else {
                    "200 OK"
                };
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 {status}\r\n{head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                let _ = s.write_all(&body).await;
                let _ = s.shutdown().await;
            });
        }
    });
    addr
}

#[tokio::test]
async fn link_attachments() {
    let Some(t) = TempDb::new().await else {
        eprintln!("PLANIO_TEST_DATABASE_URL not set; skipped");
        return;
    };
    let db = &t.db;
    let (media, dir) = temp_media();
    let (me, ws) = teammate(db, "me@links.test").await;
    let (mate, _) = teammate(db, "mate@links.test").await;
    let (outsider, _) = teammate(db, "out@links.test").await;
    crate::onboarding::join_workspace(db, &mate, &ws)
        .await
        .unwrap();
    let task_id = task(db, &me, &ws).await;
    let addr = site().await;
    let policy = Policy {
        allow: Some(Arc::new(move |ip| ip == addr.ip())),
    };
    let input = |url: String, who_ws: Option<String>| CreateTaskLink {
        task_id: task_id.clone(),
        workspace_id: who_ws,
        url,
        title: None,
        provider: Provider::Link,
        thumbnail_url: None,
    };

    let link = links::create(
        db,
        &media,
        &mate,
        input(format!("http://{addr}/"), Some(ws.clone())),
        &policy,
    )
    .await
    .unwrap();
    assert_eq!(link.title, "Launch plan");
    assert_eq!(link.description, "Everything about the launch");
    assert_eq!(link.site_name, "Example Docs");
    let image = link.image_key.clone().expect("og image stored");
    let favicon = link.favicon_key.clone().expect("favicon stored");
    // Preview images are workspace media.
    assert!(
        access::authorize(db, &media, Some(&me), &image)
            .await
            .is_ok()
    );
    assert!(
        access::authorize(db, &media, Some(&outsider), &favicon)
            .await
            .is_err()
    );
    let obj = super::objects::find(db, &image).await.unwrap().unwrap();
    assert_eq!(obj.width, Some(1024), "downscaled");

    // Outsiders can't attach or list.
    assert!(matches!(
        links::create(
            db,
            &media,
            &outsider,
            input(format!("http://{addr}/"), None),
            &policy
        )
        .await,
        Err(Error::Forbidden)
    ));
    assert!(links::for_task(db, &outsider, &task_id).await.is_err());
    // Private targets, directly or by redirect, are refused.
    for url in [
        "http://169.254.169.254/latest/".to_owned(),
        format!("http://{addr}/go"),
    ] {
        assert!(
            matches!(
                links::create(db, &media, &me, input(url.clone(), None), &policy).await,
                Err(Error::Invalid(_))
            ),
            "{url}"
        );
    }
    assert_eq!(links::for_task(db, &me, &task_id).await.unwrap().len(), 1);

    // Picker links: given name, provider label, no page fetch.
    let picked = links::create(
        db,
        &media,
        &me,
        CreateTaskLink {
            title: Some("Budget.xlsx".into()),
            provider: Provider::Dropbox,
            thumbnail_url: Some(format!("http://{addr}/og.png")),
            ..input(
                "https://www.dropbox.com/s/abc/Budget.xlsx?dl=0".into(),
                None,
            )
        },
        &policy,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            picked.title.as_str(),
            picked.site_name.as_str(),
            picked.provider.as_str()
        ),
        ("Budget.xlsx", "Dropbox", "dropbox")
    );
    assert!(picked.image_key.is_some());

    assert_eq!(links::for_task(db, &me, &task_id).await.unwrap().len(), 2);
    assert_eq!(
        links::for_workspace(db, &me, &ws, None, Some(&me))
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        links::for_workspace(db, &outsider, &ws, None, None)
            .await
            .is_err()
    );

    // Delete: the creator, the task's creator or assignee; Undo restores.
    let other_ws = crate::onboarding::provision_teammate(db, &me, "Other")
        .await
        .unwrap();
    assert!(matches!(
        links::delete(db, &me, &link.id, &other_ws).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        links::delete(db, &outsider, &link.id, &ws).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        links::delete(db, &mate, &picked.id, &ws).await,
        Err(Error::Forbidden)
    ));
    let gone = links::delete(db, &me, &link.id, &ws).await.unwrap();
    assert!(gone.deleted_at.is_some());
    assert_eq!(links::for_task(db, &me, &task_id).await.unwrap().len(), 1);
    let back = links::undelete(db, &mate, &link.id, &ws).await.unwrap();
    assert!(back.deleted_at.is_none());
    // Swept a day later with its preview images.
    links::delete(db, &mate, &link.id, &ws).await.unwrap();
    sqlx::query("UPDATE task_links SET deleted_at = now() - interval '2 days' WHERE id = $1")
        .bind(&link.id)
        .execute(db)
        .await
        .unwrap();
    assert_eq!(
        links::sweep_deleted(db, &media, files::DELETED_RETENTION)
            .await
            .unwrap(),
        1
    );
    assert!(!media.storage.exists(&image).await.unwrap());
    assert!(super::objects::find(db, &favicon).await.unwrap().is_none());

    // Roles: guests are read-mostly (no links, files or covers); the workspace
    // icon needs an admin.
    sqlx::query("UPDATE workspace_teammates SET role = 'Guest' WHERE teammate_id = $1 AND workspace_id = $2")
        .bind(&mate)
        .bind(&ws)
        .execute(db)
        .await
        .unwrap();
    assert!(matches!(
        links::create(
            db,
            &media,
            &mate,
            input(format!("http://{addr}/"), None),
            &policy
        )
        .await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        branding::set_task_cover(db, &media, &mate, &task_id, None).await,
        Err(Error::Forbidden)
    ));
    sqlx::query("UPDATE workspace_teammates SET role = 'Member' WHERE teammate_id = $1 AND workspace_id = $2")
        .bind(&mate)
        .bind(&ws)
        .execute(db)
        .await
        .unwrap();
    assert!(matches!(
        branding::set_workspace_icon(db, &media, &mate, &ws, None).await,
        Err(Error::Forbidden)
    ));

    t.drop().await;
    let _ = std::fs::remove_dir_all(dir);
}
