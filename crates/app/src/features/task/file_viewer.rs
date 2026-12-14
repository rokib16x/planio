//! File viewer for task views (the Files view): the same full-screen viewer
//! as the task detail's ([`crate::features::file_viewer`]: zoom/rotate/pan for
//! images, PDF pages, download, open in new tab, copy link, feedback, delete,
//! keyboard navigation), plus the string-kind helpers this module used to have.

use leptos::prelude::*;

pub use crate::features::file_viewer::FileViewer;
use crate::{components::ui::IconName, state::entities::EntityState};

/// The file's type code (IMAGE / PDF / TEXT), from its file type or extension.
pub fn file_kind(es: &EntityState, file_type_id: &str, src: &str) -> &'static str {
    let code = es
        .file_types
        .with(file_type_id, |f| f.map(|f| f.name.to_uppercase()))
        .unwrap_or_default();
    if code.contains("IMAGE") {
        return "IMAGE";
    }
    if code.contains("PDF") {
        return "PDF";
    }
    if code.contains("TEXT") {
        return "TEXT";
    }
    match crate::features::file_viewer::kind_from_name(src) {
        crate::features::file_viewer::FileKind::Image => "IMAGE",
        crate::features::file_viewer::FileKind::Pdf => "PDF",
        crate::features::file_viewer::FileKind::Text => "TEXT",
    }
}

pub fn file_icon(kind: &str) -> IconName {
    match kind {
        "IMAGE" => IconName::ImageAlt,
        "PDF" => IconName::OutlineFilePdf,
        _ => IconName::OutlineFileText,
    }
}

/// The viewer for `viewer`'s files and links.
#[component]
pub fn FileViewerModal(viewer: FileViewer) -> impl IntoView {
    view! { <crate::features::file_viewer::FileViewerModal viewer=viewer /> }
}
