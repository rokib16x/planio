//! UI primitives styled after Chakra UI v3.
//!
//! Styling lives in `style/main.css` (`.pl-*` classes); components here only pick
//! classes and wire behavior. Chakra token strings
//! (`"gray.500"`, `"fg.muted"`, `"teal.solid"`, `"primary"`) can be turned into CSS
//! with [`token`]; spacing scale values (`"4"`, `"2.5"`) with [`space`].

pub mod accordion;
pub mod avatar;
pub mod badge;
pub mod button;
pub mod checkbox;
pub mod color_box;
pub mod date_picker;
pub mod dates;
pub mod description_field;
pub mod dialog;
pub mod drawer;
pub mod hover_card;
pub mod icon;
pub mod icon_data;
pub mod input;
pub mod layout;
pub mod link;
pub mod logo;
pub mod menu;
pub mod overlay;
pub mod page_loader;
pub mod popover;
pub mod separator;
pub mod skeleton;
pub mod spinner;
pub mod switch;
pub mod tabs;
pub mod toast;
pub mod tooltip;

pub use accordion::{AccordionItem, AccordionTrigger};
pub use avatar::{Avatar, AvatarSize};
pub use badge::Badge;
pub use button::{Button, ButtonSize, ButtonVariant, IconButton, Palette};
pub use checkbox::Checkbox;
pub use color_box::{ColorBox, ColorBoxSize};
pub use date_picker::{DatePicker, DatePickerPopover};
pub use dialog::{Dialog, DialogBody, DialogCloseButton, DialogFooter, DialogHeader, DialogTitle};
pub use drawer::{Drawer, DrawerBody, DrawerFooter, DrawerHeader};
pub use icon::{Icon, IconSize};
pub use icon_data::IconName;
pub use input::{Field, Input, InputSize, InputWithIcon, Textarea};
pub use layout::{Flex, Heading, HeadingSize, Stack, Text, TextSize};
pub use link::Link;
pub use logo::Logo;
pub use menu::{Menu, MenuGroupLabel, MenuItem, MenuSeparator, MenuSub, MenuTrigger};
pub use overlay::Placement;
pub use page_loader::PageLoader;
pub use popover::{
    Popover, PopoverBody, PopoverFooter, PopoverHeader, PopoverSize, PopoverTrigger,
};
pub use separator::Separator;
pub use skeleton::Skeleton;
pub use spinner::{Spinner, SpinnerSize};
pub use switch::Switch;
pub use tabs::{Tab, TabList, TabPanel, Tabs};
pub use toast::{
    ActionToasts, ToastAction, ToastKind, Toaster, Toasts, provide_action_toasts, provide_toasts,
    use_toasts,
};
pub use tooltip::{Tooltip, TooltipSize};

/// Chakra color token → CSS value.
///
/// `"gray.500"` → `var(--colors-gray-500)`, `"fg.muted"` → `var(--fg-muted)`,
/// `"teal.solid"` → `var(--teal-solid)`, `"primary"` → `var(--primary)`;
/// anything else (`#fff`, `white`, `rgb(..)`) is returned unchanged.
pub fn token(t: &str) -> String {
    const SEMANTIC_ROOTS: [&str; 7] = [
        "bg",
        "fg",
        "border",
        "primary",
        "alert",
        "navigation",
        "help",
    ];
    if t.starts_with('#') || t.starts_with("rgb") || t.starts_with("var(") || t.starts_with("hsl") {
        return t.to_owned();
    }
    match t.split_once('.') {
        None if SEMANTIC_ROOTS.contains(&t) => format!("var(--{t})"),
        None => t.to_owned(),
        Some((root, rest)) => {
            let rest = rest.replace('.', "-");
            if SEMANTIC_ROOTS.contains(&root) {
                format!("var(--{root}-{rest})")
            } else if rest.chars().all(|c| c.is_ascii_digit()) {
                let root = match root {
                    "whiteAlpha" => "white-alpha",
                    "blackAlpha" => "black-alpha",
                    r => r,
                };
                format!("var(--colors-{root}-{rest})")
            } else {
                // palette semantic token: teal.solid, gray.fg, teal.focusRing
                let rest = rest.replace("focusRing", "focus-ring");
                format!("var(--{root}-{rest})")
            }
        }
    }
}

/// Chakra spacing token (`"4"`, `"2.5"`, `"72px"`) → CSS length.
pub fn space(t: &str) -> String {
    if t.is_empty() {
        return "0".into();
    }
    if t.chars().all(|c| c.is_ascii_digit() || c == '.') {
        if t == "0" {
            return "0".into();
        }
        format!("var(--spacing-{})", t.replace('.', "-"))
    } else {
        t.to_owned()
    }
}

/// Joins class names, skipping empty ones.
pub fn cx<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for p in parts {
        if !p.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        assert_eq!(token("gray.500"), "var(--colors-gray-500)");
        assert_eq!(token("fg.muted"), "var(--fg-muted)");
        assert_eq!(token("teal.solid"), "var(--teal-solid)");
        assert_eq!(token("primary"), "var(--primary)");
        assert_eq!(
            token("navigation.hover.dark"),
            "var(--navigation-hover-dark)"
        );
        assert_eq!(token("white"), "white");
        assert_eq!(token("#abc"), "#abc");
        assert_eq!(space("2.5"), "var(--spacing-2-5)");
        assert_eq!(space("72px"), "72px");
    }
}
