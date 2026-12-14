//! Per-teammate preferences (`teammate_preferences`, migration `0006`).
//!
//! Hand-written (not generated): the row stores a JSON document plus its schema
//! version, and [`Preferences`] is that document with every default filled in.
//! Unknown keys are ignored and missing keys take their default, so older rows
//! keep working when fields are added; bump [`PREFERENCES_SCHEMA_VERSION`] and
//! extend [`Preferences::migrate`] only when a field changes meaning.
//!
//! The enums serialize like their GraphQL counterparts (`SCREAMING_SNAKE_CASE`),
//! so the app deserializes `myPreferences` straight into these types.

use serde::{Deserialize, Serialize};

/// Current version of the stored preferences document.
pub const PREFERENCES_SCHEMA_VERSION: i32 = 1;

/// Base font sizes the app offers (px of the root font size).
pub const FONT_SIZES: &[i32] = &[14, 15, 16, 17, 18];
pub const DEFAULT_FONT_SIZE: i32 = 16;

macro_rules! pref_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident => $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        pub enum $name {
            $($(#[$vm])* $v,)+
        }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            /// Lower-case token used in CSS data attributes and the cookie mirror.
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($name::$v),)+ _ => None }
            }
        }
    };
}

pref_enum!(
    /// Color theme. `System` follows `prefers-color-scheme`.
    Theme { #[default] Light => "light", Dark => "dark", System => "system" }
);
pref_enum!(
    /// Accent palette used for primary buttons, links and selection.
    Accent {
        #[default] Teal => "teal", Blue => "blue", Purple => "purple", Pink => "pink",
        Orange => "orange", Green => "green", Red => "red",
    }
);
pref_enum!(
    /// Row heights and paddings.
    Density { #[default] Comfortable => "comfortable", Compact => "compact" }
);
pref_enum!(
    /// Where `/` lands on a fresh page load.
    LandingPage { #[default] Home => "home", MyTasks => "my_tasks", Inbox => "inbox" }
);
pref_enum!(
    /// A task view tab.
    TaskView {
        Overview => "overview", #[default] List => "list", Board => "board",
        Calendar => "calendar", Files => "files",
    }
);
pref_enum!(
    /// First day of the week in calendars and date pickers.
    WeekStart { #[default] Sunday => "sunday", Monday => "monday" }
);
pref_enum!(
    /// Short date labels: `Mar 5`, `5 Mar` or `2026-03-05`.
    DateFormat { #[default] MonthDay => "month_day", DayMonth => "day_month", Iso => "iso" }
);
pref_enum!(
    /// Clock for time labels: `5:30 pm` or `17:30`.
    TimeFormat { #[default] TwelveHour => "12h", TwentyFourHour => "24h" }
);
pref_enum!(
    /// How notification emails are sent: one per Inbox entry (after a short
    /// delay, skipped once read), an hourly or daily digest, or not at all.
    EmailFrequency { #[default] Instant => "instant", Hourly => "hourly", Daily => "daily", Off => "off" }
);
pref_enum!(
    /// Sidebar sections that can be hidden.
    SidebarSection {
        #[default] Favorites => "favorites", SavedSearches => "saved_searches",
        Projects => "projects", Teammates => "teammates", Portfolios => "portfolios",
    }
);

/// Which events notify me, per channel: [`Preferences::inbox_notifications`]
/// (what shows in the Inbox; off types are not created at all) and
/// [`Preferences::email_notifications`] (which Inbox entries are also emailed).
/// Keys are the notification categories of migrations/0011_notifications.sql
/// (`planio_notify_category`), whose SQL defaults match [`Default`] and
/// [`InboxNotifications::email_defaults`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InboxNotifications {
    /// Tasks assigned to me or unassigned from me.
    pub assigned: bool,
    /// New comments on tasks I follow (assigned, created or collaborating).
    pub comments: bool,
    /// @mentions in task descriptions, comments and messages.
    pub mentions: bool,
    /// Likes on my tasks and comments.
    pub likes: bool,
    /// My tasks due within a day, and overdue.
    pub due_soon: bool,
    /// Project status updates and new tasks in my projects.
    pub project_updates: bool,
    /// Tasks I follow completed or their due date changed.
    pub task_updates: bool,
    /// Added as a collaborator or to a project; invites I sent accepted.
    pub membership: bool,
    /// My own "Remind me" reminders.
    pub reminders: bool,
}

impl Default for InboxNotifications {
    fn default() -> Self {
        Self {
            assigned: true,
            comments: true,
            mentions: true,
            likes: true,
            due_soon: true,
            project_updates: true,
            task_updates: true,
            membership: true,
            reminders: true,
        }
    }
}

impl InboxNotifications {
    /// Defaults of the email channel: the events that need attention.
    pub fn email_defaults() -> Self {
        Self {
            assigned: true,
            comments: true,
            mentions: true,
            likes: false,
            due_soon: true,
            project_updates: false,
            task_updates: false,
            membership: true,
            reminders: true,
        }
    }

    /// Whether a category (`planio_notify_category`) is on.
    pub fn category(&self, key: &str) -> bool {
        match key {
            "assigned" => self.assigned,
            "comments" => self.comments,
            "mentions" => self.mentions,
            "likes" => self.likes,
            "dueSoon" => self.due_soon,
            "projectUpdates" => self.project_updates,
            "taskUpdates" => self.task_updates,
            "membership" => self.membership,
            "reminders" => self.reminders,
            _ => true,
        }
    }

    fn apply(&mut self, n: InboxNotificationsPatch) {
        macro_rules! set_n {
            ($($f:ident),+) => { $( if let Some(v) = n.$f { self.$f = v; } )+ };
        }
        set_n!(
            assigned,
            comments,
            mentions,
            likes,
            due_soon,
            project_updates,
            task_updates,
            membership,
            reminders
        );
    }
}

/// A partial update of [`InboxNotifications`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InboxNotificationsPatch {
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

fn email_defaults() -> InboxNotifications {
    InboxNotifications::email_defaults()
}

/// Missing keys of a stored `emailNotifications` take the email defaults.
fn de_email<'de, D: serde::Deserializer<'de>>(d: D) -> Result<InboxNotifications, D::Error> {
    let patch = Option::<InboxNotificationsPatch>::deserialize(d)?.unwrap_or_default();
    let mut n = InboxNotifications::email_defaults();
    n.apply(patch);
    Ok(n)
}

/// One column of a saved list layout, matched by its `TaskColumnType`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LayoutColumn {
    /// `TaskColumnType` (`ASSIGNEE`, `DUE_DATE`, …).
    pub kind: String,
    pub disabled: bool,
    pub width: String,
    pub order: i32,
}

/// "Save layout as default": columns, sort and completed filter of a list view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskLayout {
    pub columns: Vec<LayoutColumn>,
    /// `TaskListSortStatusCode`.
    pub sort_code: String,
    /// `TaskListCompletedStatusCode`.
    pub completed_code: String,
    /// When it was saved (RFC 3339); projects created later start with it.
    pub saved_at: String,
    /// Projects it was already applied to automatically (most recent last).
    pub applied_to: Vec<String>,
}

/// How many project ids [`TaskLayout::applied_to`] keeps.
pub const LAYOUT_APPLIED_CAP: usize = 200;

/// A teammate's preferences with defaults filled in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub schema_version: i32,
    // appearance
    pub theme: Theme,
    pub accent: Accent,
    pub density: Density,
    pub font_size: i32,
    pub reduce_motion: bool,
    // layout
    pub sidebar_collapsed: bool,
    pub hidden_sidebar_sections: Vec<SidebarSection>,
    pub landing_page: LandingPage,
    pub default_my_tasks_view: TaskView,
    pub default_project_view: TaskView,
    pub default_layout: Option<TaskLayout>,
    // dates
    pub week_start: WeekStart,
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
    /// IANA time zone (e.g. `Europe/Berlin`) for server-side dates (repeating
    /// tasks, rules); empty until the app saves the browser's zone.
    pub time_zone: String,
    // notifications
    pub inbox_notifications: InboxNotifications,
    pub browser_notifications: bool,
    #[serde(default = "email_defaults", deserialize_with = "de_email")]
    pub email_notifications: InboxNotifications,
    pub email_frequency: EmailFrequency,
    // keyboard
    pub shortcuts_enabled: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            schema_version: PREFERENCES_SCHEMA_VERSION,
            theme: Theme::default(),
            accent: Accent::default(),
            density: Density::default(),
            font_size: DEFAULT_FONT_SIZE,
            reduce_motion: false,
            sidebar_collapsed: false,
            hidden_sidebar_sections: Vec::new(),
            landing_page: LandingPage::default(),
            default_my_tasks_view: TaskView::List,
            default_project_view: TaskView::List,
            default_layout: None,
            week_start: WeekStart::default(),
            date_format: DateFormat::default(),
            time_format: TimeFormat::default(),
            time_zone: String::new(),
            inbox_notifications: InboxNotifications::default(),
            browser_notifications: false,
            email_notifications: InboxNotifications::email_defaults(),
            email_frequency: EmailFrequency::default(),
            shortcuts_enabled: true,
        }
    }
}

/// A partial update: `None` keeps the current value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreferencesPatch {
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
    /// `Some(None)` clears the saved layout.
    pub default_layout: Option<Option<TaskLayout>>,
    pub week_start: Option<WeekStart>,
    pub date_format: Option<DateFormat>,
    pub time_format: Option<TimeFormat>,
    pub time_zone: Option<String>,
    pub inbox_notifications: InboxNotificationsPatch,
    pub browser_notifications: Option<bool>,
    pub email_notifications: InboxNotificationsPatch,
    pub email_frequency: Option<EmailFrequency>,
    pub shortcuts_enabled: Option<bool>,
}

