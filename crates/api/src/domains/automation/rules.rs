//! Project rules: list / create / update / enable / delete, templates, the
//! run log, rule activity on a task, and live updates.
//!
//! Reading rules needs access to the project; changing them a workspace
//! Member (not a Guest) who may change the project.

use async_graphql::{Context, ID, InputObject, Object, Subscription};
use futures::Stream;
use planio_core::repo::{
    automation::rules::{self as repo, RuleInput, RuleRan, RulesChange},
    collab::roles::{Role, require_role},
    planning::{self as planning, privacy},
};

use super::{
    Subject, flush,
    types::{
        AutomationRule, AutomationRuleRan, AutomationRuleRun, AutomationRuleTemplate,
        AutomationRulesChange, RuleCommentAttribution, TaskRuleActivity,
    },
    visible_only,
};
use crate::{
    context::{CtxExt, GqlResult},
    scalars::Any,
    subscription::{Scope, subscribe},
};

/// The viewer may change the project's rules; returns the workspace id.
async fn can_edit(
    ctx: &Context<'_>,
    viewer: &str,
    project_id: &str,
) -> async_graphql::Result<String> {
    let ws = planning::project_write_access(ctx.db(), viewer, project_id)
        .await
        .gql()?;
    require_role(ctx.db(), viewer, &ws, Role::Member)
        .await
        .gql()?;
    Ok(ws)
}

async fn rule_for_edit(
    ctx: &Context<'_>,
    viewer: &str,
    id: &str,
) -> async_graphql::Result<repo::Rule> {
    let rule = repo::find(ctx.db(), id).await.gql()?;
    if !privacy::project_visible(ctx.db(), viewer, &rule.project_id)
        .await
        .gql()?
    {
        return Err(crate::context::gql_error(planio_core::Error::NotFound(
            format!("automation_rules {id}"),
        )));
    }
    can_edit(ctx, viewer, &rule.project_id).await?;
    Ok(rule)
}

#[derive(Default)]
pub struct RulesQuery;

