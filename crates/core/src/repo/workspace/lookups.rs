//! Lookup tables (admin data shared by every workspace). Every write requires
//! [`ensure_lookup_admin`]: the viewer must own at least one workspace.
//!
//! Enum-typed columns (`type_code`, `priority_type`, `type`, `status_code`)
//! take the stored string value (`IMAGE`, `HIGH`…).

use super::{Row, create, ensure_lookup_admin, opt, update};
use crate::{
    Result,
    db::Db,
    models::{
        ActivityType, Color, FileType, Icon, ProjectBaseColor, ProjectIcon, ProjectLightColor,
        TaskColumn, TaskListCompletedStatus, TaskListSortStatus, TaskPriority,
    },
    seed::util::V,
};

async fn insert<T: Row>(db: &Db, viewer: &str, cols: Vec<(&'static str, V)>) -> Result<T> {
    ensure_lookup_admin(db, viewer).await?;
    let mut tx = db.begin().await?;
    let row = create::<T>(&mut tx, cols).await?;
    tx.commit().await?;
    Ok(row)
}

async fn change<T: Row>(
    db: &Db,
    viewer: &str,
    id: &str,
    cols: Vec<(&'static str, Option<V>)>,
) -> Result<T> {
    ensure_lookup_admin(db, viewer).await?;
    let mut tx = db.begin().await?;
    let row = update::<T>(&mut tx, id, cols).await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn create_color(
    db: &Db,
    viewer: &str,
    name: String,
    color: String,
    hex: String,
) -> Result<Color> {
    insert(
        db,
        viewer,
        vec![
            ("name", name.into()),
            ("color", color.into()),
            ("hex", hex.into()),
        ],
    )
    .await
}

pub async fn update_color(
    db: &Db,
    viewer: &str,
    id: &str,
    name: Option<String>,
    color: Option<String>,
    hex: Option<String>,
) -> Result<Color> {
    change(
        db,
        viewer,
        id,
        vec![
            ("name", opt(name)),
            ("color", opt(color)),
            ("hex", opt(hex)),
        ],
    )
    .await
}

pub async fn create_icon(db: &Db, viewer: &str, name: String, icon: String) -> Result<Icon> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("icon", icon.into())],
    )
    .await
}

pub async fn update_icon(
    db: &Db,
    viewer: &str,
    id: &str,
    name: Option<String>,
    icon: Option<String>,
) -> Result<Icon> {
    change(
        db,
        viewer,
        id,
        vec![("name", opt(name)), ("icon", opt(icon))],
    )
    .await
}

pub async fn create_project_base_color(
    db: &Db,
    viewer: &str,
    color_id: String,
) -> Result<ProjectBaseColor> {
    insert(db, viewer, vec![("color_id", color_id.into())]).await
}

pub async fn update_project_base_color(
    db: &Db,
    viewer: &str,
    id: &str,
    color_id: Option<String>,
) -> Result<ProjectBaseColor> {
    change(db, viewer, id, vec![("color_id", opt(color_id))]).await
}

pub async fn create_project_light_color(
    db: &Db,
    viewer: &str,
    color_id: String,
) -> Result<ProjectLightColor> {
    insert(db, viewer, vec![("color_id", color_id.into())]).await
}

pub async fn update_project_light_color(
    db: &Db,
    viewer: &str,
    id: &str,
    color_id: Option<String>,
) -> Result<ProjectLightColor> {
    change(db, viewer, id, vec![("color_id", opt(color_id))]).await
}

pub async fn create_project_icon(db: &Db, viewer: &str, icon_id: String) -> Result<ProjectIcon> {
    insert(db, viewer, vec![("icon_id", icon_id.into())]).await
}

pub async fn update_project_icon(
    db: &Db,
    viewer: &str,
    id: &str,
    icon_id: Option<String>,
) -> Result<ProjectIcon> {
    change(db, viewer, id, vec![("icon_id", opt(icon_id))]).await
}

pub async fn create_file_type(
    db: &Db,
    viewer: &str,
    name: String,
    type_code: &str,
) -> Result<FileType> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("type_code", type_code.into())],
    )
    .await
}

pub async fn update_file_type(
    db: &Db,
    viewer: &str,
    id: &str,
    type_code: Option<&str>,
) -> Result<FileType> {
    change(db, viewer, id, vec![("type_code", opt(type_code))]).await
}

pub async fn create_task_priority(
    db: &Db,
    viewer: &str,
    name: String,
    priority_type: &str,
    color_id: String,
) -> Result<TaskPriority> {
    insert(
        db,
        viewer,
        vec![
            ("name", name.into()),
            ("priority_type", priority_type.into()),
            ("color_id", color_id.into()),
        ],
    )
    .await
}

pub async fn update_task_priority(
    db: &Db,
    viewer: &str,
    id: &str,
    priority_type: Option<&str>,
    color_id: Option<String>,
) -> Result<TaskPriority> {
    change(
        db,
        viewer,
        id,
        vec![
            ("priority_type", opt(priority_type)),
            ("color_id", opt(color_id)),
        ],
    )
    .await
}

pub async fn create_task_column(
    db: &Db,
    viewer: &str,
    name: String,
    kind: &str,
) -> Result<TaskColumn> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("type", kind.into())],
    )
    .await
}

pub async fn update_task_column(
    db: &Db,
    viewer: &str,
    id: &str,
    kind: Option<&str>,
) -> Result<TaskColumn> {
    change(db, viewer, id, vec![("type", opt(kind))]).await
}

pub async fn create_task_list_completed_status(
    db: &Db,
    viewer: &str,
    name: String,
    status_code: &str,
) -> Result<TaskListCompletedStatus> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("status_code", status_code.into())],
    )
    .await
}

pub async fn update_task_list_completed_status(
    db: &Db,
    viewer: &str,
    id: &str,
    status_code: Option<&str>,
) -> Result<TaskListCompletedStatus> {
    change(db, viewer, id, vec![("status_code", opt(status_code))]).await
}

pub async fn create_task_list_sort_status(
    db: &Db,
    viewer: &str,
    name: String,
    status_code: &str,
) -> Result<TaskListSortStatus> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("status_code", status_code.into())],
    )
    .await
}

pub async fn update_task_list_sort_status(
    db: &Db,
    viewer: &str,
    id: &str,
    status_code: Option<&str>,
) -> Result<TaskListSortStatus> {
    change(db, viewer, id, vec![("status_code", opt(status_code))]).await
}

pub async fn create_activity_type(
    db: &Db,
    viewer: &str,
    name: String,
    type_code: &str,
) -> Result<ActivityType> {
    insert(
        db,
        viewer,
        vec![("name", name.into()), ("type_code", type_code.into())],
    )
    .await
}

pub async fn update_activity_type(
    db: &Db,
    viewer: &str,
    id: &str,
    type_code: Option<&str>,
) -> Result<ActivityType> {
    change(db, viewer, id, vec![("type_code", opt(type_code))]).await
}
