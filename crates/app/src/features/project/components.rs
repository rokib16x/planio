//! Project building blocks shared by Home, the workspace overview, the sidebar and the
//! project page: icon box, tiles, list rows, the project menu and the color/icon picker.

use leptos::prelude::*;

use super::{
    commands::{ProjectPatch, copy_project_link, update_project},
    modals::ShareTab,
};
use crate::{
    components::{
        layout::use_modals,
        ui::{
            ButtonVariant, Checkbox, Icon, IconButton, IconName, IconSize, Menu, MenuItem,
            MenuSeparator, MenuSub, MenuTrigger, Palette, Placement, Separator, token,
        },
    },
    features::teammate::TeammateAvatars,
    state::global::GlobalState,
};

/// Rounded colored box with the project's icon (`ProjectIcon`, tiles, list rows).
#[component]
pub fn ProjectIconBox(
    #[prop(into)] project_id: Signal<String>,
    /// CSS size of the box in px.
    #[prop(optional)]
    size: Option<u32>,
    /// `lg` | `3xl` | `md`
    #[prop(optional)]
    icon_size: Option<IconSize>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    // A cover image, when the project has one, fills the box (color/icon otherwise).
    let media = crate::features::media::use_media();
    let cover = move || media.and_then(|m| m.project_cover(&project_id.get()));
    let size = size.unwrap_or(48);
    let radius = if size >= 100 {
        "var(--radii-3xl)"
    } else {
        "var(--radii-lg)"
    };
    view! {
        <div
            class=crate::components::ui::cx(["pl-project-icon-box", &class])
            style=move || {
                format!(
                    "width:{size}px;height:{size}px;border-radius:{radius};background:{}",
                    token(&g.project_color(&project_id.get())),
                )
            }
        >
            {move || match cover() {
                Some(src) => view! {
                    <img
                        class="pl-project-icon-box__image"
                        src=crate::features::media::thumb(&src, if size > 64 { 256 } else { 64 })
                        alt=""
                        style=format!("border-radius:{radius}")
                    />
                }
                .into_any(),
                None => view! { <Icon icon=g.project_icon(&project_id.get()) size=icon_size.unwrap_or(IconSize::Lg) inherit=true /> }.into_any(),
            }}
        </div>
    }
}

/// Star toggle (`FavoriteIconButton`): filled + colored when favorite.
#[component]
pub fn FavoriteStar(
    #[prop(into)] active: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
    /// Color of the filled star (Chakra token); default yellow.
    #[prop(into, optional)]
    color: Option<Signal<String>>,
    #[prop(into, optional)] muted_color: Option<String>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let muted = muted_color.unwrap_or_else(|| "fg.muted".into());
    view! {
        <button
            type="button"
            class=crate::components::ui::cx(["pl-favorite-star", &class])
            aria-label=move || if active.get() { "Remove from favorites" } else { "Add to favorites" }
            aria-pressed=move || active.get().to_string()
            on:click=move |ev| {
                ev.prevent_default();
                ev.stop_propagation();
                on_toggle.run(());
            }
        >
            {move || {
                if active.get() {
                    let c = color.map(|c| c.get()).unwrap_or_else(|| "yellow.400".into());
                    view! { <Icon icon=IconName::StarFilled size=IconSize::Sm color=c /> }.into_any()
                } else {
                    view! { <Icon icon=IconName::StarOutline size=IconSize::Sm color=muted.clone() /> }.into_any()
                }
            }}
        </button>
    }
}

/// Which items the project menu shows (`PopoverProjectMenu` props).
#[derive(Clone, Copy, Default)]
pub struct ProjectMenuOptions {
    pub add_favorite: bool,
    pub edit_project_details: bool,
    pub copy_project_link: bool,
    pub share: bool,
    pub duplicate_project: bool,
    pub archive_project: bool,
    pub delete_project: bool,
}

impl ProjectMenuOptions {
    /// Tiles and list rows (`addFavorite editProjectDetails copyProjectLink share`).
    pub const TILE: Self = Self {
        add_favorite: true,
        edit_project_details: true,
        copy_project_link: true,
        share: true,
        duplicate_project: false,
        archive_project: false,
        delete_project: false,
    };
}

