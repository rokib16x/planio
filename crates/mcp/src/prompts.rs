//! Prompts: ready-made instructions that drive the tools.

use rmcp::{
    handler::server::wrapper::Parameters,
    model::{PromptMessage, Role},
    prompt, prompt_router,
    schemars::{self, JsonSchema},
};
use serde::Deserialize;

use crate::PlanioMcp;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanDayArgs {
    /// Today's date (YYYY-MM-DD) in your time zone.
    pub today: Option<String>,
    /// Your UTC offset, e.g. `+06:00`.
    pub utc_offset: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SummarizeProjectArgs {
    /// The project's name or id.
    pub project: String,
}

#[prompt_router(vis = "pub(crate)")]
impl PlanioMcp {
    /// Review your open and due tasks and propose a realistic plan for today.
    #[prompt(name = "plan_my_day")]
    async fn plan_my_day(&self, Parameters(args): Parameters<PlanDayArgs>) -> Vec<PromptMessage> {
        let today = args
            .today
            .unwrap_or_else(|| "today (ask me if unsure)".to_owned());
        let offset = args.utc_offset.unwrap_or_else(|| "+00:00".to_owned());
        vec![PromptMessage::new_text(
            Role::User,
            format!(
                "Help me plan my day in Planio. Today is {today}; my UTC offset is {offset}.\n\
                 1. Call `whoami`, then `list_my_tasks` (utc_offset {offset}) for open tasks, and again with \
                 due_before set to today for anything overdue or due today.\n\
                 2. Check `list_inbox` for recent activity that needs a reply.\n\
                 3. Propose a short, prioritized plan: overdue first, then due today, then high priority, \
                 with a rough time estimate each. Point out tasks without due dates that look urgent.\n\
                 4. Ask before changing anything; when I agree, use `update_task` (due dates, priority, \
                 completion) and `add_comment` for notes."
            ),
        )]
    }

    /// Summarize a project's status: progress per section, overdue and
    /// upcoming work, recent discussion and risks.
    #[prompt(name = "summarize_project")]
    async fn summarize_project(
        &self,
        Parameters(args): Parameters<SummarizeProjectArgs>,
    ) -> Vec<PromptMessage> {
        vec![PromptMessage::new_text(
            Role::User,
            format!(
                "Summarize the Planio project \"{}\".\n\
                 1. Find it with `search` (kinds: [\"projects\"]) unless it is already an id.\n\
                 2. Call `list_project_tasks` with include_all=true and look at the busiest or overdue \
                 tasks with `get_task`.\n\
                 3. Write a brief status report: what's done, what's in progress per section, overdue and \
                 upcoming deadlines, who owns what, blockers or risks from the comments, and suggested next steps.",
                args.project
            ),
        )]
    }
}
