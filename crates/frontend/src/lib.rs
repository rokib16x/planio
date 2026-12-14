#![recursion_limit = "256"]

use wasm_bindgen::JsCast;

#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    // Hydration writes each bound input's (empty) signal into the field, which
    // would wipe text typed or autofilled (password managers) while the wasm
    // was loading. Note those values first and hand them back afterwards as
    // `input` events, so the app's signals pick them up.
    let typed = typed_inputs();
    leptos::mount::hydrate_body(planio_app::App);
    // The fields are reset once hydration's effects run, just after this
    // returns: put the values back on the next frame.
    leptos::prelude::request_animation_frame(move || restore(typed));
}

/// Text inputs that already hold a value, with that value.
fn typed_inputs() -> Vec<(web_sys::HtmlInputElement, String)> {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return Vec::new();
    };
    let Ok(list) = doc.query_selector_all(
        "input:not([type=hidden]):not([type=checkbox]):not([type=radio]):not([type=file])",
    ) else {
        return Vec::new();
    };
    (0..list.length())
        .filter_map(|i| list.item(i)?.dyn_into::<web_sys::HtmlInputElement>().ok())
        .filter_map(|el| {
            let value = el.value();
            (!value.is_empty()).then_some((el, value))
        })
        .collect()
}

fn restore(typed: Vec<(web_sys::HtmlInputElement, String)>) {
    for (el, value) in typed {
        if el.value() == value {
            continue;
        }
        el.set_value(&value);
        let init = web_sys::EventInit::new();
        init.set_bubbles(true);
        if let Ok(ev) = web_sys::Event::new_with_event_init_dict("input", &init) {
            let _ = el.dispatch_event(&ev);
        }
    }
}