/// The project menu content.
#[component]
pub fn ProjectMenuItems(
    #[prop(into)] project_id: String,
    options: ProjectMenuOptions,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let modals = use_modals();
    let id = StoredValue::new(project_id);
    let is_fav = move || id.with_value(|id| g.is_favorite_project(id));
    view! {
        <SetColorAndIconMenu project_id=id.get_value() />
        <MenuSeparator />
        {options
            .add_favorite
            .then(|| {
                view! {
                    <MenuItem on_select=move || id.with_value(|id| g.toggle_favorite_project(id.clone()))>
                        {move || if is_fav() { "Remove from favorites" } else { "Add to Favorites" }}
                    </MenuItem>
                }
            })}
        {options
            .edit_project_details
            .then(|| {
                view! {
                    <MenuItem on_select=move || modals.project_detail.set(Some(id.get_value()))>
                        "Edit project details"
                    </MenuItem>
                }
            })}
        {options
            .copy_project_link
            .then(|| {
                view! { <MenuItem on_select=move || id.with_value(|id| copy_project_link(id))>"Copy Project Link"</MenuItem> }
            })}
        {options
            .share
            .then(|| {
                view! {
                    <MenuItem on_select=move || modals.share_project.set(Some((id.get_value(), ShareTab::Share)))>
                        "Share"
                    </MenuItem>
                }
            })}
        {options.duplicate_project.then(|| {
            let ui = crate::features::planning::project_actions::use_planning_ui();
            view! { <MenuItem on_select=move || ui.duplicate_project.set(Some(id.get_value()))>"Duplicate Project..."</MenuItem> }
        })}
        {options.archive_project.then(|| view! {
            <MenuItem on_select=move || {
                if id.with_value(|id| g.is_archived(id)) {
                    crate::features::planning::project_actions::unarchive(g, id.get_value());
                } else {
                    crate::features::planning::project_actions::archive(g, id.get_value());
                }
            }>
                {move || if id.with_value(|id| g.is_archived(id)) { "Unarchive Project" } else { "Archive Project" }}
            </MenuItem>
        })}
        {options.delete_project.then(|| {
            let navigate = leptos_router::hooks::use_navigate();
            let location = leptos_router::hooks::use_location();
            view! {
                <MenuItem class="pl-menu-item--alert" on_select=move || {
                    let pid = id.get_value();
                    let here = location.pathname.get_untracked().starts_with(&format!("/projects/{pid}"));
                    let navigate = navigate.clone();
                    crate::features::planning::project_actions::trash(g, pid, move || {
                        if here {
                            navigate("/", Default::default());
                        }
                    });
                }>"Delete Project"</MenuItem>
            }
        })}
    }
}

/// "Set Color & icon" submenu.
#[component]
pub fn SetColorAndIconMenu(#[prop(into)] project_id: String) -> impl IntoView {
    let id = StoredValue::new(project_id);
    view! {
        <MenuSub label="Set Color & icon">
            <ColorAndIconPicker project_id=id.get_value() />
        </MenuSub>
    }
}

/// Color grid + icon grid + "Set for everyone" (the hover card's content).
#[component]
pub fn ColorAndIconPicker(#[prop(into)] project_id: String) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = StoredValue::new(project_id);
    let current = move || id.with_value(|id| g.projects.get(id)).unwrap_or_default();
    view! {
        <div class="pl-color-icon-picker">
            <ColorPicker
                value=Signal::derive(move || current().project_base_color_id)
                on_pick=Callback::new(move |c: String| {
                    id.with_value(|id| {
                        update_project(g, id, ProjectPatch { project_base_color_id: Some(c), ..Default::default() })
                    })
                })
            />
            <Separator />
            <IconPicker
                value=Signal::derive(move || current().project_icon_id)
                base_color_id=Signal::derive(move || current().project_base_color_id)
                on_pick=Callback::new(move |i: String| {
                    id.with_value(|id| {
                        update_project(g, id, ProjectPatch { project_icon_id: Some(i), ..Default::default() })
                    })
                })
            />
            <Separator />
            <div class="pl-color-icon-picker__setting">
                <Checkbox checked=true palette=Palette::Teal size="sm">
                    <span class="pl-text--xs">"Set for everyone"</span>
                </Checkbox>
            </div>
        </div>
    }
}

/// Color picker: the project base colors (check mark on the current one).
#[component]
pub fn ColorPicker(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_pick: Callback<String>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    view! {
        <div class="pl-color-picker" role="listbox" aria-label="Colors">
            <For each=move || g.project_base_colors.all() key=|c| c.id.clone() let:c>
                {
                    let cid = StoredValue::new(c.id.clone());
                    let selected = move || cid.with_value(|cid| value.with(|v| v == cid));
                    view! {
                        <button
                            type="button"
                            class="pl-color-picker__swatch"
                            role="option"
                            aria-selected=move || selected().to_string()
                            aria-label=c.color.name.clone()
                            title=c.color.name.clone()
                            style=format!("background:{}", token(&c.color.color))
                            on:click=move |ev| {
                                ev.stop_propagation();
                                on_pick.run(cid.get_value());
                            }
                        >
                            <Show when=selected>
                                <Icon icon=IconName::Check size=IconSize::Sm color="white" />
                            </Show>
                        </button>
                    }
                }
            </For>
        </div>
    }
}

