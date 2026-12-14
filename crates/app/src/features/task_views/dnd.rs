//! Pointer-based drag and drop for task rows, sections, board cards and calendar
//! chips (no JS library). A drag starts after the pointer moves 4px from a
//! `pointerdown` (so clicks still work), shows a ghost under the pointer, computes
//! the drop target from the DOM and auto-scrolls the nearest scroll container near
//! its edges.
//!
//! Markup contract:
//! - drop containers: `data-dnd-container="<kind>" data-dnd-id="<container id>"`
//! - items inside them: `data-dnd-item="<kind>" data-dnd-id="<item id>"`
//! - scroll areas: `data-dnd-scroll` (vertical) or `data-dnd-scroll="x"`
//!
//! Views render a placeholder at `DragState::target` and hide the source item.

use std::{cell::RefCell, rc::Rc, time::Duration};

use leptos::{
    ev,
    leptos_dom::helpers::{IntervalHandle, set_interval_with_handle},
    prelude::*,
};
use wasm_bindgen::JsCast;

/// Kinds of draggable things.
pub const TASK: &str = "task";
pub const SECTION: &str = "section";
pub const CARD: &str = "card";
pub const DAY: &str = "day";

#[derive(Clone, Debug, PartialEq)]
pub struct DragState {
    pub kind: &'static str,
    pub id: String,
    pub label: String,
    /// Pointer position.
    pub x: f64,
    pub y: f64,
    /// Pointer offset inside the dragged element and its size (for the ghost).
    pub dx: f64,
    pub dy: f64,
    pub width: f64,
    pub height: f64,
    /// (container id, index among the container's other items).
    pub target: Option<(String, usize)>,
}

/// The drop result handed to the view.
#[derive(Clone, Debug, PartialEq)]
pub struct Drop {
    pub id: String,
    pub container: String,
    pub index: usize,
}

#[derive(Clone, Copy)]
pub struct Dnd {
    pub active: RwSignal<Option<DragState>>,
    /// Set right after a drop so the trailing click doesn't open the task.
    suppress_click: StoredValue<f64>,
}

impl Default for Dnd {
    fn default() -> Self {
        Self::new()
    }
}

impl Dnd {
    pub fn new() -> Self {
        Self {
            active: RwSignal::new(None),
            suppress_click: StoredValue::new(0.0),
        }
    }

    pub fn is_dragging(&self, kind: &str, id: &str) -> bool {
        self.active
            .with(|a| a.as_ref().is_some_and(|a| a.kind == kind && a.id == id))
    }

    /// The placeholder index for `container` if the drag targets it. Tracked.
    pub fn placeholder_in(&self, kind: &str, container: &str) -> Option<usize> {
        self.active.with(|a| {
            a.as_ref()
                .filter(|a| a.kind == kind)
                .and_then(|a| a.target.as_ref())
                .filter(|(c, _)| c == container)
                .map(|(_, i)| *i)
        })
    }

    /// True for ~250ms after a drop (ignore the click that follows pointerup).
    pub fn click_suppressed(&self) -> bool {
        now() - self.suppress_click.get_value() < 250.0
    }

