//! `/design-system`: a living catalogue of the UI primitives. Handy for checking
//! styles while building pages.

use chrono::NaiveDate;
use leptos::prelude::*;
use leptos_meta::Title;

use crate::components::{
    layout::MainHeader,
    ui::{
        Avatar, AvatarSize, Badge, Button, ButtonSize, ButtonVariant, Checkbox, ColorBox,
        ColorBoxSize, DatePicker, DatePickerPopover, Dialog, DialogBody, DialogCloseButton,
        DialogFooter, DialogHeader, DialogTitle, Drawer, DrawerBody, DrawerHeader, Heading,
        HeadingSize, Icon, IconButton, IconName, Input, InputSize, InputWithIcon, Menu,
        MenuGroupLabel, MenuItem, MenuSeparator, MenuSub, MenuTrigger, Palette, Placement, Popover,
        PopoverBody, PopoverHeader, PopoverTrigger, Separator, Skeleton, Spinner, SpinnerSize, Tab,
        TabList, TabPanel, Tabs, Text, TextSize, Textarea, Tooltip, use_toasts,
    },
};

#[component]
fn Section(#[prop(into)] title: String, children: Children) -> impl IntoView {
    view! {
        <section style="display:flex;flex-direction:column;gap:var(--spacing-3)">
            <Heading level=3 size=HeadingSize::Md>
                {title}
            </Heading>
            <div style="display:flex;flex-wrap:wrap;gap:var(--spacing-3);align-items:center">{children()}</div>
        </section>
    }
}

