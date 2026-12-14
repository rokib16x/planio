//! `components/ui/drawer`: side panel (the task detail uses one). Placement end by
//! default; `backdrop=false` keeps the page interactive (as the task drawer does).

use leptos::{html, portal::Portal, prelude::*};

use super::dialog::{DialogCtx, use_modal};

#[component]
pub fn Drawer(
    open: RwSignal<bool>,
    /// "xs" | "sm" | "md" (default) | "lg" | "xl" | "full"
    #[prop(into, optional)]
    size: Option<&'static str>,
    /// Slide in from the start (left) edge instead of the end.
    #[prop(optional)]
    start: bool,
    #[prop(optional)] backdrop: bool,
    #[prop(into, optional)] class: String,
    #[prop(into, optional)] style: String,
    children: ChildrenFn,
) -> impl IntoView {
    let content_ref = NodeRef::<html::Div>::new();
    use_modal(open, true, content_ref);
    let size_class = match size {
        Some("xs") => "pl-drawer--xs",
        Some("sm") => "pl-drawer--sm",
        Some("lg") => "pl-drawer--lg",
        Some("xl") => "pl-drawer--xl",
        Some("full") => "pl-drawer--full",
        _ => "pl-drawer--md",
    };
    let children = StoredValue::new(children);
    let class = StoredValue::new(class);
    let style = StoredValue::new(style);
    view! {
        <Show when=move || open.get()>
            {
                view! {
                    <Portal>
                        {backdrop
                            .then(|| {
                                view! {
                                    <div class="pl-dialog-backdrop" on:click=move |_| open.set(false)></div>
                                }
                            })}
                        <div class=super::cx([
                            "pl-drawer-positioner",
                            if start { "pl-drawer-positioner--start" } else { "" },
                        ])>
                            <div
                                node_ref=content_ref
                                class=super::cx(["pl-drawer", size_class, &class.get_value()])
                                style=style.get_value()
                                role="dialog"
                                tabindex="-1"
                                data-pl-layer="drawer"
                            >
                                {move || {
                                    provide_context(DialogCtx { open });
                                    children.with_value(|c| c())
                                }}
                            </div>
                        </div>
                    </Portal>
                }
            }
        </Show>
    }
}

#[component]
pub fn DrawerHeader(children: Children) -> impl IntoView {
    view! { <div class="pl-drawer__header">{children()}</div> }
}

#[component]
pub fn DrawerBody(children: Children) -> impl IntoView {
    view! { <div class="pl-drawer__body">{children()}</div> }
}

#[component]
pub fn DrawerFooter(children: Children) -> impl IntoView {
    view! { <div class="pl-drawer__footer">{children()}</div> }
}