    /// Begin tracking a potential drag from a `pointerdown` on `el`.
    pub fn start(
        &self,
        e: &ev::PointerEvent,
        kind: &'static str,
        id: String,
        label: String,
        el: web_sys::Element,
        on_drop: Callback<Drop>,
    ) {
        if e.button() != 0 || self.active.get_untracked().is_some() {
            return;
        }
        let dnd = *self;
        let (sx, sy) = (e.client_x() as f64, e.client_y() as f64);
        let rect = el.get_bounding_client_rect();
        let session = Rc::new(RefCell::new(Session::default()));
        let begin = {
            let rect = (rect.left(), rect.top(), rect.width(), rect.height());
            move |x: f64, y: f64| {
                dnd.active.set(Some(DragState {
                    kind,
                    id: id.clone(),
                    label: label.clone(),
                    x,
                    y,
                    dx: sx - rect.0,
                    dy: sy - rect.1,
                    width: rect.2,
                    height: rect.3,
                    target: None,
                }));
                set_body_dragging(true);
            }
        };
        let move_to = move |x: f64, y: f64| {
            let target = find_target(
                kind,
                x,
                y,
                dnd.active
                    .with_untracked(|a| a.as_ref().map(|a| a.id.clone())),
            );
            dnd.active.update(|a| {
                if let Some(a) = a {
                    a.x = x;
                    a.y = y;
                    if target.is_some() {
                        a.target = target;
                    }
                }
            });
        };
        let s1 = session.clone();
        let on_move = window_event_listener(ev::pointermove, move |e: ev::PointerEvent| {
            let (x, y) = (e.client_x() as f64, e.client_y() as f64);
            let mut s = s1.borrow_mut();
            s.last = (x, y);
            if !s.started {
                if (x - sx).abs() + (y - sy).abs() < 4.0 {
                    return;
                }
                s.started = true;
                begin(x, y);
            }
            drop(s);
            e.prevent_default();
            move_to(x, y);
            autoscroll(&s1, x, y, move_to);
        });
        let s2 = session.clone();
        let finish = move |commit: bool| {
            let mut s = s2.borrow_mut();
            for h in s.handles.drain(..) {
                h.remove();
            }
            if let Some(i) = s.interval.take() {
                i.clear();
            }
            let started = s.started;
            drop(s);
            if !started {
                return;
            }
            set_body_dragging(false);
            dnd.suppress_click.set_value(now());
            let state = dnd.active.get_untracked();
            dnd.active.set(None);
            if commit
                && let Some(state) = state
                && let Some((container, index)) = state.target
            {
                on_drop.run(Drop {
                    id: state.id,
                    container,
                    index,
                });
            }
        };
        let f1 = finish.clone();
        let on_up = window_event_listener(ev::pointerup, move |_| f1(true));
        let f2 = finish.clone();
        let on_cancel = window_event_listener(ev::pointercancel, move |_| f2(false));
        let on_key = window_event_listener(ev::keydown, move |e: ev::KeyboardEvent| {
            if e.key() == "Escape" {
                finish(false);
            }
        });
        session.borrow_mut().handles = vec![on_move, on_up, on_cancel, on_key];
    }
}

#[derive(Default)]
struct Session {
    started: bool,
    last: (f64, f64),
    handles: Vec<WindowListenerHandle>,
    interval: Option<IntervalHandle>,
}

fn now() -> f64 {
    js_sys::Date::now()
}

fn set_body_dragging(on: bool) {
    if let Some(body) = document().body() {
        let list = body.class_list();
        let _ = if on {
            list.add_1("pl-dnd-dragging")
        } else {
            list.remove_1("pl-dnd-dragging")
        };
    }
}

fn elements(selector: &str) -> Vec<web_sys::Element> {
    let mut out = Vec::new();
    if let Ok(list) = document().query_selector_all(selector) {
        for i in 0..list.length() {
            if let Some(el) = list
                .item(i)
                .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
            {
                out.push(el);
            }
        }
    }
    out
}

