//! Markdown ⇄ Planio's ProseMirror JSON (the schema in
//! `public/vendor/prosemirror/planio-editor.js`).
//!
//! - [`to_doc`] turns Markdown (CommonMark + tables + strikethrough) into a
//!   `doc`, resolving `@Name` mentions against the teammates it is given.
//! - [`to_markdown`] renders a stored document back to Markdown for tools that
//!   read descriptions and comments.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Map, Value, json};

/// Someone who can be @mentioned: `names` are matched case-insensitively
/// after `@` (longest match wins), e.g. the full name, the first name and the email.
#[derive(Debug, Clone)]
pub struct Mentionable {
    pub id: String,
    pub names: Vec<String>,
}

/// Teammate mention type (`mentionType` attribute).
pub const MENTION_TEAMMATE: &str = "1";

/// The empty document Planio uses for blank descriptions.
pub fn empty_doc() -> Value {
    json!({ "type": "doc", "content": [{ "type": "paragraph" }] })
}

struct Builder {
    /// Open nodes; the bottom one is the doc.
    stack: Vec<Map<String, Value>>,
    marks: Vec<Value>,
    in_code_block: bool,
    in_heading: bool,
    mentionables: Vec<(String, String)>,
}

fn node(kind: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("type".into(), json!(kind));
    m
}

fn kind(m: &Map<String, Value>) -> &str {
    m.get("type").and_then(Value::as_str).unwrap_or_default()
}

fn push_child(parent: &mut Map<String, Value>, child: Value) {
    parent
        .entry("content")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("content is an array")
        .push(child);
}

impl Builder {
    fn new(mentionables: &[Mentionable]) -> Self {
        let mut names: Vec<(String, String)> = mentionables
            .iter()
            .flat_map(|m| {
                m.names
                    .iter()
                    .filter(|n| !n.trim().is_empty())
                    .map(|n| (n.trim().to_lowercase(), m.id.clone()))
            })
            .collect();
        // Longest names first so "@Ann Lee" beats "@Ann".
        names.sort_by_key(|n| std::cmp::Reverse(n.0.chars().count()));
        Self {
            stack: vec![node("doc")],
            marks: Vec::new(),
            in_code_block: false,
            in_heading: false,
            mentionables: names,
        }
    }

    fn top(&mut self) -> &mut Map<String, Value> {
        self.stack.last_mut().expect("doc on the stack")
    }

    fn open(&mut self, n: Map<String, Value>) {
        self.stack.push(n);
    }

    fn close(&mut self) {
        if self.stack.len() <= 1 {
            return;
        }
        let mut n = self.stack.pop().expect("node");
        // Blocks that require content get an empty paragraph.
        let needs_block = matches!(
            kind(&n),
            "blockquote" | "listItem" | "tableHeaderCell" | "tableDataCell"
        );
        if needs_block && n.get("content").is_none() {
            push_child(&mut n, json!({ "type": "paragraph" }));
        }
        let skip_empty =
            matches!(kind(&n), "list" | "table" | "tableRow") && n.get("content").is_none();
        if !skip_empty {
            push_child(self.top(), Value::Object(n));
        }
    }

    /// Inline content must sit in a textblock: open a paragraph when the
    /// current node is a container (tight list items, table cells).
    fn ensure_textblock(&mut self) {
        let k = kind(self.stack.last().expect("node")).to_owned();
        if !matches!(k.as_str(), "paragraph" | "heading" | "codeBlock") {
            self.open(node("paragraph"));
            self.top().insert("_implicit".into(), json!(true));
        }
    }

    /// Close an implicit paragraph before a block starts or its container ends.
    fn end_implicit(&mut self) {
        if let Some(mut n) = self.stack.pop_if(|n| n.contains_key("_implicit")) {
            n.remove("_implicit");
            push_child(self.top(), Value::Object(n));
        }
    }

