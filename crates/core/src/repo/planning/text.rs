//! Text helpers for exports and imports: ProseMirror JSON to plain text, and
//! RFC 4180 CSV.

use serde_json::Value;

/// The plain text of a ProseMirror document: text nodes and mention labels,
/// one line per block, trimmed.
pub fn doc_text(doc: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        match v.get("type").and_then(Value::as_str) {
            Some("text") => {
                out.push_str(v.get("text").and_then(Value::as_str).unwrap_or_default());
                return;
            }
            Some("hard_break" | "hardBreak" | "lineBreak") => {
                out.push('\n');
                return;
            }
            Some("emoji") => {
                let e = v.get("attrs").and_then(|a| a.get("emoji"));
                out.push_str(e.and_then(Value::as_str).unwrap_or_default());
                return;
            }
            Some("mention") => {
                let attrs = v.get("attrs");
                let label = attrs
                    .and_then(|a| {
                        a.get("label")
                            .or_else(|| a.get("text"))
                            .or_else(|| a.get("mentionId"))
                    })
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                out.push('@');
                out.push_str(label);
                return;
            }
            _ => {}
        }
        if let Some(children) = v.get("content").and_then(Value::as_array) {
            for c in children {
                walk(c, out);
            }
        }
        let block = matches!(
            v.get("type").and_then(Value::as_str),
            Some("paragraph" | "heading" | "list_item" | "listItem" | "code_block" | "blockquote")
        );
        if block && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    let mut out = String::new();
    walk(doc, &mut out);
    out.trim().to_owned()
}

/// A ProseMirror document with one paragraph per line of `text`.
pub fn text_doc(text: &str) -> Value {
    let content: Vec<Value> = text
        .lines()
        .map(|l| {
            if l.is_empty() {
                serde_json::json!({ "type": "paragraph" })
            } else {
                serde_json::json!({ "type": "paragraph", "content": [{ "type": "text", "text": l }] })
            }
        })
        .collect();
    if content.is_empty() {
        return crate::repo::tasks::default_description();
    }
    serde_json::json!({ "type": "doc", "content": content })
}

/// One CSV field, quoted when needed. Fields that a spreadsheet would run as a
/// formula (`=`, `+`, `-`, `@` first) get a leading `'`.
pub fn csv_field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@']) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

/// One CSV line (CRLF-terminated).
pub fn csv_line<S: AsRef<str>>(fields: &[S]) -> String {
    let mut line = fields
        .iter()
        .map(|f| csv_field(f.as_ref()))
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

/// Parse CSV (RFC 4180: quoted fields, `""` escapes, CRLF or LF). Blank lines
/// are skipped.
pub fn parse_csv(input: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = input.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    field.push('"');
                    chars.next();
                }
                '"' => quoted = false,
                c => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                if row.iter().any(|f| !f.is_empty()) {
                    rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if row.iter().any(|f| !f.is_empty()) {
            rows.push(row);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_round_trip() {
        let line = csv_line(&["a", "b,c", "say \"hi\"", "=SUM(A1)", "two\nlines"]);
        assert_eq!(
            line,
            "a,\"b,c\",\"say \"\"hi\"\"\",'=SUM(A1),\"two\nlines\"\r\n"
        );
        let rows = parse_csv(&format!("{line}\r\n\nx,y\n"));
        assert_eq!(
            rows,
            vec![
                vec!["a", "b,c", "say \"hi\"", "'=SUM(A1)", "two\nlines"],
                vec!["x", "y"],
            ]
        );
    }

    #[test]
    fn doc_to_text() {
        let doc = serde_json::json!({ "type": "doc", "content": [
            { "type": "paragraph", "content": [{ "type": "text", "text": "Hello " },
                { "type": "mention", "attrs": { "label": "Ann" } }] },
            { "type": "paragraph", "content": [{ "type": "text", "text": "Bye" }] }
        ]});
        assert_eq!(doc_text(&doc), "Hello @Ann\nBye");
        assert_eq!(doc_text(&text_doc("a\nb")), "a\nb");
    }
}