/// The container under (x, y) (closest one when none contains the point) and the
/// insertion index among its items, skipping the dragged one.
fn find_target(kind: &str, x: f64, y: f64, dragged: Option<String>) -> Option<(String, usize)> {
    let containers = elements(&format!("[data-dnd-container=\"{kind}\"]"));
    let mut best: Option<(f64, web_sys::Element)> = None;
    for c in containers {
        let r = c.get_bounding_client_rect();
        if r.width() == 0.0 && r.height() == 0.0 {
            continue;
        }
        let dx = if x < r.left() {
            r.left() - x
        } else if x > r.right() {
            x - r.right()
        } else {
            0.0
        };
        let dy = if y < r.top() {
            r.top() - y
        } else if y > r.bottom() {
            y - r.bottom()
        } else {
            0.0
        };
        let d = dx * 4.0 + dy; // prefer the column under the pointer horizontally
        if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, c));
        }
    }
    let (_, c) = best?;
    let cid = c.get_attribute("data-dnd-id")?;
    let mut index = 0;
    if let Ok(items) = c.query_selector_all(&format!("[data-dnd-item=\"{kind}\"]")) {
        for i in 0..items.length() {
            let Some(el) = items
                .item(i)
                .and_then(|n| n.dyn_into::<web_sys::Element>().ok())
            else {
                continue;
            };
            // Only direct items of this container (nested containers have their own).
            let owner = el
                .parent_element()
                .and_then(|p| p.closest("[data-dnd-container]").ok().flatten());
            if owner.is_some_and(|o| o != c) {
                continue;
            }
            if el.get_attribute("data-dnd-id") == dragged {
                continue;
            }
            let r = el.get_bounding_client_rect();
            if r.height() == 0.0 {
                continue;
            }
            if y > r.top() + r.height() / 2.0 {
                index += 1;
            }
        }
    }
    Some((cid, index))
}

/// Scroll the scroll area under the pointer while near its edges.
fn autoscroll(
    session: &Rc<RefCell<Session>>,
    x: f64,
    y: f64,
    move_to: impl Fn(f64, f64) + Clone + 'static,
) {
    const EDGE: f64 = 48.0;
    let mut speed = (0.0, 0.0);
    let mut target: Option<web_sys::Element> = None;
    for el in elements("[data-dnd-scroll]") {
        let r = el.get_bounding_client_rect();
        if x < r.left() || x > r.right() || y < r.top() - EDGE || y > r.bottom() + EDGE {
            continue;
        }
        let horizontal = el.get_attribute("data-dnd-scroll").as_deref() == Some("x");
        let s = if horizontal {
            if x < r.left() + EDGE {
                (-(EDGE - (x - r.left())), 0.0)
            } else if x > r.right() - EDGE {
                (EDGE - (r.right() - x), 0.0)
            } else {
                (0.0, 0.0)
            }
        } else if y < r.top() + EDGE {
            (0.0, -(EDGE - (y - r.top())))
        } else if y > r.bottom() - EDGE {
            (0.0, EDGE - (r.bottom() - y))
        } else {
            (0.0, 0.0)
        };
        if s != (0.0, 0.0) {
            speed = (s.0 / 3.0, s.1 / 3.0);
            target = Some(el);
            break;
        }
    }
    let mut s = session.borrow_mut();
    if let Some(i) = s.interval.take() {
        i.clear();
    }
    let Some(el) = target else { return };
    let sess = session.clone();
    s.interval = set_interval_with_handle(
        move || {
            el.scroll_by_with_x_and_y(speed.0, speed.1);
            let (x, y) = sess.borrow().last;
            move_to(x, y);
        },
        Duration::from_millis(16),
    )
    .ok();
}

/// The floating copy of the dragged item.
#[component]
pub fn DragGhost(dnd: Dnd) -> impl IntoView {
    view! {
        <Show when=move || dnd.active.with(Option::is_some)>
            <leptos::portal::Portal>
                <div
                    class=move || dnd.active.with(|a| format!("pl-dnd-ghost pl-dnd-ghost--{}", a.as_ref().map(|a| a.kind).unwrap_or("")))
                    style=move || {
                        dnd.active
                            .with(|a| {
                                a.as_ref()
                                    .map(|a| {
                                        format!(
                                            "left:{}px;top:{}px;width:{}px;min-height:{}px",
                                            a.x - a.dx,
                                            a.y - a.dy,
                                            a.width.min(480.0),
                                            a.height.min(120.0),
                                        )
                                    })
                                    .unwrap_or_default()
                            })
                    }
                >
                    <span class="pl-dnd-ghost__label">{move || dnd.active.with(|a| a.as_ref().map(|a| a.label.clone()).unwrap_or_default())}</span>
                </div>
            </leptos::portal::Portal>
        </Show>
    }
}
