//! The header block pages put inside `MainHeader` (My Tasks / project / workspace):
//! leading avatar or icon, `h2` title with a chevron menu, a tab list, and
//! optionally the Share button.

use leptos::prelude::*;

use crate::components::ui::{
    Button, ButtonSize, ButtonVariant, Heading, HeadingSize, Icon, IconButton, IconName, IconSize,
    Menu, MenuItem, MenuTrigger, Placement, Separator, Tab, TabList, Tabs, Tooltip, TooltipSize,
};

#[derive(Clone, Debug, PartialEq)]
pub struct PageTab {
    pub value: &'static str,
    pub label: &'static str,
}

impl PageTab {
    pub const fn new(value: &'static str, label: &'static str) -> Self {
        Self { value, label }
    }
}

/// An action of the title's chevron menu.
#[derive(Clone)]
pub struct TitleMenuItem {
    pub label: &'static str,
    pub icon: Option<IconName>,
    pub on_select: Callback<()>,
}

impl TitleMenuItem {
    pub fn new(
        label: &'static str,
        icon: Option<IconName>,
        on_select: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            label,
            icon,
            on_select: Callback::new(move |()| on_select()),
        }
    }
}

#[component]
pub fn PageHeader(
    /// Avatar / project icon on the left.
    #[prop(into)]
    leading: ViewFn,
    #[prop(into)] title: Signal<String>,
    tabs: Vec<PageTab>,
    #[prop(into)] active: Signal<String>,
    #[prop(into)] on_tab: Callback<String>,
    /// Actions of the title's chevron menu (no menu when empty).
    #[prop(optional)]
    title_menu: Vec<TitleMenuItem>,
    #[prop(optional)] share: bool,
    #[prop(into, optional)] on_share: Option<Callback<()>>,
) -> impl IntoView {
    let has_menu = !title_menu.is_empty();
    let title_menu = StoredValue::new(title_menu);
    view! {
        <div class="pl-page-header">
            <div class="pl-flex pl-items-center">{leading.run()}</div>
            <Tabs value=active on_change=on_tab class="pl-page-header__titles">
                <div class="pl-page-header__col">
                    <div class="pl-page-header__title-row">
                        <Heading level=2 size=HeadingSize::Lg>
                            {move || title.get()}
                        </Heading>
                        {has_menu.then(|| view! {
                            <Menu placement=Placement::BottomStart>
                                <MenuTrigger slot>
                                    <IconButton
                                        label="More actions"
                                        variant=ButtonVariant::Ghost
                                        style="margin-left:var(--spacing-1)"
                                    >
                                        <Icon icon=IconName::ChevronDown color="fg.muted" />
                                    </IconButton>
                                </MenuTrigger>
                                {move || {
                                    title_menu
                                        .get_value()
                                        .into_iter()
                                        .map(|item| {
                                            let cb = item.on_select;
                                            view! {
                                                <MenuItem on_select=move || cb.run(())>
                                                    {item.icon.map(|i| view! { <Icon icon=i color="fg.muted" /> })}
                                                    {item.label}
                                                </MenuItem>
                                            }
                                        })
                                        .collect_view()
                                }}
                            </Menu>
                        })}
                    </div>
                    <TabList class="pl-page-header__tabs">
                        {tabs
                            .into_iter()
                            .map(|t| view! { <Tab value=t.value>{t.label}</Tab> })
                            .collect_view()}
                    </TabList>
                </div>
            </Tabs>
            {share
                .then(|| {
                    view! {
                        <div class="pl-flex pl-items-center">
                            <Tooltip
                                content="Share this space with teammates to let them organize your work."
                                size=TooltipSize::Md
                                open_delay=0
                            >
                                <Button
                                    variant=ButtonVariant::Outline
                                    size=ButtonSize::Xs
                                    on:click=move |_| {
                                        if let Some(cb) = on_share {
                                            cb.run(());
                                        }
                                    }
                                >
                                    <Icon icon=IconName::LockAlt size=IconSize::Xs style="margin-top:-1px" />
                                    "Share"
                                </Button>
                            </Tooltip>
                        </div>
                        <div class="pl-flex" style="margin:var(--spacing-4) var(--spacing-3)">
                            <Separator vertical=true />
                        </div>
                    }
                })}
        </div>
    }
}
