//! Projects: commands, tiles and
//! rows, the project menu, color/icon pickers, the page header, the Overview tab
//! and the project dialogs (details, share, create).

pub mod commands;
pub mod components;
pub mod due_date;
pub mod graphql;
pub mod header;
pub mod modals;
pub mod overview;

pub use components::{
    ProjectIconBox, ProjectListItem, ProjectListItemNew, ProjectListMenu, ProjectListStatus,
    ProjectMenuItems, ProjectMenuOptions, ProjectTileItem, ProjectTileItemNew,
};
pub use header::ProjectHeader;
pub use modals::{CreateProjectModal, ProjectDetailModal, ShareProjectModal, ShareTab};
pub use overview::ProjectOverview;
