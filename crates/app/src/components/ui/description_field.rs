//! Plain-text stand-in for the ProseMirror description editor.
//!
//! EDITOR HOOK: project/workspace descriptions are ProseMirror JSON documents. Until
//! the editor component (`features/editor`) lands, [`DescriptionField`] edits them as
//! plain paragraphs and only writes back when the text actually changed, so rich
//! formatting is kept untouched unless the user edits it. To swap the editor in,
//! replace the `<textarea>` in [`DescriptionField`] with the editor, keeping the
//! `value` / `on_change` contract (ProseMirror JSON in, ProseMirror JSON out).

use leptos::{html, leptos_dom::helpers::request_animation_frame, prelude::*};
use serde_json::{Value, json};

/// Flatten a ProseMirror document to text: one line per block, mentions as their label.
pub fn doc_to_text(doc: &Value) -> String {
    fn inline(node: &Value, out: &mut String) {
        if let Some(t) = node.get("text").and_then(Value::as_str) {
            out.push_str(t);
        } else if node.get("type").and_then(Value::as_str) == Some("hardBreak") {
            out.push('\n');
        } else if let Some(label) = node.pointer("/attrs/label").and_then(Value::as_str) {
            out.push_str(label);
        }
        if let Some(children) = node.get("content").and_then(Value::as_array) {
            for c in children {
                inline(c, out);
            }
        }
    }
    fn blocks(node: &Value, lines: &mut Vec<String>) {
        let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "doc" | "bullet_list" | "ordered_list" | "bulletList" | "orderedList" | "list_item"
            | "listItem" | "blockquote" => {
                if let Some(children) = node.get("content").and_then(Value::as_array) {
                    for c in children {
                        blocks(c, lines);
                    }
                }
            }
            _ => {
                let mut line = String::new();
                inline(node, &mut line);
                lines.push(line);
            }
        }
    }
    let mut lines = Vec::new();
    blocks(doc, &mut lines);
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// Build a ProseMirror document with one paragraph per line (the editor schema:
/// text nodes carry `mentionId`/`mentionType` attrs).
pub fn text_to_doc(text: &str) -> Value {
    let content: Vec<Value> = text
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                json!({ "type": "paragraph", "content": null })
            } else {
                json!({ "type": "paragraph", "content": [
                    { "type": "text", "text": line, "attrs": { "mentionId": "", "mentionType": "" } }
                ] })
            }
        })
        .collect();
    json!({ "type": "doc", "content": content })
}

/// Auto-growing description editor (see the module docs for the editor hook).
#[component]
pub fn DescriptionField(
    /// The stored ProseMirror document.
    #[prop(into)]
    value: Signal<Value>,
    /// Called on blur with the new document when the text changed.
    #[prop(into)]
    on_change: Callback<Value>,
    #[prop(into, optional)] placeholder: String,
    /// Minimum height in px.
    #[prop(optional)]
    min_height: Option<u32>,
    /// Border on hover/focus (workspace description) instead of borderless.
    #[prop(optional)]
    bordered: bool,
    #[prop(into, optional)] class: String,
) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let focused = RwSignal::new(false);
    let node = NodeRef::<html::Textarea>::new();
    let min_h = min_height.unwrap_or(80);
    let fit = move || {
        if let Some(el) = node.get_untracked() {
            let _ = el.set_attribute("style", &format!("min-height:{min_h}px;height:auto"));
            let h = el.scroll_height().max(min_h as i32);
            let _ = el.set_attribute("style", &format!("min-height:{min_h}px;height:{h}px"));
        }
    };
    // Follow the stored value (also live updates) unless the user is typing.
    Effect::new(move |_| {
        let v = value.get();
        if !focused.get_untracked() {
            text.set(doc_to_text(&v));
            request_animation_frame(fit);
        }
    });
    view! {
        <textarea
            node_ref=node
            class=super::cx([
                "pl-description-field",
                if bordered { "pl-description-field--bordered" } else { "" },
                &class,
            ])
            style=format!("min-height:{min_h}px")
            placeholder=placeholder
            rows=1
            prop:value=move || text.get()
            data-editor-hook="prosemirror"
            on:focus=move |_| focused.set(true)
            on:input=move |ev| {
                text.set(event_target_value(&ev));
                fit();
            }
            on:blur=move |_| {
                // Also fires while being removed (owner possibly disposed).
                focused.try_set(false);
                let (Some(t), Some(v)) = (text.try_get_untracked(), value.try_get_untracked()) else { return };
                if t != doc_to_text(&v) {
                    on_change.run(text_to_doc(&t));
                }
            }
        ></textarea>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let doc = text_to_doc("Hello\n\nWorld");
        assert_eq!(doc_to_text(&doc), "Hello\n\nWorld");
        let seed = json!({"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Hi"}]},{"type":"paragraph","content":null}]});
        assert_eq!(doc_to_text(&seed), "Hi");
        assert_eq!(doc_to_text(&Value::Null), "");
    }
}