#[component]
pub fn DesignSystemPage() -> impl IntoView {
    let toasts = use_toasts();
    let dialog = RwSignal::new(false);
    let drawer = RwSignal::new(false);
    let checked = RwSignal::new(true);
    let date = RwSignal::new(None::<NaiveDate>);
    let tab = RwSignal::new("one".to_owned());
    let text = RwSignal::new(String::new());

    view! {
        <Title text="Design system | Planio" />
        <div class="pl-page">
            <MainHeader>
                <Heading level=2 size=HeadingSize::Lg>
                    "Design system"
                </Heading>
            </MainHeader>
            <div style="padding:var(--spacing-6);display:flex;flex-direction:column;gap:var(--spacing-8)">
                <Section title="Buttons">
                    <Button palette=Palette::Teal>"Solid teal"</Button>
                    <Button>"Solid gray"</Button>
                    <Button variant=ButtonVariant::Subtle>"Subtle"</Button>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Xs>
                        <Icon icon=IconName::LockAlt size=crate::components::ui::IconSize::Xs />
                        "Share"
                    </Button>
                    <Button variant=ButtonVariant::Ghost>"Ghost"</Button>
                    <Button palette=Palette::Teal size=ButtonSize::Sm loading=true>"Loading"</Button>
                    <Button disabled=true>"Disabled"</Button>
                    <IconButton label="Add" variant=ButtonVariant::Subtle round=true>
                        <Icon icon=IconName::ListPlus />
                    </IconButton>
                    <IconButton label="More" variant=ButtonVariant::Ghost>
                        <Icon icon=IconName::DotsHorizontalRounded />
                    </IconButton>
                </Section>
                <Section title="Menu, popover, tooltip, date picker">
                    <Menu>
                        <MenuTrigger slot>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm>
                                "Open menu"
                                <Icon icon=IconName::ChevronDown inherit=true />
                            </Button>
                        </MenuTrigger>
                        <MenuGroupLabel>"Create project"</MenuGroupLabel>
                        <MenuItem>
                            <Icon icon=IconName::Layout />
                            "Use a template"
                        </MenuItem>
                        <MenuItem disabled=true>
                            <Icon icon=IconName::Spreadsheet />
                            "Import spreadsheet"
                        </MenuItem>
                        <MenuSub label="More">
                            <MenuItem>"Sub item"</MenuItem>
                        </MenuSub>
                        <MenuSeparator />
                        <MenuItem on_select=move || {
                            toasts.success("Selected", "You picked a menu item.");
                        }>"Show a toast"</MenuItem>
                    </Menu>
                    <Popover placement=Placement::BottomStart>
                        <PopoverTrigger slot>
                            <Button variant=ButtonVariant::Outline size=ButtonSize::Sm>"Open popover"</Button>
                        </PopoverTrigger>
                        <PopoverHeader>"Popover"</PopoverHeader>
                        <PopoverBody>"Anchored content that closes on outside click or Escape."</PopoverBody>
                    </Popover>
                    <DatePickerPopover value=date on_change=Callback::new(move |d| date.set(d))>
                        <Button variant=ButtonVariant::Outline size=ButtonSize::Sm>
                            <Icon icon=IconName::Calendar inherit=true />
                            {move || date.get().map(|d| d.format("%b %-d").to_string()).unwrap_or_else(|| "Due date".into())}
                        </Button>
                    </DatePickerPopover>
                    <Tooltip content="Tooltips open on hover and keyboard focus." open_delay=0>
                        <Button variant=ButtonVariant::Ghost size=ButtonSize::Sm>"Hover me"</Button>
                    </Tooltip>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| dialog.set(true)>
                        "Open dialog"
                    </Button>
                    <Button variant=ButtonVariant::Outline size=ButtonSize::Sm on:click=move |_| drawer.set(true)>
                        "Open drawer"
                    </Button>
                    <Button
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        on:click=move |_| {
                            toasts.error("Couldn't save", "The change was rolled back.");
                        }
                    >
                        "Error toast"
                    </Button>
                </Section>
                <Section title="Inline date picker">
                    <div style="border:1px solid var(--border);border-radius:var(--radii-l2)">
                        <DatePicker value=date on_change=Callback::new(move |d| date.set(d)) />
                    </div>
                </Section>
                <Section title="Avatars, badges, color boxes">
                    <Avatar name="Ada Lovelace" size=AvatarSize::Xs />
                    <Avatar name="Grace Hopper" size=AvatarSize::Sm />
                    <Avatar name="Alan Turing" />
                    <Avatar size=AvatarSize::Md palette=Palette::Gray />
                    <Badge bg="orange.400" color="white">"Development"</Badge>
                    <Badge bg="red.300">"Bug"</Badge>
                    <Badge palette=Palette::Teal>"Teal"</Badge>
                    <ColorBox color="pink.400".to_owned() size=ColorBoxSize::Xs />
                    <ColorBox color="teal.400".to_owned() size=ColorBoxSize::Md />
                </Section>
                <Section title="Form controls">
                    <div style="width:240px">
                        <InputWithIcon icon=IconName::Search size=InputSize::Sm round=true />
                    </div>
                    <div style="width:240px">
                        <Input placeholder="Task name" value=text />
                    </div>
                    <Checkbox checked=checked on_change=Callback::new(move |v| checked.set(v)) palette=Palette::Teal>
                        "Checkbox"
                    </Checkbox>
                    <div style="width:320px">
                        <Textarea placeholder="Description" />
                    </div>
                </Section>
                <Section title="Tabs">
                    <Tabs value=tab on_change=Callback::new(move |t| tab.set(t))>
                        <TabList>
                            <Tab value="one">"List"</Tab>
                            <Tab value="two">"Board"</Tab>
                            <Tab value="three">"Calendar"</Tab>
                        </TabList>
                        <TabPanel value="one">
                            <Text size=TextSize::Sm>"List panel"</Text>
                        </TabPanel>
                        <TabPanel value="two">
                            <Text size=TextSize::Sm>"Board panel"</Text>
                        </TabPanel>
                        <TabPanel value="three">
                            <Text size=TextSize::Sm>"Calendar panel"</Text>
                        </TabPanel>
                    </Tabs>
                </Section>
                <Section title="Loading">
                    <Spinner size=SpinnerSize::Sm />
                    <Spinner size=SpinnerSize::Lg color="teal.600" />
                    <Skeleton w="48px" h="48px" circle=true />
                    <Skeleton w="100px" h="16px" style="border-radius:9999px" />
                    <div style="width:200px">
                        <Separator />
                    </div>
                </Section>
                <Section title="Icons">
                    {IconName::ALL
                        .iter()
                        .map(|i| {
                            view! {
                                <span title=i.key() style="display:inline-flex">
                                    <Icon icon=*i />
                                </span>
                            }
                        })
                        .collect_view()}
                </Section>
            </div>
        </div>
        <Dialog open=dialog>
            <DialogHeader>
                <DialogTitle>"Dialog title"</DialogTitle>
            </DialogHeader>
            <DialogCloseButton />
            <DialogBody>"Escape or a click on the backdrop closes it."</DialogBody>
            <DialogFooter>
                <Button variant=ButtonVariant::Outline on:click=move |_| dialog.set(false)>"Cancel"</Button>
                <Button palette=Palette::Teal on:click=move |_| dialog.set(false)>"Save"</Button>
            </DialogFooter>
        </Dialog>
        <Drawer open=drawer backdrop=true>
            <DrawerHeader>
                <Heading size=HeadingSize::Md>"Drawer"</Heading>
            </DrawerHeader>
            <DialogCloseButton />
            <DrawerBody>"Side panel content."</DrawerBody>
        </Drawer>
    }
}
