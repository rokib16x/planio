//! ProseMirror JSON → HTML with the same markup as the schema's `toDOM`
//! (in `planio-editor.js`). Used for the server-rendered (read-only) state of an
//! editor before the browser mounts ProseMirror, and for plain read-only previews.

use serde_json::Value;

/// How a mention node reads (`renderMention` on the JS side).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MentionInfo {
    pub text: String,
    pub title: String,
    pub subtitle: String,
    pub href: String,
    /// CSS color for the hover card swatch (projects).
    pub color: String,
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// True when the document has no text and no inline nodes.
pub fn is_doc_empty(doc: &Value) -> bool {
    fn has_content(v: &Value) -> bool {
        match v.get("type").and_then(Value::as_str) {
            Some("text") => v
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|t| !t.is_empty()),
            Some("mention")
            | Some("emoji")
            | Some("horizontalRule")
            | Some("lineBreak")
            | Some("image") => true,
            _ => v
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(|c| c.iter().any(has_content)),
        }
    }
    !has_content(doc)
}

/// Plain text of a document (for previews / accessibility).
pub fn doc_text(doc: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        match v.get("type").and_then(Value::as_str) {
            Some("text") => out.push_str(v.get("text").and_then(Value::as_str).unwrap_or_default()),
            Some("paragraph") | Some("heading") | Some("listItem") => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                children(v, out);
            }
            _ => children(v, out),
        }
    }
    fn children(v: &Value, out: &mut String) {
        if let Some(c) = v.get("content").and_then(Value::as_array) {
            for n in c {
                walk(n, out);
            }
        }
    }
    let mut out = String::new();
    walk(doc, &mut out);
    out
}

/// Same-origin image paths only (uploads and seed files), like the editor's
/// schema: no external hotlinking, no `javascript:`/`data:` URLs.
pub fn is_local_image_src(src: &str) -> bool {
    let path = src.split('?').next().unwrap_or_default();
    (path.starts_with("/uploads/") || path.starts_with("/seed/"))
        && !path.contains("..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
}

/// What an inline image shows: uploaded images through their 1024 px thumbnail.
pub fn display_image_src(src: &str) -> String {
    let path = src.split('?').next().unwrap_or_default();
    if path.starts_with("/uploads/") {
        format!("{path}?w=1024")
    } else {
        path.to_owned()
    }
}

/// Render `doc` to HTML. `mention(id, type)` resolves mention labels.
pub fn doc_to_html(doc: &Value, mention: &dyn Fn(&str, &str) -> MentionInfo) -> String {
    let mut out = String::new();
    if doc.get("type").and_then(Value::as_str) == Some("doc") {
        children(doc, &mut out, mention);
    }
    if out.is_empty() {
        out.push_str("<p><br></p>");
    }
    out
}

fn children(v: &Value, out: &mut String, mention: &dyn Fn(&str, &str) -> MentionInfo) {
    if let Some(c) = v.get("content").and_then(Value::as_array) {
        for n in c {
            node(n, out, mention);
        }
    }
}

fn attr<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get("attrs").and_then(|a| a.get(key))
}

