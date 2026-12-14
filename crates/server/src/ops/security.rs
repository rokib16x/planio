//! Security headers and the CSRF Origin check.
//!
//! **Headers** (every response unless it set its own): a Content Security
//! Policy for the app (see [`build_csp`]), `X-Frame-Options: DENY` /
//! `frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`,
//! `Referrer-Policy: strict-origin-when-cross-origin`, a `Permissions-Policy`
//! that turns off powerful features, and HSTS when `APP_ENV=production`.
//!
//! **CSRF.** Auth cookies are `SameSite=Lax` (access) / `Strict` (refresh), so
//! other sites can't make cookie-authenticated POSTs. As defense in depth
//! (same-site subdomains, old browsers), a state-changing request
//! (POST/PUT/PATCH/DELETE) that carries a Planio cookie and no
//! `Authorization` header, and every log-in / sign-up / consent POST, must
//! come from our own origin: its `Origin` (or, without one, its `Referer`)
//! must match the request's `Host` (or `X-Forwarded-Host`), `PUBLIC_URL`,
//! `APP_URL` or one of `ALLOWED_ORIGINS`. Requests with neither header
//! (non-browser clients) pass.

use axum::http::{HeaderMap, HeaderValue, Method, header};
use planio_core::repo::media::providers::ProviderConfig;

use crate::auth_routes::{ACCESS_COOKIE, REFRESH_COOKIE, cookie};

/// Security settings computed at startup.
#[derive(Debug, Clone)]
pub struct Security {
    /// CSP with a `{ws}` placeholder for this host's WebSocket origins.
    csp: String,
    pub hsts: bool,
    /// Extra allowed origins (`scheme://host[:port]`, lowercase).
    allowed_origins: Vec<String>,
}

const PERMISSIONS_POLICY: &str = "accelerometer=(), autoplay=(), camera=(), display-capture=(), geolocation=(), gyroscope=(), magnetometer=(), microphone=(), midi=(), payment=(), usb=(), browsing-topics=()";

/// Content Security Policy for the app.
///
/// - scripts: our own bundle plus `'unsafe-inline'` (Leptos hydration and
///   streamed resources are inline `<script>`s) and `'wasm-unsafe-eval'`
///   (instantiating the wasm bundle); the vendored ProseMirror bundle is
///   served from `/vendor`, so `'self'` covers it;
/// - each cloud picker's SDK hosts are added only when that picker is
///   configured (`DROPBOX_APP_KEY`, `GOOGLE_PICKER_*`, `BOX_*`, `ONEDRIVE_*`);
/// - styles allow Google Fonts and inline styles (component `style=` attributes);
/// - images: same origin, `data:`/`blob:` (upload previews) and https (picker
///   thumbnails);
/// - connections: same origin and this host's WebSockets (any `ws:` in
///   development for the live-reload socket);
/// - no plugins, no framing, forms and `<base>` only to ourselves.
pub fn build_csp(production: bool, providers: &[ProviderConfig]) -> String {
    let mut script = vec!["'self'", "'unsafe-inline'", "'wasm-unsafe-eval'"];
    let mut style = vec!["'self'", "'unsafe-inline'", "https://fonts.googleapis.com"];
    let mut connect = vec!["'self'", "{ws}"];
    let mut frame: Vec<&str> = Vec::new();
    if !production {
        connect.push("ws:");
    }
    for p in providers.iter().filter(|p| p.configured) {
        match p.id {
            "dropbox" => {
                script.push("https://www.dropbox.com");
                frame.push("https://www.dropbox.com");
            }
            "google_drive" => {
                script.extend(["https://apis.google.com", "https://accounts.google.com"]);
                style.push("https://accounts.google.com");
                connect.extend([
                    "https://accounts.google.com",
                    "https://content.googleapis.com",
                    "https://www.googleapis.com",
                ]);
                frame.extend([
                    "https://docs.google.com",
                    "https://drive.google.com",
                    "https://accounts.google.com",
                    "https://content.googleapis.com",
                ]);
            }
            "box" => {
                script.push("https://cdn01.boxcdn.net");
                style.push("https://cdn01.boxcdn.net");
                connect.extend([
                    "https://api.box.com",
                    "https://upload.box.com",
                    "https://*.boxcloud.com",
                    "https://cdn01.boxcdn.net",
                ]);
                frame.push("https://app.box.com");
            }
            "onedrive" => {
                script.push("https://js.live.net");
                connect.extend(["https://graph.microsoft.com", "https://*.sharepoint.com"]);
                frame.extend([
                    "https://onedrive.live.com",
                    "https://*.live.com",
                    "https://*.sharepoint.com",
                    "https://login.microsoftonline.com",
                ]);
            }
            _ => {}
        }
    }
    let frame_src = if frame.is_empty() {
        "'none'".to_owned()
    } else {
        frame.join(" ")
    };
    format!(
        "default-src 'self'; script-src {}; style-src {}; font-src 'self' data: https://fonts.gstatic.com; \
         img-src 'self' data: blob: https:; connect-src {}; frame-src {frame_src}; worker-src 'self' blob:; \
         object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
        script.join(" "),
        style.join(" "),
        connect.join(" "),
    )
}