    fn current_marks(&self) -> Vec<Value> {
        if self.in_code_block {
            return Vec::new();
        }
        if self.in_heading {
            // Headings only allow italic/superscript/subscript.
            return self
                .marks
                .iter()
                .filter(|m| m.get("type").and_then(Value::as_str) == Some("italic"))
                .cloned()
                .collect();
        }
        self.marks.clone()
    }

    fn text_node(&self, text: &str, extra: Option<Value>) -> Value {
        let mut marks = self.current_marks();
        if let Some(m) = extra
            && !self.in_heading
            && !self.in_code_block
        {
            marks.push(m);
        }
        if marks.is_empty() {
            json!({ "type": "text", "text": text })
        } else {
            json!({ "type": "text", "text": text, "marks": marks })
        }
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.ensure_textblock();
        if self.in_code_block || self.mentionables.is_empty() {
            let t = self.text_node(text, None);
            push_child(self.top(), t);
            return;
        }
        // Split out @mentions.
        let mut rest = text;
        let mut pending = String::new();
        while let Some(at) = rest.find('@') {
            let (before, after) = rest.split_at(at);
            pending.push_str(before);
            let candidate = &after[1..];
            let prev = pending.chars().last();
            let boundary_before = prev.is_none_or(|c| !c.is_alphanumeric());
            let lower = candidate.to_lowercase();
            let hit = boundary_before
                .then(|| {
                    self.mentionables.iter().find(|(name, _)| {
                        lower.starts_with(name.as_str())
                            && lower[name.len()..]
                                .chars()
                                .next()
                                .is_none_or(|c| !c.is_alphanumeric() && c != '@')
                    })
                })
                .flatten()
                .cloned();
            match hit {
                Some((name, id)) if candidate.is_char_boundary(name.len()) => {
                    if !pending.is_empty() {
                        let t = self.text_node(&pending, None);
                        push_child(self.top(), t);
                        pending.clear();
                    }
                    push_child(
                        self.top(),
                        json!({ "type": "mention", "attrs": { "mentionId": id, "mentionType": MENTION_TEAMMATE } }),
                    );
                    rest = &candidate[name.len()..];
                }
                _ => {
                    pending.push('@');
                    rest = candidate;
                }
            }
        }
        pending.push_str(rest);
        if !pending.is_empty() {
            let t = self.text_node(&pending, None);
            push_child(self.top(), t);
        }
    }

    fn inline_node(&mut self, n: Value) {
        self.ensure_textblock();
        push_child(self.top(), n);
    }

    fn finish(mut self) -> Value {
        self.end_implicit();
        while self.stack.len() > 1 {
            self.close();
        }
        let mut doc = self.stack.pop().expect("doc");
        if doc.get("content").is_none() {
            push_child(&mut doc, json!({ "type": "paragraph" }));
        }
        Value::Object(doc)
    }
}