#[Object]
impl RulesQuery {
    /// The project's rules in order.
    async fn automation_rules(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
    ) -> async_graphql::Result<Vec<AutomationRule>> {
        let viewer = ctx.viewer_id()?;
        planning::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        Ok(repo::list(ctx.db(), &project_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// A rule's newest runs (the run log).
    async fn automation_rule_runs(
        &self,
        ctx: &Context<'_>,
        rule_id: ID,
        #[graphql(default = 20)] first: i32,
    ) -> async_graphql::Result<Vec<AutomationRuleRun>> {
        let viewer = ctx.viewer_id()?;
        let rule = repo::find(ctx.db(), &rule_id).await.gql()?;
        planning::project_access(ctx.db(), &viewer, &rule.project_id)
            .await
            .gql()?;
        Ok(repo::runs(ctx.db(), &rule_id, first as i64)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Ready-made rules.
    async fn automation_rule_templates(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<AutomationRuleTemplate>> {
        ctx.viewer_id()?;
        Ok(repo::templates().into_iter().map(Into::into).collect())
    }

    /// What rules did to a task (projects the viewer may see), newest first.
    async fn task_rule_activity(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Vec<TaskRuleActivity>> {
        let viewer = ctx.viewer_id()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(repo::task_runs(ctx.db(), &viewer, &task_id)
            .await
            .gql()?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Comments on the task that rules posted.
    async fn rule_comment_attributions(
        &self,
        ctx: &Context<'_>,
        task_id: ID,
    ) -> async_graphql::Result<Vec<RuleCommentAttribution>> {
        let viewer = ctx.viewer_id()?;
        privacy::ensure_task_visible(ctx.db(), &viewer, &task_id)
            .await
            .gql()?;
        Ok(repo::feed_attributions(ctx.db(), &task_id)
            .await
            .gql()?
            .into_iter()
            .map(|(id, name)| RuleCommentAttribution {
                task_feed_id: ID(id),
                rule_name: name,
            })
            .collect())
    }
}

#[derive(InputObject)]
pub struct CreateAutomationRuleInput {
    pub project_id: ID,
    pub name: String,
    #[graphql(default = true)]
    pub enabled: bool,
    /// `{ type: TASK_ADDED|MOVED_TO_SECTION|COMPLETED|UNCOMPLETED|ASSIGNEE_CHANGED|DUE_SOON|OVERDUE|TAG_ADDED|PRIORITY_CHANGED|COMMENT_ADDED, … }`.
    pub trigger: Any,
    /// `[{ type: SECTION_IS|ASSIGNEE_IS|HAS_TAG|PRIORITY_IS|DUE_DATE_SET|DUE_DATE_UNSET|CUSTOM_FIELD, … }]`.
    pub conditions: Option<Any>,
    /// `[{ type: MOVE_TO_SECTION|MARK_COMPLETE|MARK_INCOMPLETE|ASSIGN|UNASSIGN|SET_DUE_DATE|SET_PRIORITY|ADD_TAG|REMOVE_TAG|ADD_COLLABORATOR|ADD_COMMENT|CREATE_SUBTASKS|ADD_TO_PROJECT, … }]`.
    pub actions: Any,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct UpdateAutomationRuleInput {
    pub id: ID,
    pub name: String,
    pub enabled: bool,
    pub trigger: Any,
    pub conditions: Option<Any>,
    pub actions: Any,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct SetAutomationRuleEnabledInput {
    pub id: ID,
    pub enabled: bool,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct DeleteAutomationRuleInput {
    pub id: ID,
    pub request_id: String,
}

#[derive(InputObject)]
pub struct CreateAutomationRuleFromTemplateInput {
    pub project_id: ID,
    pub template_key: String,
    pub request_id: String,
}

#[derive(Default)]
pub struct RulesMutation;

#[Object]
impl RulesMutation {
    async fn create_automation_rule(
        &self,
        ctx: &Context<'_>,
        input: CreateAutomationRuleInput,
    ) -> async_graphql::Result<AutomationRule> {
        let viewer = ctx.viewer_id()?;
        can_edit(ctx, &viewer, &input.project_id).await?;
        let (rule, out) = repo::create(
            ctx.db(),
            &viewer,
            &input.project_id,
            RuleInput {
                name: input.name,
                enabled: input.enabled,
                trigger: input.trigger.0,
                conditions: input.conditions.map(|c| c.0).unwrap_or_default(),
                actions: input.actions.0,
            },
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(rule.into())
    }

    /// Replace a rule's definition; the editor becomes its author.
    async fn update_automation_rule(
        &self,
        ctx: &Context<'_>,
        input: UpdateAutomationRuleInput,
    ) -> async_graphql::Result<AutomationRule> {
        let viewer = ctx.viewer_id()?;
        rule_for_edit(ctx, &viewer, &input.id).await?;
        let (rule, out) = repo::update(
            ctx.db(),
            &viewer,
            &input.id,
            RuleInput {
                name: input.name,
                enabled: input.enabled,
                trigger: input.trigger.0,
                conditions: input.conditions.map(|c| c.0).unwrap_or_default(),
                actions: input.actions.0,
            },
        )
        .await
        .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(rule.into())
    }

    async fn set_automation_rule_enabled(
        &self,
        ctx: &Context<'_>,
        input: SetAutomationRuleEnabledInput,
    ) -> async_graphql::Result<AutomationRule> {
        let viewer = ctx.viewer_id()?;
        rule_for_edit(ctx, &viewer, &input.id).await?;
        let (rule, out) = repo::set_enabled(ctx.db(), &input.id, input.enabled)
            .await
            .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(rule.into())
    }

    async fn delete_automation_rule(
        &self,
        ctx: &Context<'_>,
        input: DeleteAutomationRuleInput,
    ) -> async_graphql::Result<AutomationRule> {
        let viewer = ctx.viewer_id()?;
        rule_for_edit(ctx, &viewer, &input.id).await?;
        let (rule, out) = repo::delete(ctx.db(), &input.id).await.gql()?;
        flush(ctx, out, &input.request_id);
        Ok(rule.into())
    }

    /// Add a ready-made rule; sections it needs (e.g. "Done") are created.
    async fn create_automation_rule_from_template(
        &self,
        ctx: &Context<'_>,
        input: CreateAutomationRuleFromTemplateInput,
    ) -> async_graphql::Result<AutomationRule> {
        let viewer = ctx.viewer_id()?;
        can_edit(ctx, &viewer, &input.project_id).await?;
        let (rule, _sections, out) =
            repo::create_from_template(ctx.db(), &viewer, &input.project_id, &input.template_key)
                .await
                .gql()?;
        flush(ctx, out, &input.request_id);
        Ok(rule.into())
    }
}

#[derive(Default)]
pub struct RulesSubscription;

#[Subscription]
impl RulesSubscription {
    /// A rule of the project was created, changed or deleted.
    async fn automation_rules_changed(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = AutomationRulesChange> + use<>> {
        let viewer = ctx.viewer_id()?;
        planning::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let s = subscribe::<RulesChange>(
            ctx.bus(),
            repo::RULES_TOPIC,
            Scope::Key(&project_id),
            request_id,
        );
        Ok(visible_only(
            ctx.db().clone(),
            viewer,
            s,
            |c| Subject::Project(c.project_id.clone()),
            |c| AutomationRulesChange {
                project_id: ID(c.project_id),
                rule_id: ID(c.rule_id),
                rule: c.rule.map(Into::into),
            },
        ))
    }

    /// A rule of the project ran (the run log grows).
    async fn automation_rule_ran(
        &self,
        ctx: &Context<'_>,
        project_id: ID,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = AutomationRuleRan> + use<>> {
        let viewer = ctx.viewer_id()?;
        planning::project_access(ctx.db(), &viewer, &project_id)
            .await
            .gql()?;
        let s = subscribe::<RuleRan>(
            ctx.bus(),
            repo::RUN_TOPIC,
            Scope::Key(&project_id),
            request_id,
        );
        Ok(visible_only(
            ctx.db().clone(),
            viewer,
            s,
            |c| Subject::Project(c.project_id.clone()),
            |c| AutomationRuleRan {
                project_id: ID(c.project_id),
                rule_name: c.rule_name,
                run: c.run.into(),
            },
        ))
    }
}
