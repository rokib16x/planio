//! Field definitions: library, project fields, options and column settings.

use async_graphql::{Context, ID, InputObject, Object};
use planio_core::repo::fields as repo;

use super::{
    emit_fields,
    types::{CustomField, CustomFieldType, ScopedCustomField},
};
use crate::context::{CtxExt, GqlResult};

#[derive(Default)]
pub struct FieldDefsQuery;

#[Object]
impl FieldDefsQuery {
    /// The workspace's field library (fields that projects can add), by name.
    async fn library_custom_fields(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
        #[graphql(default)] include_archived: bool,
    ) -> async_graphql::Result<Vec<CustomField>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::library_fields(ctx.db(), &viewer, &workspace_id, include_archived)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Every field of the workspace the viewer may see: library fields and
    /// the fields of projects visible to them (search filters, MCP).
    async fn workspace_custom_fields(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<CustomField>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::workspace_fields(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// A project's fields with their column/board settings, in order.
    async fn project_custom_fields(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Vec<ScopedCustomField>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::project_fields(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// The library fields with the viewer's My Tasks column settings.
    async fn my_tasks_custom_fields(
        &self,
        ctx: &Context<'_>,
        workspace_id: ID,
    ) -> async_graphql::Result<Vec<ScopedCustomField>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::my_tasks_fields(ctx.db(), &viewer, &workspace_id)
            .await
            .gql()?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// One field (null when it doesn't exist or is hidden from the viewer).
    async fn custom_field(
        &self,
        ctx: &Context<'_>,
        id: ID,
    ) -> async_graphql::Result<Option<CustomField>> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::visible_field(ctx.db(), &viewer, &id)
            .await
            .ok()
            .map(Into::into))
    }
}

#[derive(InputObject)]
pub struct CustomFieldOptionInput {
    pub name: String,
    pub color: Option<String>,
}

#[derive(InputObject)]
pub struct CreateCustomFieldInput {
    pub workspace_id: ID,
    /// Make it a field of this project only (else a library field).
    pub project_id: Option<ID>,
    /// Also add the new library field to this project.
    pub add_to_project_id: Option<ID>,
    pub name: String,
    #[graphql(default)]
    pub description: String,
    #[graphql(name = "type")]
    pub field_type: CustomFieldType,
    pub number_format: Option<String>,
    pub unit: Option<String>,
    pub decimals: Option<i32>,
    #[graphql(default)]
    pub options: Vec<CustomFieldOptionInput>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateCustomFieldInput {
    pub id: ID,
    pub name: Option<String>,
    pub description: Option<String>,
    pub number_format: Option<String>,
    pub unit: Option<String>,
    pub decimals: Option<i32>,
    pub archived: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteCustomFieldInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateCustomFieldOptionInput {
    pub field_id: ID,
    pub name: String,
    pub color: Option<String>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateCustomFieldOptionInput {
    pub id: ID,
    pub name: Option<String>,
    pub color: Option<String>,
    pub archived: Option<bool>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ReorderCustomFieldOptionsInput {
    pub field_id: ID,
    pub option_ids: Vec<ID>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteCustomFieldOptionInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct ProjectCustomFieldInput {
    pub project_id: ID,
    pub field_id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateProjectCustomFieldInput {
    pub project_id: ID,
    pub field_id: ID,
    pub column_width: Option<String>,
    pub column_order: Option<i32>,
    pub column_visible: Option<bool>,
    pub board_visible: Option<bool>,
    pub position: Option<f64>,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateMyTasksCustomFieldColumnInput {
    pub workspace_id: ID,
    pub field_id: ID,
    pub column_width: Option<String>,
    pub column_order: Option<i32>,
    pub column_visible: Option<bool>,
    pub board_visible: Option<bool>,
    pub request_id: String,
}

fn emit_for(ctx: &Context<'_>, f: &repo::Field, request_id: &str) {
    emit_fields(
        ctx,
        &f.row.workspace_id,
        f.row.project_id.as_deref(),
        Some(&f.row.id),
        request_id,
    );
}

#[derive(Default)]
pub struct FieldDefsMutation;

#[Object]
impl FieldDefsMutation {
    /// A library field (workspace Members) or a project field (project write
    /// access), with its options.
    async fn create_custom_field(
        &self,
        ctx: &Context<'_>,
        input: CreateCustomFieldInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::create_field(
            ctx.db(),
            &viewer,
            repo::NewField {
                workspace_id: input.workspace_id.0,
                project_id: input.project_id.map(|p| p.0),
                add_to_project_id: input.add_to_project_id.clone().map(|p| p.0),
                name: input.name,
                description: input.description,
                field_type: input.field_type.into(),
                number_format: input.number_format,
                unit: input.unit,
                decimals: input.decimals,
                options: input
                    .options
                    .into_iter()
                    .map(|o| repo::NewOption {
                        name: o.name,
                        color: o.color,
                    })
                    .collect(),
            },
        )
        .await
        .gql()?;
        emit_for(ctx, &f, &input.request_id);
        if let Some(p) = &input.add_to_project_id {
            emit_fields(
                ctx,
                &f.row.workspace_id,
                Some(p),
                Some(&f.row.id),
                &input.request_id,
            );
        }
        Ok(f.into())
    }

    /// Rename, describe, change number settings or archive (the type can't change).
    async fn update_custom_field(
        &self,
        ctx: &Context<'_>,
        input: UpdateCustomFieldInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::update_field(
            ctx.db(),
            &viewer,
            &input.id,
            repo::FieldPatch {
                name: input.name,
                description: input.description,
                number_format: input.number_format,
                unit: input.unit,
                decimals: input.decimals,
                archived: input.archived,
            },
        )
        .await
        .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    /// Delete a field and all its values (archive to keep them).
    async fn delete_custom_field(
        &self,
        ctx: &Context<'_>,
        input: DeleteCustomFieldInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::delete_field(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    async fn create_custom_field_option(
        &self,
        ctx: &Context<'_>,
        input: CreateCustomFieldOptionInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::add_option(
            ctx.db(),
            &viewer,
            &input.field_id,
            &input.name,
            input.color.as_deref(),
        )
        .await
        .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    /// Rename, recolor or archive an option.
    async fn update_custom_field_option(
        &self,
        ctx: &Context<'_>,
        input: UpdateCustomFieldOptionInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::update_option(
            ctx.db(),
            &viewer,
            &input.id,
            input.name.as_deref(),
            input.color.as_deref(),
            input.archived,
        )
        .await
        .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    async fn reorder_custom_field_options(
        &self,
        ctx: &Context<'_>,
        input: ReorderCustomFieldOptionsInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let ids: Vec<String> = input.option_ids.into_iter().map(|i| i.0).collect();
        let f = repo::reorder_options(ctx.db(), &viewer, &input.field_id, &ids)
            .await
            .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    /// Delete an option (removed from every task).
    async fn delete_custom_field_option(
        &self,
        ctx: &Context<'_>,
        input: DeleteCustomFieldOptionInput,
    ) -> async_graphql::Result<CustomField> {
        let viewer = ctx.viewer_id()?;
        let f = repo::delete_option(ctx.db(), &viewer, &input.id)
            .await
            .gql()?;
        emit_for(ctx, &f, &input.request_id);
        Ok(f.into())
    }

    /// Add a library field to a project (a list column).
    async fn add_custom_field_to_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectCustomFieldInput,
    ) -> async_graphql::Result<Vec<ScopedCustomField>> {
        let viewer = ctx.viewer_id()?;
        let rows = repo::add_to_project(ctx.db(), &viewer, &input.project_id, &input.field_id)
            .await
            .gql()?;
        let ws = repo::field(ctx.db(), &input.field_id)
            .await
            .gql()?
            .row
            .workspace_id;
        emit_fields(
            ctx,
            &ws,
            Some(&input.project_id),
            Some(&input.field_id),
            &input.request_id,
        );
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// Remove a field from a project: library fields are unlinked (values
    /// stay), the project's own fields are deleted.
    async fn remove_custom_field_from_project(
        &self,
        ctx: &Context<'_>,
        input: ProjectCustomFieldInput,
    ) -> async_graphql::Result<Vec<ScopedCustomField>> {
        let viewer = ctx.viewer_id()?;
        let ws = repo::visible_field(ctx.db(), &viewer, &input.field_id)
            .await
            .gql()?
            .row
            .workspace_id;
        let rows = repo::remove_from_project(ctx.db(), &viewer, &input.project_id, &input.field_id)
            .await
            .gql()?;
        emit_fields(
            ctx,
            &ws,
            Some(&input.project_id),
            Some(&input.field_id),
            &input.request_id,
        );
        Ok(rows.into_iter().map(Into::into).collect())
    }

    /// A field's list column (width, order, shown) and board setting in a project.
    async fn update_project_custom_field(
        &self,
        ctx: &Context<'_>,
        input: UpdateProjectCustomFieldInput,
    ) -> async_graphql::Result<ScopedCustomField> {
        let viewer = ctx.viewer_id()?;
        let settings = repo::update_project_field(
            ctx.db(),
            &viewer,
            &input.project_id,
            &input.field_id,
            repo::ColumnPatch {
                width: input.column_width,
                order: input.column_order,
                visible: input.column_visible,
                board_visible: input.board_visible,
                position: input.position,
            },
        )
        .await
        .gql()?;
        let field = repo::field(ctx.db(), &input.field_id).await.gql()?;
        emit_fields(
            ctx,
            &field.row.workspace_id,
            Some(&input.project_id),
            Some(&input.field_id),
            &input.request_id,
        );
        Ok(repo::ScopedField { field, settings }.into())
    }

    /// The viewer's My Tasks column of a library field.
    async fn update_my_tasks_custom_field_column(
        &self,
        ctx: &Context<'_>,
        input: UpdateMyTasksCustomFieldColumnInput,
    ) -> async_graphql::Result<ScopedCustomField> {
        let viewer = ctx.viewer_id()?;
        let settings = repo::update_my_tasks_column(
            ctx.db(),
            &viewer,
            &input.workspace_id,
            &input.field_id,
            repo::ColumnPatch {
                width: input.column_width,
                order: input.column_order,
                visible: input.column_visible,
                board_visible: input.board_visible,
                position: None,
            },
        )
        .await
        .gql()?;
        let field = repo::field(ctx.db(), &input.field_id).await.gql()?;
        Ok(repo::ScopedField { field, settings }.into())
    }
}