/// Icon picker: the project icons (current one on the base color, hover light color).
#[component]
pub fn IconPicker(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] base_color_id: Signal<String>,
    #[prop(into)] on_pick: Callback<String>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let light = Signal::derive(move || {
        let base = base_color_id.get();
        let token_base = g.base_color(&base);
        let palette = token_base.split('.').next().unwrap_or("gray").to_owned();
        format!("{palette}.200")
    });
    view! {
        <div
            class="pl-icon-picker"
            role="listbox"
            aria-label="Icons"
            style=move || format!("--icon-picker-hover:{}", token(&light.get()))
        >
            <For each=move || g.project_icons.all() key=|i| i.id.clone() let:i>
                {
                    let iid = StoredValue::new(i.id.clone());
                    let selected = move || iid.with_value(|iid| value.with(|v| v == iid));
                    let icon = IconName::from_key(&i.icon.icon).unwrap_or(IconName::ListUl);
                    view! {
                        <button
                            type="button"
                            class="pl-icon-picker__item"
                            role="option"
                            aria-selected=move || selected().to_string()
                            aria-label=i.icon.name.clone()
                            style=move || {
                                if selected() {
                                    format!("background:{};color:white", token(&g.base_color(&base_color_id.get())))
                                } else {
                                    String::new()
                                }
                            }
                            on:click=move |ev| {
                                ev.stop_propagation();
                                on_pick.run(iid.get_value());
                            }
                        >
                            <Icon icon=icon size=IconSize::Lg inherit=true />
                        </button>
                    }
                }
            </For>
        </div>
    }
}

/// The "…"/menu trigger + project menu used on tiles and rows.
#[component]
fn ProjectMenuButton(
    #[prop(into)] project_id: String,
    #[prop(optional)] on_tile: bool,
    open: RwSignal<bool>,
) -> impl IntoView {
    let id = StoredValue::new(project_id);
    view! {
        <span
            class="pl-project-menu-button"
            on:click=|ev| {
                ev.prevent_default();
                ev.stop_propagation();
            }
        >
            <Menu placement=Placement::BottomStart open=open>
                <MenuTrigger slot>
                    <IconButton
                        label="menu button"
                        variant=ButtonVariant::Ghost
                        light=on_tile
                        class=if on_tile { "pl-project-tile__menu" } else { "" }
                    >
                        <Icon icon=IconName::Menu size=IconSize::Xs color=if on_tile { "white" } else { "fg" } />
                    </IconButton>
                </MenuTrigger>
                <ProjectMenuItems project_id=id.get_value() options=ProjectMenuOptions::TILE />
            </Menu>
        </span>
    }
}

/// Project tile: 120px colored tile with favorite star and menu (shown on
/// hover), member avatars, and the name below. Opens the project's list.
#[component]
pub fn ProjectTileItem(
    #[prop(into)] project_id: String,
    #[prop(into, optional)] label: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = StoredValue::new(project_id);
    let menu_open = RwSignal::new(false);
    let name = move || {
        id.with_value(|id| g.projects.with(id, |p| p.map(|p| p.name.clone())))
            .unwrap_or_default()
    };
    let fav = Signal::derive(move || id.with_value(|id| g.is_favorite_project(id)));
    let teammate_ids = Signal::derive(move || id.with_value(|id| g.project_teammate_ids(id)));
    view! {
        <Show when=move || id.with_value(|id| g.projects.contains(id))>
            <a
                href=move || id.with_value(|id| format!("/projects/{id}/list"))
                class="pl-project-tile pl-link"
                aria-label=if label.is_empty() { "project tile item".to_owned() } else { label.clone() }
                data-focused=move || menu_open.get().then_some("")
            >
                <div class="pl-project-tile__box" style=move || format!("background:{}", token(&id.with_value(|id| g.project_color(id))))>
                    <div class="pl-project-tile__fav pl-project-tile__fade">
                        <FavoriteStar
                            active=fav
                            on_toggle=Callback::new(move |_| id.with_value(|id| g.toggle_favorite_project(id.clone())))
                            color=Signal::derive(|| "white".to_owned())
                            muted_color="white"
                            class="pl-clickable-light"
                        />
                    </div>
                    <div class="pl-project-tile__menu-wrap pl-project-tile__fade">
                        <ProjectMenuButton project_id=id.get_value() on_tile=true open=menu_open />
                    </div>
                    {move || {
                        crate::features::media::use_media()
                            .and_then(|m| id.with_value(|id| m.project_cover(id)))
                            .map(|src| view! {
                                <img class="pl-project-icon-box__image" src=crate::features::media::thumb(&src, 256) alt="" />
                            })
                    }}
                    <div class="pl-project-tile__icon">
                        {move || view! { <Icon icon=id.with_value(|id| g.project_icon(id)) size=IconSize::Xl3 color="white" /> }}
                    </div>
                    <div class="pl-project-tile__avatars pl-project-tile__fade">
                        <TeammateAvatars teammate_ids=teammate_ids max=2 overlap=true />
                    </div>
                </div>
                <p class="pl-project-tile__name">{name}</p>
            </a>
        </Show>
    }
}