fn attr_str(v: &Value, key: &str) -> String {
    match attr(v, key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn textblock(tag: &str, v: &Value, out: &mut String, mention: &dyn Fn(&str, &str) -> MentionInfo) {
    out.push('<');
    out.push_str(tag);
    out.push('>');
    let start = out.len();
    children(v, out, mention);
    if out.len() == start {
        out.push_str("<br>");
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn node(v: &Value, out: &mut String, mention: &dyn Fn(&str, &str) -> MentionInfo) {
    match v.get("type").and_then(Value::as_str).unwrap_or_default() {
        "paragraph" => textblock("p", v, out, mention),
        "heading" => {
            let level = attr(v, "level")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6);
            textblock(&format!("h{level}"), v, out, mention);
        }
        "blockquote" => {
            out.push_str("<blockquote>");
            children(v, out, mention);
            out.push_str("</blockquote>");
        }
        "codeBlock" => {
            out.push_str("<pre><code>");
            children(v, out, mention);
            out.push_str("</code></pre>");
        }
        "horizontalRule" => out.push_str("<hr>"),
        "lineBreak" => out.push_str("<br>"),
        "list" => {
            let kind = attr_str(v, "type");
            let (open, close) = match kind.as_str() {
                "bullet" => ("<ul>".to_owned(), "</ul>"),
                "simple" => ("<ul class=\"simple\">".to_owned(), "</ul>"),
                _ => {
                    let start = attr(v, "start").and_then(Value::as_u64).unwrap_or(1);
                    if start == 1 {
                        ("<ol>".to_owned(), "</ol>")
                    } else {
                        (format!("<ol start=\"{start}\">"), "</ol>")
                    }
                }
            };
            out.push_str(&open);
            children(v, out, mention);
            out.push_str(close);
        }
        "listItem" => {
            out.push_str("<li>");
            children(v, out, mention);
            out.push_str("</li>");
        }
        "table" => {
            out.push_str("<div class=\"table-wrap\"><table>");
            children(v, out, mention);
            out.push_str("</table></div>");
        }
        "tableRow" => {
            out.push_str("<tr>");
            children(v, out, mention);
            out.push_str("</tr>");
        }
        "tableDataCell" => {
            out.push_str("<td>");
            children(v, out, mention);
            out.push_str("</td>");
        }
        "tableHeaderCell" => {
            out.push_str("<th>");
            children(v, out, mention);
            out.push_str("</th>");
        }
        "mention" => {
            let id = attr_str(v, "mentionId");
            let kind = attr_str(v, "mentionType");
            let info = mention(&id, &kind);
            out.push_str(&format!(
                "<span class=\"pl-mention\" contenteditable=\"false\" data-mention-mentionid=\"{}\" data-mention-mentiontype=\"{}\">{} </span>",
                escape(&id),
                escape(&kind),
                escape(&info.text)
            ));
        }
        "image" => {
            let src = attr_str(v, "src");
            if is_local_image_src(&src) {
                let src = src.split('?').next().unwrap_or_default().to_owned();
                let dim = |k: &str| {
                    attr(v, k)
                        .and_then(Value::as_u64)
                        .map(|n| format!(" {k}=\"{n}\""))
                        .unwrap_or_default()
                };
                let file_id = attr_str(v, "fileId");
                out.push_str(&format!(
                    "<img class=\"pl-inline-image\" src=\"{}\" data-src=\"{}\" alt=\"{}\"{}{}{} loading=\"lazy\">",
                    escape(&display_image_src(&src)),
                    escape(&src),
                    escape(&attr_str(v, "alt")),
                    if file_id.is_empty() {
                        String::new()
                    } else {
                        format!(" data-file-id=\"{}\"", escape(&file_id))
                    },
                    dim("width"),
                    dim("height"),
                ));
            }
        }
        "emoji" => {
            let e = attr_str(v, "emoji");
            out.push_str(&format!(
                "<span data-mention-emoji=\"{0}\">{0}</span>",
                escape(&e)
            ));
        }
        "text" => text(v, out),
        _ => children(v, out, mention),
    }
}

fn text(v: &Value, out: &mut String) {
    let body = escape(v.get("text").and_then(Value::as_str).unwrap_or_default());
    let marks: Vec<&Value> = v
        .get("marks")
        .and_then(Value::as_array)
        .map(|m| m.iter().collect())
        .unwrap_or_default();
    let mut close = Vec::new();
    for m in &marks {
        let (open, end) = match m.get("type").and_then(Value::as_str).unwrap_or_default() {
            "bold" => ("<b>".to_owned(), "</b>"),
            "italic" => ("<i>".to_owned(), "</i>"),
            "code" => ("<code>".to_owned(), "</code>"),
            "subscript" => ("<sub>".to_owned(), "</sub>"),
            "superscript" => ("<sup>".to_owned(), "</sup>"),
            "underline" => (
                "<span style=\"text-decoration:underline\">".to_owned(),
                "</span>",
            ),
            "strikethrough" => (
                "<span style=\"text-decoration-line:line-through\">".to_owned(),
                "</span>",
            ),
            "link" => {
                let href = attr_str(m, "href");
                // Only http(s)/mailto/relative links survive (no `javascript:`).
                let safe = href.starts_with("http://")
                    || href.starts_with("https://")
                    || href.starts_with("mailto:")
                    || href.starts_with('/');
                let href = if safe { href } else { "#".to_owned() };
                (
                    format!(
                        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">",
                        escape(&href)
                    ),
                    "</a>",
                )
            }
            _ => continue,
        };
        out.push_str(&open);
        close.push(end);
    }
    out.push_str(&body);
    for end in close.into_iter().rev() {
        out.push_str(end);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn renders_seeded_doc() {
        let doc = json!({"type":"doc","content":[
            {"type":"paragraph","content":[{"text":"Hi <b>","type":"text","attrs":{"mentionId":"","mentionType":""}}]},
            {"type":"paragraph","content":null},
            {"type":"list","attrs":{"type":"bullet","start":1},"content":[{"type":"listItem","content":[{"type":"paragraph","content":[{"type":"text","text":"a","marks":[{"type":"bold"},{"type":"link","attrs":{"href":"javascript:x"}}]}]}]}]},
            {"type":"paragraph","content":[{"type":"mention","attrs":{"mentionId":"T1","mentionType":"1"}}]}
        ]});
        let html = doc_to_html(&doc, &|id, _| MentionInfo {
            text: format!("@{id}"),
            ..Default::default()
        });
        assert!(html.starts_with("<p>Hi &lt;b&gt;</p><p><br></p><ul><li><p><b><a href=\"#\""));
        assert!(html.contains(">@T1 </span>"));
        assert!(!is_doc_empty(&doc));
        assert!(is_doc_empty(
            &json!({"type":"doc","content":[{"type":"paragraph","content":null}]})
        ));
        let img = json!({"type":"doc","content":[{"type":"paragraph","content":[
            {"type":"image","attrs":{"src":"/uploads/01abc.png","alt":"a \"b\"","fileId":"0BE1","width":640,"height":null}},
            {"type":"image","attrs":{"src":"https://evil.example/pixel.png"}},
            {"type":"image","attrs":{"src":"javascript:alert(1)"}},
            {"type":"image","attrs":{"src":"/uploads/../etc/passwd"}}
        ]}]});
        let html = doc_to_html(&img, &|_, _| MentionInfo::default());
        assert_eq!(
            html,
            "<p><img class=\"pl-inline-image\" src=\"/uploads/01abc.png?w=1024\" data-src=\"/uploads/01abc.png\" alt=\"a &quot;b&quot;\" data-file-id=\"0BE1\" width=\"640\" loading=\"lazy\"></p>"
        );
        assert!(!is_doc_empty(&img));
        assert_eq!(
            doc_text(
                &json!({"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"x"}]}]})
            ),
            "x"
        );
    }
}
