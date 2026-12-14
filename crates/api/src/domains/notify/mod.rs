//! Notifications (`planio_core::repo::notify`, migration `0011_notifications.sql`):
//!
//! - [`inbox`]: `notifications`, `notificationUnreadCount`,
//!   `markNotificationsRead`, `archiveNotifications`, mutes and the live
//!   `notificationEvents` subscription;
//! - [`reminders`]: "Remind me" (`myTaskReminders`, `createTaskReminder`,
//!   `deleteTaskReminder`) and the task change history (`taskHistory`,
//!   `taskHistoryChanged`);
//! - [`actor`]: runs every operation as its viewer so the database triggers
//!   know who made a change;
//! - [`live`]: turns the database's `pg_notify` announcements into bus events;
//! - [`jobs`]: the scheduler (due alerts, reminders, emails) and [`mail`]: SMTP
//!   delivery with a dev-mode logger.

use async_graphql::{MergedObject, MergedSubscription};

pub mod actor;
pub mod inbox;
pub mod jobs;
pub mod live;
pub mod mail;
pub mod objects;
pub mod reminders;

#[derive(MergedObject, Default)]
pub struct NotifyQuery(inbox::NotifyInboxQuery, reminders::RemindersQuery);

#[derive(MergedObject, Default)]
pub struct NotifyMutation(inbox::NotifyInboxMutation, reminders::RemindersMutation);

#[derive(MergedSubscription, Default)]
pub struct NotifySubscription(
    inbox::NotifyInboxSubscription,
    reminders::RemindersSubscription,
);
