//! Teammate UI (`features/teammate`): avatars with the profile hover card, avatar groups.

use leptos::prelude::*;

use crate::{
    components::ui::{
        Avatar, AvatarSize, Button, ButtonSize, ButtonVariant, Icon, IconName, IconSize, Separator,
        hover_card::{HoverCard, HoverCardTrigger},
    },
    state::global::{GlobalState, Person},
};

/// Profile card: photo (or teal block), name, email and "Send message".
#[component]
pub fn PopoverProfile(#[prop(into)] person: Signal<Person>, children: Children) -> impl IntoView {
    view! {
        <HoverCard content_class="pl-profile-card">
            <HoverCardTrigger slot>{children()}</HoverCardTrigger>
            <div class="pl-profile-card__photo">
                {move || {
                    let src = person.with(|p| p.image.clone());
                    (!src.is_empty()).then(|| view! { <img src=src alt="" /> })
                }}
                <p class="pl-profile-card__name">{move || person.with(|p| p.name.clone())}</p>
            </div>
            <div class="pl-profile-card__row">
                <Icon icon=IconName::MailOutline size=IconSize::Sm />
                <span class="pl-text pl-text--xs pl-truncate">{move || person.with(|p| p.email.clone())}</span>
            </div>
            <Separator />
            <div class="pl-profile-card__row">
                <Button variant=ButtonVariant::Outline size=ButtonSize::Xs>
                    <Icon icon=IconName::MessageRoundedDots size=IconSize::Sm />
                    "Send message"
                </Button>
            </div>
        </HoverCard>
    }
}

/// A teammate's avatar (initials or photo), with the profile card on
/// hover unless `show_profile=false`. An empty id renders the anonymous avatar, or
/// `fallback` text (e.g. `+3`).
#[component]
pub fn TeammateAvatar(
    #[prop(into)] teammate_id: Signal<String>,
    #[prop(optional)] size: AvatarSize,
    #[prop(optional)] show_profile: Option<bool>,
    #[prop(into, optional)] fallback: Option<String>,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let person = Signal::derive(move || g.person(&teammate_id.get()).unwrap_or_default());
    let name = Signal::derive(move || person.with(|p| p.name.clone()));
    let image = Signal::derive(move || person.with(|p| p.image.clone()));
    if let Some(text) = fallback {
        let size_class = match size {
            AvatarSize::Xs2 => "pl-avatar--2xs",
            AvatarSize::Xs => "pl-avatar--xs",
            AvatarSize::Sm => "pl-avatar--sm",
            AvatarSize::Md => "pl-avatar--md",
            AvatarSize::Lg => "pl-avatar--lg",
            AvatarSize::Xl => "pl-avatar--xl",
            AvatarSize::Xl2 => "pl-avatar--2xl",
        };
        return view! {
            <span class=format!("pl-avatar {size_class} pl-palette-teal pl-avatar--count {class}")>
                <span class="pl-avatar__fallback">{text}</span>
            </span>
        }
        .into_any();
    }
    let class = StoredValue::new(class);
    let inner = move || {
        if teammate_id.with(String::is_empty) {
            view! { <Avatar size=size class=class.get_value() /> }.into_any()
        } else if show_profile.unwrap_or(true) {
            view! {
                <PopoverProfile person=person>
                    <Avatar name=name src=image size=size class=class.get_value() />
                </PopoverProfile>
            }
            .into_any()
        } else {
            view! { <Avatar name=name src=image size=size class=class.get_value() /> }.into_any()
        }
    };
    view! { {inner} }.into_any()
}

/// Chakra `AvatarGroup`: overlapping avatars (`spaceX={-1}`) or spaced (`gap`).
#[component]
pub fn AvatarGroup(
    /// Overlap the avatars (`-1` spacing, as in page headers).
    #[prop(optional)]
    overlap: bool,
    #[prop(into, optional)] class: String,
    children: Children,
) -> impl IntoView {
    view! {
        <div class=crate::components::ui::cx([
            "pl-avatar-group",
            if overlap { "pl-avatar-group--overlap" } else { "" },
            &class,
        ])>{children()}</div>
    }
}

/// Up to `max` member avatars plus a `+N` avatar (project tiles/rows).
#[component]
pub fn TeammateAvatars(
    #[prop(into)] teammate_ids: Signal<Vec<String>>,
    max: usize,
    #[prop(optional)] overlap: bool,
) -> impl IntoView {
    view! {
        <AvatarGroup overlap=overlap>
            {move || {
                let ids = teammate_ids.get();
                let n = ids.len();
                let mut views = ids
                    .into_iter()
                    .take(max)
                    .map(|id| view! { <TeammateAvatar teammate_id=id size=AvatarSize::Xs /> }.into_any())
                    .collect::<Vec<_>>();
                if n > max {
                    views.push(
                        view! { <TeammateAvatar teammate_id=String::new() size=AvatarSize::Xs fallback=format!("+{}", n - max) /> }
                            .into_any(),
                    );
                }
                views
            }}
        </AvatarGroup>
    }
}