/// Convert Markdown to a ProseMirror `doc`, turning `@Name` into mentions of
/// the matching `mentionables`.
pub fn to_doc(markdown: &str, mentionables: &[Mentionable]) -> Value {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    let mut b = Builder::new(mentionables);
    let mut in_table_head = false;
    for event in Parser::new_ext(markdown, opts) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    b.end_implicit();
                    b.open(node("paragraph"));
                }
                Tag::Heading { level, .. } => {
                    b.end_implicit();
                    let level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    let mut n = node("heading");
                    n.insert("attrs".into(), json!({ "level": level }));
                    b.open(n);
                    b.in_heading = true;
                }
                Tag::BlockQuote(_) => {
                    b.end_implicit();
                    b.open(node("blockquote"));
                }
                Tag::CodeBlock(kind) => {
                    b.end_implicit();
                    let _ = matches!(kind, CodeBlockKind::Fenced(_));
                    b.open(node("codeBlock"));
                    b.in_code_block = true;
                }
                Tag::List(start) => {
                    b.end_implicit();
                    let mut n = node("list");
                    n.insert(
                        "attrs".into(),
                        match start {
                            Some(s) => json!({ "type": "ordered", "start": s }),
                            None => json!({ "type": "bullet", "start": 1 }),
                        },
                    );
                    b.open(n);
                }
                Tag::Item => {
                    b.end_implicit();
                    b.open(node("listItem"));
                }
                Tag::Table(_) => {
                    b.end_implicit();
                    b.open(node("table"));
                }
                Tag::TableHead => {
                    in_table_head = true;
                    b.open(node("tableRow"));
                }
                Tag::TableRow => b.open(node("tableRow")),
                Tag::TableCell => b.open(node(if in_table_head {
                    "tableHeaderCell"
                } else {
                    "tableDataCell"
                })),
                Tag::Emphasis => b.marks.push(json!({ "type": "italic" })),
                Tag::Strong => b.marks.push(json!({ "type": "bold" })),
                Tag::Strikethrough => b.marks.push(json!({ "type": "strikethrough" })),
                Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                } => {
                    let href = dest_url.to_string();
                    let safe = href.starts_with("http://")
                        || href.starts_with("https://")
                        || href.starts_with("mailto:")
                        || href.starts_with('/');
                    let title = (!title.is_empty()).then(|| title.to_string());
                    b.marks.push(json!({
                        "type": "link",
                        "attrs": { "href": if safe { href } else { "#".into() }, "title": title }
                    }));
                }
                _ => {}
            },
            Event::End(end) => match end {
                TagEnd::Paragraph => {
                    b.end_implicit();
                    b.close();
                }
                TagEnd::Heading(_) => {
                    b.close();
                    b.in_heading = false;
                }
                TagEnd::CodeBlock => {
                    // Drop the trailing newline CommonMark keeps in code blocks.
                    if let Some(Value::Array(content)) = b.top().get_mut("content")
                        && let Some(Value::Object(last)) = content.last_mut()
                        && let Some(Value::String(t)) = last.get_mut("text")
                    {
                        if t.ends_with('\n') {
                            t.pop();
                        }
                        if t.is_empty() {
                            content.pop();
                        }
                    }
                    if b.top()
                        .get("content")
                        .and_then(Value::as_array)
                        .is_some_and(Vec::is_empty)
                    {
                        b.top().remove("content");
                    }
                    b.close();
                    b.in_code_block = false;
                }
                TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item | TagEnd::Table => {
                    b.end_implicit();
                    b.close();
                }
                TagEnd::TableHead => {
                    b.close();
                    in_table_head = false;
                }
                TagEnd::TableRow => b.close(),
                TagEnd::TableCell => {
                    b.end_implicit();
                    b.close();
                }
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                    b.marks.pop();
                }
                TagEnd::Link | TagEnd::Image => {
                    b.marks.pop();
                }
                _ => {}
            },
            Event::Text(t) => b.text(&t),
            Event::Code(t) => {
                let n = b.text_node(&t, Some(json!({ "type": "code" })));
                b.inline_node(n);
            }
            Event::Html(t) | Event::InlineHtml(t) => b.text(&t),
            Event::SoftBreak => b.text(" "),
            Event::HardBreak => b.inline_node(json!({ "type": "lineBreak" })),
            Event::Rule => {
                b.end_implicit();
                push_child(b.top(), json!({ "type": "horizontalRule" }));
            }
            Event::TaskListMarker(done) => b.text(if done { "[x] " } else { "[ ] " }),
            Event::FootnoteReference(t) => b.text(&t),
            _ => {}
        }
    }
    b.finish()
}

/// Render a stored ProseMirror document as Markdown. `mention_name(id)`
/// resolves mention labels (falls back to the id).
pub fn to_markdown(doc: &Value, mention_name: &dyn Fn(&str, &str) -> Option<String>) -> String {
    let mut out = String::new();
    blocks(doc, &mut out, "", mention_name);
    out.trim_end().to_owned()
}

