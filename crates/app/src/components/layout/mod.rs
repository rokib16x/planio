//! The app shell:
//! sidebar navigation, main header, global modals and the authenticated layout route.

pub mod app_layout;
pub mod main_header;
pub mod modals;
pub mod navigation;
pub mod page_header;

pub use app_layout::AppLayout;
pub use main_header::MainHeader;
pub use modals::{Modals, ModalsState, provide_modals, use_modals};
pub use navigation::{NavState, Navigation, provide_nav, use_nav};
pub use page_header::{PageHeader, PageTab, TitleMenuItem};