/// Teammates matching `query` by name or email (workspace members first).
pub fn search_people(g: GlobalState, query: &str, exclude: &[String]) -> Vec<Person> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Person> = Vec::new();
    let mut push = |p: Person| {
        if !exclude.contains(&p.id) && !out.iter().any(|o| o.id == p.id) {
            out.push(p);
        }
    };
    for t in g.teammates.all() {
        push(Person::from(&t));
    }
    for p in g.projects.all() {
        for pt in p.project_teammates {
            if let Some(t) = pt.teammate {
                push(t);
            }
        }
    }
    out.retain(|p| {
        q.is_empty() || p.name.to_lowercase().contains(&q) || p.email.to_lowercase().contains(&q)
    });
    out.truncate(10);
    out
}

/// An input with a dropdown of matching teammates (`InviteProjectTeammateMenu`,
/// `AssignProjectOwnerMenu`): ArrowUp/ArrowDown move, Enter picks, Escape closes.
#[component]
pub fn TeammatePicker(
    query: RwSignal<String>,
    #[prop(into)] on_select: Callback<Person>,
    #[prop(into, optional)] exclude: Signal<Vec<String>>,
    #[prop(into, optional)] placeholder: String,
    /// Borderless input (inside a chip box or a button).
    #[prop(optional)]
    unstyled: bool,
    #[prop(optional)] autofocus: bool,
    #[prop(into, optional)] on_escape: Option<Callback<()>>,
    #[prop(into, optional)] on_blur: Option<Callback<()>>,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let open = RwSignal::new(false);
    let active = RwSignal::new(0usize);
    let results = Memo::new(move |_| {
        let q = query.get();
        if q.trim().is_empty() {
            return Vec::new();
        }
        search_people(g, &q, &exclude.get())
    });
    let pick = move |p: Person| {
        on_select.run(p);
        query.set(String::new());
        open.set(false);
    };
    let input_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if autofocus && let Some(el) = input_ref.get() {
            let _ = el.focus();
        }
    });
    view! {
        <div class="pl-teammate-picker">
            <input
                node_ref=input_ref
                class=if unstyled {
                    "pl-teammate-picker__input pl-teammate-picker__input--unstyled"
                } else {
                    "pl-input pl-input--md pl-teammate-picker__input"
                }
                placeholder=placeholder
                prop:value=move || query.get()
                on:click=|ev| ev.stop_propagation()
                on:input=move |ev| {
                    query.set(event_target_value(&ev));
                    active.set(0);
                    open.set(true);
                }
                on:keydown=move |ev| {
                    let n = results.with_untracked(Vec::len);
                    match ev.key().as_str() {
                        "ArrowDown" if n > 0 => {
                            ev.prevent_default();
                            active.update(|a| *a = (*a + 1) % n);
                        }
                        "ArrowUp" if n > 0 => {
                            ev.prevent_default();
                            active.update(|a| *a = (*a + n - 1) % n);
                        }
                        "Enter" => {
                            ev.prevent_default();
                            if let Some(p) = results.with_untracked(|r| r.get(active.get_untracked()).cloned()) {
                                pick(p);
                            }
                        }
                        "Escape" => {
                            ev.stop_propagation();
                            open.set(false);
                            if let Some(cb) = on_escape {
                                cb.run(());
                            }
                        }
                        _ => {}
                    }
                }
                on:blur=move |_| {
                    // Let a click on a result land first.
                    set_timeout(
                        move || {
                            if open.try_set(false).is_some() {
                                return;
                            }
                            if let Some(cb) = on_blur {
                                cb.run(());
                            }
                        },
                        std::time::Duration::from_millis(150),
                    );
                }
            />
            <Show when=move || open.get() && !query.with(|q| q.trim().is_empty())>
                <div class="pl-teammate-picker__menu" role="listbox">
                    {move || {
                        let rs = results.get();
                        if rs.is_empty() {
                            return view! { <div class="pl-teammate-picker__empty">"No matches"</div> }.into_any();
                        }
                        rs.into_iter()
                            .enumerate()
                            .map(|(i, p)| {
                                let pc = p.clone();
                                view! {
                                    <div
                                        class="pl-teammate-picker__item"
                                        role="option"
                                        data-active=move || (active.get() == i).then_some("")
                                        on:pointermove=move |_| active.set(i)
                                        on:mousedown=move |ev| {
                                            ev.prevent_default();
                                            pick(pc.clone());
                                        }
                                    >
                                        <Avatar name=p.name.clone() src=p.image.clone() size=AvatarSize::Xs />
                                        <span class="pl-text pl-text--sm">{p.name.clone()}</span>
                                        <span class="pl-text pl-text--xs pl-truncate pl-teammate-picker__email">
                                            {p.email.clone()}
                                        </span>
                                    </div>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }}
                </div>
            </Show>
        </div>
    }
}