fn children(v: &Value) -> &[Value] {
    v.get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn blocks(v: &Value, out: &mut String, prefix: &str, m: &dyn Fn(&str, &str) -> Option<String>) {
    for (i, n) in children(v).iter().enumerate() {
        block(n, out, prefix, m, i);
    }
}

fn block(
    n: &Value,
    out: &mut String,
    prefix: &str,
    m: &dyn Fn(&str, &str) -> Option<String>,
    _index: usize,
) {
    let attr = |k: &str| n.get("attrs").and_then(|a| a.get(k));
    match n.get("type").and_then(Value::as_str).unwrap_or_default() {
        "paragraph" => {
            out.push_str(prefix);
            out.push_str(&inline(n, m));
            out.push_str("\n\n");
        }
        "heading" => {
            let level = attr("level")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6) as usize;
            out.push_str(prefix);
            out.push_str(&"#".repeat(level));
            out.push(' ');
            out.push_str(&inline(n, m));
            out.push_str("\n\n");
        }
        "codeBlock" => {
            out.push_str(prefix);
            out.push_str("```\n");
            for line in plain(n).lines() {
                out.push_str(prefix);
                out.push_str(line);
                out.push('\n');
            }
            out.push_str(prefix);
            out.push_str("```\n\n");
        }
        "blockquote" => {
            let inner_prefix = format!("{prefix}> ");
            blocks(n, out, &inner_prefix, m);
        }
        "horizontalRule" => {
            out.push_str(prefix);
            out.push_str("---\n\n");
        }
        "list" => {
            let ordered = attr("type").and_then(Value::as_str) == Some("ordered");
            let start = attr("start").and_then(Value::as_u64).unwrap_or(1);
            for (i, item) in children(n).iter().enumerate() {
                let marker = if ordered {
                    format!("{}. ", start + i as u64)
                } else {
                    "- ".to_owned()
                };
                let mut inner = String::new();
                blocks(item, &mut inner, "", m);
                let indent = " ".repeat(marker.len());
                for (j, line) in inner.trim_end().lines().enumerate() {
                    out.push_str(prefix);
                    if j == 0 {
                        out.push_str(&marker);
                    } else if !line.is_empty() {
                        out.push_str(&indent);
                    }
                    out.push_str(line);
                    out.push('\n');
                }
            }
            out.push('\n');
        }
        "table" => {
            for (r, row) in children(n).iter().enumerate() {
                let cells: Vec<String> = children(row)
                    .iter()
                    .map(|c| {
                        let mut s = String::new();
                        blocks(c, &mut s, "", m);
                        s.trim().replace('\n', " ").replace('|', "\\|")
                    })
                    .collect();
                out.push_str(prefix);
                out.push_str(&format!("| {} |\n", cells.join(" | ")));
                if r == 0 {
                    out.push_str(prefix);
                    out.push_str(&format!("|{}\n", " --- |".repeat(cells.len().max(1))));
                }
            }
            out.push('\n');
        }
        _ => blocks(n, out, prefix, m),
    }
}

fn plain(n: &Value) -> String {
    let mut s = String::new();
    for c in children(n) {
        if let Some(t) = c.get("text").and_then(Value::as_str) {
            s.push_str(t);
        } else {
            s.push_str(&plain(c));
        }
    }
    s
}