/// Shape check of an IANA zone name (`Area/City`, `UTC`); the server also
/// checks it against Postgres' zone list.
pub fn valid_time_zone_name(tz: &str) -> bool {
    !tz.is_empty()
        && tz.len() <= 64
        && tz
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

impl Preferences {
    /// Read a stored document of `version`, filling in defaults.
    pub fn from_stored(version: i32, data: serde_json::Value) -> Self {
        let mut p: Preferences = serde_json::from_value(data).unwrap_or_default();
        p.schema_version = version;
        p.migrate();
        p.sanitize();
        p
    }

    /// Upgrade an older document in place (no changes of meaning yet).
    pub fn migrate(&mut self) {
        self.schema_version = PREFERENCES_SCHEMA_VERSION;
    }

    /// Clamp values a stored document might hold to valid ones.
    pub fn sanitize(&mut self) {
        if !FONT_SIZES.contains(&self.font_size) {
            self.font_size = DEFAULT_FONT_SIZE;
        }
        if self.default_my_tasks_view == TaskView::Overview {
            self.default_my_tasks_view = TaskView::List;
        }
        let mut seen = Vec::new();
        self.hidden_sidebar_sections.retain(|s| {
            let fresh = !seen.contains(s);
            seen.push(*s);
            fresh
        });
        if let Some(l) = &mut self.default_layout {
            let n = l.applied_to.len();
            if n > LAYOUT_APPLIED_CAP {
                l.applied_to.drain(..n - LAYOUT_APPLIED_CAP);
            }
        }
    }

    /// Apply a partial update; errors name the offending field.
    pub fn apply(&mut self, patch: PreferencesPatch) -> Result<(), String> {
        if let Some(size) = patch.font_size
            && !FONT_SIZES.contains(&size)
        {
            return Err(format!(
                "fontSize must be one of {}",
                FONT_SIZES
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(tz) = &patch.time_zone
            && !valid_time_zone_name(tz)
        {
            return Err("timeZone must be an IANA time zone name like Europe/Berlin".into());
        }
        if patch.default_my_tasks_view == Some(TaskView::Overview) {
            return Err("My Tasks has no overview; pick list, board, calendar or files".into());
        }
        if let Some(Some(layout)) = &patch.default_layout {
            if layout.columns.len() > 32 {
                return Err("defaultLayout has too many columns".into());
            }
            if layout.columns.iter().any(|c| {
                c.kind.is_empty()
                    || c.kind.len() > 64
                    || c.width.len() > 16
                    || !c
                        .kind
                        .chars()
                        .all(|ch| ch.is_ascii_uppercase() || ch == '_')
            }) {
                return Err("defaultLayout has an invalid column".into());
            }
            let code_ok = |s: &str| {
                s.len() <= 64
                    && s.chars()
                        .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            };
            if !code_ok(&layout.sort_code) || !code_ok(&layout.completed_code) {
                return Err("defaultLayout has an invalid sort or filter".into());
            }
        }
        macro_rules! set {
            ($($f:ident),+) => { $( if let Some(v) = patch.$f { self.$f = v; } )+ };
        }
        set!(
            theme,
            accent,
            density,
            font_size,
            reduce_motion,
            sidebar_collapsed,
            hidden_sidebar_sections,
            landing_page,
            default_my_tasks_view,
            default_project_view,
            default_layout,
            week_start,
            date_format,
            time_format,
            time_zone,
            browser_notifications,
            shortcuts_enabled
        );
        if let Some(v) = patch.email_frequency {
            self.email_frequency = v;
        }
        self.inbox_notifications.apply(patch.inbox_notifications);
        self.email_notifications.apply(patch.email_notifications);
        self.sanitize();
        Ok(())
    }

    pub fn is_section_hidden(&self, s: SidebarSection) -> bool {
        self.hidden_sidebar_sections.contains(&s)
    }
}

/// A short "Browser on OS" label for a session's user agent.
pub fn device_label(user_agent: Option<&str>) -> String {
    let Some(ua) = user_agent.filter(|u| !u.trim().is_empty()) else {
        return "Unknown device".into();
    };
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("OPR/") || ua.contains("Opera") {
        "Opera"
    } else if ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("HeadlessChrome") {
        "Headless Chrome"
    } else if ua.contains("Chrome/") || ua.contains("CriOS/") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else if ua.starts_with("curl/") {
        "curl"
    } else {
        "Browser"
    };
    let os = if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "macOS"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("CrOS") {
        "ChromeOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        ""
    };
    if os.is_empty() {
        browser.into()
    } else {
        format!("{browser} on {os}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_fill_missing_and_unknown_keys() {
        let p = Preferences::from_stored(1, json!({ "theme": "DARK", "bogus": 1, "fontSize": 99 }));
        assert_eq!(p.theme, Theme::Dark);
        assert_eq!(p.font_size, DEFAULT_FONT_SIZE);
        assert!(p.inbox_notifications.assigned);
        assert!(p.shortcuts_enabled);
        assert_eq!(p.email_notifications, InboxNotifications::email_defaults());
        assert_eq!(p.email_frequency, EmailFrequency::Instant);
        let p = Preferences::from_stored(
            1,
            json!({ "emailFrequency": "DAILY", "emailNotifications": { "likes": true } }),
        );
        assert_eq!(p.email_frequency, EmailFrequency::Daily);
        assert!(p.email_notifications.likes && p.email_notifications.assigned);
        assert!(!p.email_notifications.project_updates);
        let p = Preferences::from_stored(1, json!("garbage"));
        assert_eq!(p, Preferences::default());
    }

    #[test]
    fn partial_updates() {
        let mut p = Preferences::default();
        p.apply(PreferencesPatch {
            density: Some(Density::Compact),
            week_start: Some(WeekStart::Monday),
            hidden_sidebar_sections: Some(vec![
                SidebarSection::Favorites,
                SidebarSection::Favorites,
            ]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(p.density, Density::Compact);
        assert_eq!(p.theme, Theme::Light);
        assert_eq!(p.hidden_sidebar_sections, vec![SidebarSection::Favorites]);
        p.apply(PreferencesPatch {
            inbox_notifications: InboxNotificationsPatch {
                likes: Some(false),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        assert!(!p.inbox_notifications.likes && p.inbox_notifications.comments);
        assert!(
            p.apply(PreferencesPatch {
                font_size: Some(13),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            p.apply(PreferencesPatch {
                default_my_tasks_view: Some(TaskView::Overview),
                ..Default::default()
            })
            .is_err()
        );
        p.apply(PreferencesPatch {
            default_layout: Some(None),
            ..Default::default()
        })
        .unwrap();
        assert!(p.default_layout.is_none());
    }

    #[test]
    fn devices() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
        assert_eq!(device_label(Some(mac)), "Chrome on macOS");
        assert_eq!(
            device_label(Some(
                "Mozilla/5.0 (Windows NT 10.0; rv:120.0) Gecko/20100101 Firefox/120.0"
            )),
            "Firefox on Windows"
        );
        assert_eq!(device_label(None), "Unknown device");
    }

    #[test]
    fn tokens_round_trip() {
        for t in TimeFormat::ALL {
            assert_eq!(TimeFormat::parse(t.as_str()), Some(*t));
        }
        assert_eq!(
            serde_json::to_value(TimeFormat::TwentyFourHour).unwrap(),
            json!("TWENTY_FOUR_HOUR")
        );
        assert_eq!(
            serde_json::to_value(LandingPage::MyTasks).unwrap(),
            json!("MY_TASKS")
        );
    }
}
