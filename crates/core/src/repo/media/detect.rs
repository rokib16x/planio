//! File type detection. The type comes from the bytes (magic numbers) for
//! images and PDFs; text is accepted only as valid UTF-8 with an allow-listed
//! extension. SVG/HTML/XML are refused (they can carry scripts).

use std::path::Path;

use crate::{Error, Result};

/// Extensions accepted as plain text.
pub const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "csv", "tsv", "log", "json", "yaml", "yml", "toml", "js", "ts", "jsx", "tsx",
    "rs", "py", "go", "rb", "java", "c", "h", "cpp", "css", "sql", "sh",
];

/// `file_types.type_code` of a stored file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Image,
    Pdf,
    Text,
}

impl FileKind {
    pub fn type_code(self) -> &'static str {
        match self {
            FileKind::Image => "IMAGE",
            FileKind::Pdf => "PDF",
            FileKind::Text => "TEXT",
        }
    }
}

/// A detected type: kind, stored extension and content type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    pub kind: FileKind,
    pub ext: String,
    pub content_type: &'static str,
}

/// The image type of `bytes`, if it is a PNG, JPEG, GIF or WebP.
pub fn image_type(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("gif", "image/gif"))
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}

/// Detect the type of an upload.
pub fn detect(original_name: &str, bytes: &[u8]) -> Result<Detected> {
    if let Some((ext, content_type)) = image_type(bytes) {
        return Ok(Detected {
            kind: FileKind::Image,
            ext: ext.into(),
            content_type,
        });
    }
    if bytes.starts_with(b"%PDF-") {
        return Ok(Detected {
            kind: FileKind::Pdf,
            ext: "pdf".into(),
            content_type: "application/pdf",
        });
    }
    let ext = Path::new(original_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if TEXT_EXTENSIONS.contains(&ext.as_str())
        && !bytes.contains(&0)
        && std::str::from_utf8(bytes).is_ok()
    {
        return Ok(Detected {
            kind: FileKind::Text,
            ext,
            content_type: "text/plain; charset=utf-8",
        });
    }
    Err(Error::Invalid(
        "unsupported file type: upload a PNG, JPEG, GIF or WebP image, a PDF, or a UTF-8 text file"
            .into(),
    ))
}

/// Content type to serve a stored key with, from its (generated) extension.
pub fn content_type_for_key(key: &str) -> &'static str {
    match key.rsplit('.').next().unwrap_or("") {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        e if TEXT_EXTENSIONS.contains(&e) => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The client's file name reduced to a safe display name.
pub fn display_name(original_name: &str, ext: &str) -> String {
    let base = original_name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.is_empty() || clean == "." || clean == ".." {
        return format!("file.{ext}");
    }
    clean.chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content() {
        assert_eq!(
            detect("x.txt", b"\x89PNG\r\n\x1a\n..").unwrap().kind,
            FileKind::Image
        );
        assert_eq!(detect("a.pdf", b"%PDF-1.7").unwrap().ext, "pdf");
        assert_eq!(detect("notes.md", b"# hi").unwrap().kind, FileKind::Text);
        for (name, bytes) in [
            ("x.svg", &b"<svg onload=alert(1)>"[..]),
            ("x.html", b"<script></script>"),
            ("x.txt", b"a\0b"),
            ("x.exe", b"MZ...."),
        ] {
            assert!(detect(name, bytes).is_err(), "{name}");
        }
        assert_eq!(
            display_name("../../etc/My Photo.png", "png"),
            "My Photo.png"
        );
        assert_eq!(display_name("..", "png"), "file.png");
        assert_eq!(content_type_for_key("thumbs/a-64.webp"), "image/webp");
        assert_eq!(content_type_for_key("a.exe"), "application/octet-stream");
    }
}