fn inline(n: &Value, m: &dyn Fn(&str, &str) -> Option<String>) -> String {
    let mut s = String::new();
    for c in children(n) {
        match c.get("type").and_then(Value::as_str).unwrap_or_default() {
            "text" => {
                let mut t = c
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let marks = c.get("marks").and_then(Value::as_array);
                let has = |k: &str| {
                    marks.is_some_and(|ms| {
                        ms.iter()
                            .any(|x| x.get("type").and_then(Value::as_str) == Some(k))
                    })
                };
                if has("code") {
                    t = format!("`{t}`");
                }
                if has("bold") {
                    t = format!("**{t}**");
                }
                if has("italic") {
                    t = format!("*{t}*");
                }
                if has("strikethrough") {
                    t = format!("~~{t}~~");
                }
                if let Some(href) = marks.and_then(|ms| {
                    ms.iter()
                        .find(|x| x.get("type").and_then(Value::as_str) == Some("link"))
                        .and_then(|x| x.get("attrs")?.get("href")?.as_str())
                }) {
                    t = format!("[{t}]({href})");
                }
                s.push_str(&t);
            }
            "mention" => {
                let attrs = c.get("attrs");
                let id = attrs
                    .and_then(|a| a.get("mentionId"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let kind = attrs
                    .and_then(|a| a.get("mentionType"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let name = m(id, kind).unwrap_or_else(|| id.to_owned());
                s.push('@');
                s.push_str(&name);
            }
            "emoji" => s.push_str(
                c.get("attrs")
                    .and_then(|a| a.get("emoji"))
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            "lineBreak" => s.push_str("  \n"),
            _ => s.push_str(&inline(c, m)),
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<Mentionable> {
        vec![
            Mentionable {
                id: "T1".into(),
                names: vec!["Ann Lee".into(), "Ann".into(), "ann@x.test".into()],
            },
            Mentionable {
                id: "T2".into(),
                names: vec!["Bob".into()],
            },
        ]
    }

    #[test]
    fn converts_blocks_and_marks() {
        let doc = to_doc(
            "# Title **x**\n\nHello *world* and `code` [link](https://x.test).\n\n- a\n- b\n\n1. one\n\n```\nfn x()\n```\n\n> quote\n\n---",
            &[],
        );
        let content = doc["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "heading");
        assert_eq!(content[0]["attrs"]["level"], 1);
        // Bold isn't allowed in headings: dropped.
        assert!(content[0]["content"][1].get("marks").is_none());
        assert_eq!(content[1]["content"][1]["marks"][0]["type"], "italic");
        assert_eq!(content[1]["content"][3]["marks"][0]["type"], "code");
        assert_eq!(
            content[1]["content"][5]["marks"][0]["attrs"]["href"],
            "https://x.test"
        );
        assert_eq!(content[2]["type"], "list");
        assert_eq!(content[2]["attrs"]["type"], "bullet");
        assert_eq!(content[2]["content"][0]["type"], "listItem");
        assert_eq!(content[2]["content"][0]["content"][0]["type"], "paragraph");
        assert_eq!(content[3]["attrs"]["type"], "ordered");
        assert_eq!(content[4]["type"], "codeBlock");
        assert_eq!(content[4]["content"][0]["text"], "fn x()");
        assert_eq!(content[5]["type"], "blockquote");
        assert_eq!(content[6]["type"], "horizontalRule");
        assert!(!doc.to_string().contains("_implicit"));
    }

    #[test]
    fn mentions_longest_match() {
        let doc = to_doc(
            "Hi @ann lee and @Bob, mail@Bob stays, @Bobby too",
            &people(),
        );
        let p = &doc["content"][0]["content"];
        assert_eq!(p[0]["text"], "Hi ");
        assert_eq!(p[1]["type"], "mention");
        assert_eq!(p[1]["attrs"]["mentionId"], "T1");
        assert_eq!(p[2]["text"], " and ");
        assert_eq!(p[3]["attrs"]["mentionId"], "T2");
        assert_eq!(p[4]["text"], ", mail@Bob stays, @Bobby too");
    }

    #[test]
    fn unsafe_links_neutralized_and_roundtrip() {
        let doc = to_doc("[x](javascript:alert(1))", &[]);
        assert_eq!(
            doc["content"][0]["content"][0]["marks"][0]["attrs"]["href"],
            "#"
        );
        let doc = to_doc(
            "Plan:\n\n- **ship** it\n- ask @Bob\n\n| a | b |\n|---|---|\n| 1 | 2 |",
            &people(),
        );
        let md = to_markdown(&doc, &|id, _| (id == "T2").then(|| "Bob".to_owned()));
        assert!(md.contains("- **ship** it"), "{md}");
        assert!(md.contains("- ask @Bob"), "{md}");
        assert!(md.contains("| a | b |"), "{md}");
        assert_eq!(to_doc("", &[]), empty_doc());
    }
}