/// `scheme://host[:port]` of a URL, lowercase.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    Some(format!(
        "{}://{}",
        scheme.to_ascii_lowercase(),
        authority.to_ascii_lowercase()
    ))
}

impl Security {
    pub fn new(production: bool, providers: &[ProviderConfig], extra: Vec<String>) -> Self {
        Self {
            csp: build_csp(production, providers),
            hsts: production,
            allowed_origins: extra.iter().filter_map(|o| origin_of(o.trim())).collect(),
        }
    }

    /// From `APP_ENV`, the media providers, `PUBLIC_URL`, `APP_URL` and
    /// `ALLOWED_ORIGINS` (comma separated).
    pub fn from_env(production: bool) -> Self {
        let mut extra: Vec<String> = ["PUBLIC_URL", "APP_URL"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .collect();
        if let Ok(list) = std::env::var("ALLOWED_ORIGINS") {
            extra.extend(list.split(',').map(str::to_owned));
        }
        Self::new(
            production,
            &planio_core::repo::media::providers::from_env(),
            extra,
        )
    }

    pub fn csp_for_host(&self, host: Option<&str>) -> String {
        let ws = match host.filter(|h| {
            h.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        }) {
            Some(h) => format!("ws://{h} wss://{h}"),
            None => String::new(),
        };
        self.csp.replace("{ws}", &ws)
    }

    /// Add the security headers a response doesn't already have.
    pub fn apply(&self, path: &str, request_host: Option<&str>, headers: &mut HeaderMap) {
        let mut set = |name: header::HeaderName, value: &str| {
            if !headers.contains_key(&name)
                && let Ok(v) = HeaderValue::from_str(value)
            {
                headers.insert(name, v);
            }
        };
        set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
        set(header::REFERRER_POLICY, "strict-origin-when-cross-origin");
        set(
            header::HeaderName::from_static("permissions-policy"),
            PERMISSIONS_POLICY,
        );
        if self.hsts {
            set(
                header::STRICT_TRANSPORT_SECURITY,
                "max-age=31536000; includeSubDomains",
            );
        }
        // GraphiQL loads its UI from a CDN; it keeps no CSP (but can't be framed).
        let playground = path == "/playground" || path == "/api/graphql";
        if playground {
            set(header::X_FRAME_OPTIONS, "DENY");
            return;
        }
        set(header::X_FRAME_OPTIONS, "DENY");
        set(
            header::CONTENT_SECURITY_POLICY,
            &self.csp_for_host(request_host),
        );
    }

    fn origin_allowed(&self, origin: &str, headers: &HeaderMap) -> bool {
        let Some(origin) = origin_of(origin) else {
            return false; // "null" and garbage
        };
        if self.allowed_origins.contains(&origin) {
            return true;
        }
        let authority = origin.split_once("://").map_or("", |(_, a)| a);
        ["x-forwarded-host", "host"].iter().any(|h| {
            headers
                .get(*h)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(',')
                        .next()
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case(authority))
                })
        })
    }

    /// Should this request be refused as cross-site?
    pub fn csrf_violation(&self, method: &Method, path: &str, headers: &HeaderMap) -> bool {
        if !matches!(
            *method,
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        ) {
            return false;
        }
        if headers.contains_key(header::AUTHORIZATION) {
            return false;
        }
        let has_cookie =
            cookie(headers, ACCESS_COOKIE).is_some() || cookie(headers, REFRESH_COOKIE).is_some();
        let auth_form = path.starts_with("/api/auth/") || path == "/oauth/authorize";
        if !has_cookie && !auth_form {
            return false;
        }
        let header_str = |name| {
            headers
                .get(name)
                .and_then(|v: &HeaderValue| v.to_str().ok())
        };
        match (header_str(header::ORIGIN), header_str(header::REFERER)) {
            (Some(origin), _) => !self.origin_allowed(origin, headers),
            (None, Some(referer)) => !self.origin_allowed(referer, headers),
            (None, None) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn origin_check() {
        let s = Security::new(true, &[], vec!["https://planio.example.com".into()]);
        let post = Method::POST;
        let cookie = ("cookie", "planio_access=abc");
        // Same origin (Host) passes; a foreign origin with a cookie does not.
        assert!(!s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[
                cookie,
                ("host", "app.test:3000"),
                ("origin", "http://app.test:3000")
            ])
        ));
        assert!(s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[
                cookie,
                ("host", "app.test"),
                ("origin", "https://evil.test")
            ])
        ));
        assert!(s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[cookie, ("host", "app.test"), ("origin", "null")])
        ));
        // Configured public origin passes behind a proxy that changes Host.
        assert!(!s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[
                cookie,
                ("host", "planio:8080"),
                ("origin", "https://planio.example.com")
            ])
        ));
        // Referer is the fallback.
        assert!(s.csrf_violation(
            &post,
            "/api/files",
            &headers(&[
                cookie,
                ("host", "app.test"),
                ("referer", "https://evil.test/x")
            ])
        ));
        assert!(!s.csrf_violation(
            &post,
            "/api/files",
            &headers(&[
                cookie,
                ("host", "app.test"),
                ("referer", "https://app.test/projects/1")
            ])
        ));
        // No cookie: API clients pass; bearer tokens pass; GETs pass.
        assert!(!s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[("host", "app.test"), ("origin", "https://evil.test")])
        ));
        assert!(!s.csrf_violation(
            &post,
            "/api/graphql",
            &headers(&[
                cookie,
                ("authorization", "Bearer x"),
                ("origin", "https://evil.test")
            ])
        ));
        assert!(!s.csrf_violation(
            &Method::GET,
            "/api/graphql",
            &headers(&[cookie, ("origin", "https://evil.test")])
        ));
        // Log-in forms are checked even without cookies (login CSRF).
        assert!(s.csrf_violation(
            &post,
            "/api/auth/login",
            &headers(&[("host", "app.test"), ("origin", "https://evil.test")])
        ));
        // Non-browser clients without Origin/Referer pass.
        assert!(!s.csrf_violation(&post, "/api/auth/login", &headers(&[("host", "app.test")])));
    }

    #[test]
    fn csp_lists_only_configured_pickers() {
        let none = build_csp(true, &[]);
        assert!(none.contains("script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval';"));
        assert!(none.contains("frame-ancestors 'none'"));
        assert!(none.contains("frame-src 'none'"));
        assert!(!none.contains("dropbox"));
        assert!(!none.contains(" ws:"));
        let providers = planio_core::repo::media::providers::from_lookup(&|k| match k {
            "DROPBOX_APP_KEY" => Some("key".into()),
            _ => None,
        });
        let dropbox = build_csp(false, &providers);
        assert!(dropbox.contains("https://www.dropbox.com"));
        assert!(!dropbox.contains("apis.google.com"));
        assert!(dropbox.contains(" ws:"));
        let s = Security::new(true, &[], vec![]);
        assert!(
            s.csp_for_host(Some("app.test"))
                .contains("connect-src 'self' ws://app.test wss://app.test;")
        );
        assert!(
            !s.csp_for_host(Some("evil\"; script-src *"))
                .contains("evil")
        );
    }

    #[test]
    fn headers_are_added_once() {
        let s = Security::new(true, &[], vec![]);
        let mut h = HeaderMap::new();
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'"),
        );
        s.apply("/uploads/x.png", Some("app.test"), &mut h);
        assert_eq!(h[header::CONTENT_SECURITY_POLICY], "default-src 'none'");
        assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
        assert!(h.contains_key(header::STRICT_TRANSPORT_SECURITY));
        let mut dev = HeaderMap::new();
        Security::new(false, &[], vec![]).apply("/", None, &mut dev);
        assert!(!dev.contains_key(header::STRICT_TRANSPORT_SECURITY));
        assert!(dev.contains_key("permissions-policy"));
    }
}