/// "New Project" tile: dashed "+" tile ("New Project").
#[component]
pub fn ProjectTileItemNew() -> impl IntoView {
    let modals = use_modals();
    view! {
        <button type="button" class="pl-project-tile pl-project-tile--new" on:click=move |_| modals.create_project.set(true)>
            <div class="pl-project-tile__box pl-project-tile__box--new">
                <div class="pl-project-tile__icon">
                    <Icon icon=IconName::Plus size=IconSize::Xl3 />
                </div>
            </div>
            <p class="pl-project-tile__name">"New Project"</p>
        </button>
    }
}

/// Project row: icon box, name + favorite star, member avatars and the menu.
#[component]
pub fn ProjectListItem(
    #[prop(into)] project_id: String,
    #[prop(into, optional)] label: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let id = StoredValue::new(project_id);
    let menu_open = RwSignal::new(false);
    let name = move || {
        id.with_value(|id| g.projects.with(id, |p| p.map(|p| p.name.clone())))
            .unwrap_or_default()
    };
    let fav = Signal::derive(move || id.with_value(|id| g.is_favorite_project(id)));
    let teammate_ids = Signal::derive(move || id.with_value(|id| g.project_teammate_ids(id)));
    view! {
        <Show when=move || id.with_value(|id| g.projects.contains(id))>
            <a
                href=move || id.with_value(|id| format!("/projects/{id}/list"))
                class="pl-project-row pl-link pl-clickable"
                aria-label=if label.is_empty() { "project list item".to_owned() } else { label.clone() }
            >
                <ProjectIconBox project_id=id.get_value() size=48 icon_size=IconSize::Md />
                <div class="pl-project-row__main">
                    <span class="pl-text pl-text--sm">{name}</span>
                    <FavoriteStar
                        active=fav
                        on_toggle=Callback::new(move |_| id.with_value(|id| g.toggle_favorite_project(id.clone())))
                        class="pl-clickable-light"
                    />
                </div>
                <div class="pl-flex pl-items-center">
                    <TeammateAvatars teammate_ids=teammate_ids max=2 />
                    <span style="margin-left:var(--spacing-2)">
                        <ProjectMenuButton project_id=id.get_value() open=menu_open />
                    </span>
                </div>
            </a>
        </Show>
    }
}

/// "New Project" row with a dashed box.
#[component]
pub fn ProjectListItemNew() -> impl IntoView {
    let modals = use_modals();
    view! {
        <button type="button" class="pl-project-row pl-clickable" on:click=move |_| modals.create_project.set(true)>
            <span class="pl-new-box">
                <Icon icon=IconName::Plus size=IconSize::Md />
            </span>
            <div class="pl-project-row__main">
                <span class="pl-text pl-text--sm pl-clickable-light">"New Project"</span>
            </div>
        </button>
    }
}

/// Tiles or list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectListStatus {
    Tiles,
    List,
}

/// The "table" icon menu that switches tiles/list.
#[component]
pub fn ProjectListMenu(status: RwSignal<ProjectListStatus>) -> impl IntoView {
    let item = move |s: ProjectListStatus, label: &'static str| {
        view! {
            <MenuItem on_select=move || status.set(s) class="pl-menu-item--radio">
                <span class="pl-flex-1">{label}</span>
                <Show when=move || status.get() == s>
                    <Icon icon=IconName::Check size=IconSize::Sm />
                </Show>
            </MenuItem>
        }
    };
    view! {
        <Menu placement=Placement::BottomStart>
            <MenuTrigger slot>
                <IconButton label="list icon" variant=ButtonVariant::Ghost>
                    <Icon icon=IconName::Table color="fg.muted" size=IconSize::Sm />
                </IconButton>
            </MenuTrigger>
            {item(ProjectListStatus::Tiles, "View as tiles")}
            {item(ProjectListStatus::List, "View as list")}
        </Menu>
    }
}
