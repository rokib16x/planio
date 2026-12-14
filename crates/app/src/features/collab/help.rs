//! The sidebar footer's "Help" menu: a getting-started
//! guide, the keyboard shortcuts and links to the documentation.

use leptos::prelude::*;

use crate::components::ui::{
    Dialog, DialogBody, DialogCloseButton, DialogHeader, DialogTitle, Icon, IconName, Menu,
    MenuItem, MenuSeparator, MenuTrigger, Placement,
};

const DOCS: &str = "https://github.com/rokib16x/planio#readme";
const ISSUES: &str = "https://github.com/rokib16x/planio/issues";

/// Editor and list shortcuts (`Mod` is ⌘ on macOS, Ctrl elsewhere).
const SHORTCUTS: [(&str, &str); 14] = [
    ("Search: move / open / close", "↑ ↓ · Enter · Esc"),
    ("Mention someone in a description, comment or message", "@"),
    ("Bold / italic / underline", "Mod+B · Mod+I · Mod+U"),
    ("Strikethrough", "Shift+Mod+S"),
    ("Bulleted / numbered list", "Shift+Mod+8 · Shift+Mod+7"),
    ("Indent / outdent a list item", "Mod+] · Mod+["),
    ("Line break", "Mod+Enter"),
    ("Horizontal rule", "Mod+_"),
    ("Undo / redo", "Mod+Z · Shift+Mod+Z"),
    ("Save a task name or section name", "Enter"),
    ("Cancel editing", "Esc"),
    ("Close the task detail or a dialog", "Esc"),
    ("Pick in a menu", "↑ ↓ · Enter"),
    ("Toggle the sidebar", "the ☰ button"),
];

fn open_url(url: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(w) = web_sys::window() {
        let _ = w.open_with_url_and_target(url, "_blank");
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = url;
}

/// The footer item and its menu.
#[component]
pub fn HelpMenu() -> impl IntoView {
    let guide = RwSignal::new(false);
    let keys = RwSignal::new(false);
    view! {
        <Menu placement=Placement::TopStart>
            <MenuTrigger slot>
                <button type="button" class="pl-nav__footer-item" aria-label="Help">
                    <Icon icon=IconName::Help />
                    <span class="pl-nav__label">"Help"</span>
                </button>
            </MenuTrigger>
            <MenuItem on_select=move || guide.set(true)>"Getting started"</MenuItem>
            <MenuItem on_select=move || keys.set(true)>"Keyboard shortcuts"</MenuItem>
            <MenuSeparator />
            <MenuItem on_select=move || open_url(DOCS)>"Documentation"</MenuItem>
            <MenuItem on_select=move || open_url(ISSUES)>"Report a problem"</MenuItem>
        </Menu>
        <Dialog open=guide size="md">
            <DialogHeader><DialogTitle>"Getting started with Planio"</DialogTitle></DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <ol class="pl-collab-guide">
                    <li><strong>"My Tasks"</strong>" holds everything assigned to you. Add tasks, set due dates, and drag them between sections."</li>
                    <li><strong>"Projects"</strong>" (the + next to the workspace name) organize shared work as a list, board, calendar or files."</li>
                    <li><strong>"Invite teammates"</strong>" from the + menu at the top: copy the invite link and send it. Admins manage roles in Settings → Workspace."</li>
                    <crate::features::onboarding::BundleGate bundle=planio_core::models::features::Bundle::Team>
                        <li><strong>"Portfolios"</strong>" follow several projects at once; "<strong>"Goals"</strong>" tie the work to outcomes."</li>
                        <li><strong>"Messages"</strong>" (on the workspace page) are for announcements to everyone; type @ to mention someone."</li>
                    </crate::features::onboarding::BundleGate>
                    <li><strong>"Features"</strong>": turn timelines, docs, custom fields, automation and more on or off in Settings → Features."</li>
                    <li><strong>"Advanced search"</strong>" filters tasks by anything; save a search to keep it in the sidebar."</li>
                    <li><strong>"Inbox"</strong>" collects activity on your work; archive what you've handled."</li>
                </ol>
            </DialogBody>
        </Dialog>
        <Dialog open=keys size="md">
            <DialogHeader><DialogTitle>"Keyboard shortcuts"</DialogTitle></DialogHeader>
            <DialogCloseButton />
            <DialogBody>
                <table class="pl-collab-keys">
                    <tbody>
                        {SHORTCUTS
                            .into_iter()
                            .map(|(what, keys)| view! { <tr><td>{what}</td><td><kbd>{keys}</kbd></td></tr> })
                            .collect_view()}
                    </tbody>
                </table>
                <p class="pl-text pl-text--xs pl-collab-muted">"Mod is ⌘ on macOS and Ctrl elsewhere."</p>
            </DialogBody>
        </Dialog>
    }
}
