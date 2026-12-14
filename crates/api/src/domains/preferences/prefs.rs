//! `myPreferences`, `updateMyPreferences` (partial) and `myPreferencesUpdated`
//! (other tabs of the same teammate apply changes live; the sender's own
//! `requestId` is skipped).

use async_graphql::{Context, Enum, InputObject, Object, SimpleObject, Subscription};
use futures::{Stream, StreamExt};
use planio_core::{models as m, repo::preferences as repo};

use crate::{
    context::{CtxExt, GqlResult},
    subscription::{Scope, subscribe},
};

const TOPIC: &str = "myPreferencesUpdated";

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::Theme")]
pub enum Theme {
    Light,
    Dark,
    /// Follow the operating system (`prefers-color-scheme`).
    System,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::Accent")]
pub enum Accent {
    Teal,
    Blue,
    Purple,
    Pink,
    Orange,
    Green,
    Red,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::Density")]
pub enum Density {
    Comfortable,
    Compact,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::LandingPage")]
pub enum LandingPage {
    Home,
    MyTasks,
    Inbox,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::TaskView")]
pub enum TaskView {
    Overview,
    List,
    Board,
    Calendar,
    Files,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::WeekStart")]
pub enum WeekStart {
    Sunday,
    Monday,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::DateFormat")]
pub enum DateFormat {
    /// `Mar 5`
    MonthDay,
    /// `5 Mar`
    DayMonth,
    /// `2026-03-05`
    Iso,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::TimeFormat")]
pub enum TimeFormat {
    /// `5:30 pm`
    TwelveHour,
    /// `17:30`
    TwentyFourHour,
}

/// How notification emails are sent.
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::EmailFrequency")]
pub enum EmailFrequency {
    /// One email per Inbox entry, after a short delay (skipped once read).
    Instant,
    Hourly,
    Daily,
    Off,
}

#[derive(Enum, Copy, Clone, Eq, PartialEq)]
#[graphql(remote = "planio_core::models::SidebarSection")]
pub enum SidebarSection {
    Favorites,
    SavedSearches,
    Projects,
    Teammates,
    /// Portfolios and Goals.
    Portfolios,
}

/// Which notification types are on, per channel (Inbox or email).
#[derive(SimpleObject, InputObject, Clone, Copy)]
#[graphql(input_name = "InboxNotificationsInput", name = "InboxNotifications")]
pub struct InboxNotifications {
    pub assigned: bool,
    pub comments: bool,
    pub mentions: bool,
    pub likes: bool,
    pub due_soon: bool,
    pub project_updates: bool,
    /// Tasks I follow completed or their due date changed.
    pub task_updates: bool,
    /// Added as a collaborator or to a project; my invites accepted.
    pub membership: bool,
    /// My "Remind me" reminders.
    pub reminders: bool,
}

impl From<m::InboxNotifications> for InboxNotifications {
    fn from(n: m::InboxNotifications) -> Self {
        Self {
            assigned: n.assigned,
            comments: n.comments,
            mentions: n.mentions,
            likes: n.likes,
            due_soon: n.due_soon,
            project_updates: n.project_updates,
            task_updates: n.task_updates,
            membership: n.membership,
            reminders: n.reminders,
        }
    }
}

/// A partial update of `InboxNotifications`.
#[derive(InputObject, Default)]
pub struct InboxNotificationsPatchInput {
    pub assigned: Option<bool>,
    pub comments: Option<bool>,
    pub mentions: Option<bool>,
    pub likes: Option<bool>,
    pub due_soon: Option<bool>,
    pub project_updates: Option<bool>,
    pub task_updates: Option<bool>,
    pub membership: Option<bool>,
    pub reminders: Option<bool>,
}

impl From<InboxNotificationsPatchInput> for m::InboxNotificationsPatch {
    fn from(n: InboxNotificationsPatchInput) -> Self {
        Self {
            assigned: n.assigned,
            comments: n.comments,
            mentions: n.mentions,
            likes: n.likes,
            due_soon: n.due_soon,
            project_updates: n.project_updates,
            task_updates: n.task_updates,
            membership: n.membership,
            reminders: n.reminders,
        }
    }
}

/// One column of a saved list layout (matched by `TaskColumnType`).
#[derive(SimpleObject, InputObject, Clone)]
#[graphql(input_name = "TaskLayoutColumnInput")]
pub struct TaskLayoutColumn {
    pub kind: String,
    pub disabled: bool,
    pub width: String,
    pub order: i32,
}

/// "Save layout as default": columns, sort and completed filter.
#[derive(SimpleObject, InputObject, Clone)]
#[graphql(input_name = "TaskLayoutInput")]
pub struct TaskLayout {
    pub columns: Vec<TaskLayoutColumn>,
    pub sort_code: String,
    pub completed_code: String,
    /// RFC 3339; projects created later start with this layout.
    pub saved_at: String,
    /// Projects it was applied to automatically.
    pub applied_to: Vec<String>,
}

/// The viewer's preferences, defaults filled in.
#[derive(SimpleObject)]
#[graphql(name = "Preferences")]
pub struct PreferencesObject {
    pub schema_version: i32,
    pub theme: Theme,
    pub accent: Accent,
    pub density: Density,
    /// Root font size in px (14–18).
    pub font_size: i32,
    pub reduce_motion: bool,
    pub sidebar_collapsed: bool,
    pub hidden_sidebar_sections: Vec<SidebarSection>,
    pub landing_page: LandingPage,
    pub default_my_tasks_view: TaskView,
    pub default_project_view: TaskView,
    pub default_layout: Option<TaskLayout>,
    pub week_start: WeekStart,
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
    /// IANA time zone; empty until the app saves the browser's zone.
    pub time_zone: String,
    pub inbox_notifications: InboxNotifications,
    pub browser_notifications: bool,
    /// Which Inbox entries are also emailed.
    pub email_notifications: InboxNotifications,
    pub email_frequency: EmailFrequency,
    pub shortcuts_enabled: bool,
}

impl From<m::Preferences> for PreferencesObject {
    fn from(p: m::Preferences) -> Self {
        Self {
            schema_version: p.schema_version,
            theme: p.theme.into(),
            accent: p.accent.into(),
            density: p.density.into(),
            font_size: p.font_size,
            reduce_motion: p.reduce_motion,
            sidebar_collapsed: p.sidebar_collapsed,
            hidden_sidebar_sections: p
                .hidden_sidebar_sections
                .into_iter()
                .map(Into::into)
                .collect(),
            landing_page: p.landing_page.into(),
            default_my_tasks_view: p.default_my_tasks_view.into(),
            default_project_view: p.default_project_view.into(),
            default_layout: p.default_layout.map(|l| TaskLayout {
                columns: l
                    .columns
                    .into_iter()
                    .map(|c| TaskLayoutColumn {
                        kind: c.kind,
                        disabled: c.disabled,
                        width: c.width,
                        order: c.order,
                    })
                    .collect(),
                sort_code: l.sort_code,
                completed_code: l.completed_code,
                saved_at: l.saved_at,
                applied_to: l.applied_to,
            }),
            week_start: p.week_start.into(),
            date_format: p.date_format.into(),
            time_format: p.time_format.into(),
            time_zone: p.time_zone,
            inbox_notifications: p.inbox_notifications.into(),
            browser_notifications: p.browser_notifications,
            email_notifications: p.email_notifications.into(),
            email_frequency: p.email_frequency.into(),
            shortcuts_enabled: p.shortcuts_enabled,
        }
    }
}

/// Partial update: omitted fields keep their value.
#[derive(InputObject)]
pub struct UpdateMyPreferencesInput {
    pub theme: Option<Theme>,
    pub accent: Option<Accent>,
    pub density: Option<Density>,
    pub font_size: Option<i32>,
    pub reduce_motion: Option<bool>,
    pub sidebar_collapsed: Option<bool>,
    pub hidden_sidebar_sections: Option<Vec<SidebarSection>>,
    pub landing_page: Option<LandingPage>,
    pub default_my_tasks_view: Option<TaskView>,
    pub default_project_view: Option<TaskView>,
    /// Replaces the saved layout.
    pub default_layout: Option<TaskLayout>,
    /// Forget the saved layout (wins over `defaultLayout`).
    pub clear_default_layout: Option<bool>,
    pub week_start: Option<WeekStart>,
    pub date_format: Option<DateFormat>,
    pub time_format: Option<TimeFormat>,
    /// IANA time zone name (e.g. `America/New_York`).
    pub time_zone: Option<String>,
    pub inbox_notifications: Option<InboxNotificationsPatchInput>,
    pub browser_notifications: Option<bool>,
    pub email_notifications: Option<InboxNotificationsPatchInput>,
    pub email_frequency: Option<EmailFrequency>,
    pub shortcuts_enabled: Option<bool>,
    pub request_id: String,
}

impl From<UpdateMyPreferencesInput> for m::PreferencesPatch {
    fn from(i: UpdateMyPreferencesInput) -> Self {
        let layout = if i.clear_default_layout == Some(true) {
            Some(None)
        } else {
            i.default_layout.map(|l| {
                Some(m::TaskLayout {
                    columns: l
                        .columns
                        .into_iter()
                        .map(|c| m::LayoutColumn {
                            kind: c.kind,
                            disabled: c.disabled,
                            width: c.width,
                            order: c.order,
                        })
                        .collect(),
                    sort_code: l.sort_code,
                    completed_code: l.completed_code,
                    saved_at: l.saved_at,
                    applied_to: l.applied_to,
                })
            })
        };
        m::PreferencesPatch {
            theme: i.theme.map(Into::into),
            accent: i.accent.map(Into::into),
            density: i.density.map(Into::into),
            font_size: i.font_size,
            reduce_motion: i.reduce_motion,
            sidebar_collapsed: i.sidebar_collapsed,
            hidden_sidebar_sections: i
                .hidden_sidebar_sections
                .map(|v| v.into_iter().map(Into::into).collect()),
            landing_page: i.landing_page.map(Into::into),
            default_my_tasks_view: i.default_my_tasks_view.map(Into::into),
            default_project_view: i.default_project_view.map(Into::into),
            default_layout: layout,
            week_start: i.week_start.map(Into::into),
            date_format: i.date_format.map(Into::into),
            time_format: i.time_format.map(Into::into),
            time_zone: i.time_zone,
            inbox_notifications: i.inbox_notifications.unwrap_or_default().into(),
            browser_notifications: i.browser_notifications,
            email_notifications: i.email_notifications.unwrap_or_default().into(),
            email_frequency: i.email_frequency.map(Into::into),
            shortcuts_enabled: i.shortcuts_enabled,
        }
    }
}

#[derive(Default)]
pub struct PrefsQuery;

#[Object]
impl PrefsQuery {
    /// The signed-in teammate's preferences (defaults until first saved).
    async fn my_preferences(&self, ctx: &Context<'_>) -> async_graphql::Result<PreferencesObject> {
        let viewer = ctx.viewer_id()?;
        Ok(repo::get(ctx.db(), &viewer).await.gql()?.into())
    }
}

#[derive(Default)]
pub struct PrefsMutation;

#[Object]
impl PrefsMutation {
    /// Change some preferences. Broadcast on `myPreferencesUpdated` to the
    /// viewer's other tabs.
    async fn update_my_preferences(
        &self,
        ctx: &Context<'_>,
        input: UpdateMyPreferencesInput,
    ) -> async_graphql::Result<PreferencesObject> {
        let viewer = ctx.viewer_id()?;
        let request_id = input.request_id.clone();
        if let Some(tz) = &input.time_zone
            && !planio_core::repo::automation::tz::is_known(ctx.db(), tz)
                .await
                .gql()?
        {
            return Err(crate::context::gql_error(planio_core::Error::Invalid(
                format!("unknown time zone {tz}"),
            )));
        }
        let prefs = repo::update(ctx.db(), &viewer, input.into()).await.gql()?;
        ctx.bus().emit(TOPIC, "", &request_id, &viewer, &prefs);
        Ok(prefs.into())
    }
}

#[derive(Default)]
pub struct PrefsSubscription;

#[Subscription]
impl PrefsSubscription {
    /// The viewer's preferences after a change made elsewhere (other tabs or
    /// devices; this `requestId`'s own changes are skipped).
    async fn my_preferences_updated(
        &self,
        ctx: &Context<'_>,
        request_id: String,
    ) -> async_graphql::Result<impl Stream<Item = PreferencesObject> + use<>> {
        let viewer = ctx.viewer_id()?;
        Ok(
            subscribe::<m::Preferences>(ctx.bus(), TOPIC, Scope::Key(&viewer), request_id)
                .map(PreferencesObject::from),
        )
    }
}
