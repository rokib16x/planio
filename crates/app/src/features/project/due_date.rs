//! Date picker with input for project due dates: a ghost button with the
//! calendar icon and the date ("No due date"), a calendar popover to pick one and an
//! ✕ (on hover) to clear it.

use leptos::prelude::*;

use super::commands::{ProjectPatch, update_project};
use crate::{
    components::ui::{
        Button, ButtonSize, ButtonVariant, DatePicker, Icon, IconName, IconSize, Placement,
        Popover, PopoverBody, PopoverTrigger,
        dates::{end_of_day_utc, format_due_date, parse_local, tz_offset},
        popover::use_popover,
    },
    state::global::GlobalState,
};

#[component]
pub fn ProjectDueDate(
    #[prop(into)] project_id: Signal<String>,
    /// Larger icon (the overview timeline).
    #[prop(optional)]
    timeline: bool,
) -> impl IntoView {
    let g = expect_context::<GlobalState>();
    let due = Signal::derive(move || {
        g.projects
            .with(&project_id.get(), |p| p.and_then(|p| p.due_date.clone()))
            .filter(|d| !d.is_empty())
    });
    let label = move || {
        due.get()
            .map(|d| format_due_date(&d, tz_offset()))
            .unwrap_or_else(|| "No due date".into())
    };
    let picked = Signal::derive(move || {
        due.get()
            .and_then(|d| parse_local(&d, tz_offset()))
            .map(|t| t.date_naive())
    });
    let set = move |d: Option<String>| {
        update_project(
            g,
            &project_id.get_untracked(),
            ProjectPatch {
                due_date: Some(d),
                ..Default::default()
            },
        );
    };
    view! {
        <div class=if timeline { "pl-due-date-button pl-due-date-button--timeline" } else { "pl-due-date-button" }>
            <Popover placement=Placement::BottomStart auto_width=true>
                <PopoverTrigger slot>
                    <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm class="pl-due-date-button__trigger">
                        <span
                            class="pl-flex"
                            style=move || if due.get().is_some() { "color:var(--fg)" } else { "color:var(--fg-muted)" }
                        >
                            <Icon icon=IconName::CalendarAlt size=if timeline { IconSize::Xl } else { IconSize::Md } inherit=true />
                        </span>
                        <span
                            class="pl-text pl-text--sm"
                            style=move || if due.get().is_some() { "color:var(--fg)" } else { "color:var(--fg-muted)" }
                        >
                            {label}
                        </span>
                        <Show when=move || due.get().is_some()>
                            <span
                                class="pl-due-date-button__clear pl-clickable-light"
                                role="button"
                                aria-label="Remove due date"
                                on:click=move |ev| {
                                    ev.stop_propagation();
                                    set(None);
                                }
                            >
                                <Icon icon=IconName::X size=IconSize::Sm color="fg.muted" />
                            </span>
                        </Show>
                    </Button>
                </PopoverTrigger>
                {move || {
                    let pop = use_popover();
                    view! {
                        <PopoverBody>
                            <DatePicker
                                value=picked
                                on_change=Callback::new(move |d: Option<chrono::NaiveDate>| {
                                    set(d.map(|d| end_of_day_utc(d, tz_offset())));
                                    if let Some(p) = pop {
                                        p.open.set(false);
                                    }
                                })
                            />
                            <div class="pl-flex pl-justify-end" style="margin-top:var(--spacing-2)">
                                <Button
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Xs
                                    on:click=move |_| {
                                        set(None);
                                        if let Some(p) = pop {
                                            p.open.set(false);
                                        }
                                    }
                                >
                                    "Clear"
                                </Button>
                            </div>
                        </PopoverBody>
                    }
                }}
            </Popover>
        </div>
    }
}
