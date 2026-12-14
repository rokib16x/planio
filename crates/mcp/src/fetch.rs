//! Server-side download for `upload_attachment`, with SSRF protection:
//! only `http`/`https`, no credentials in the URL, no proxies, every address
//! the host resolves to (and every redirect hop) must be a public unicast
//! address, a size cap enforced while streaming, and short timeouts.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use futures::StreamExt;
use reqwest::{
    Url,
    dns::{Addrs, Name, Resolve, Resolving},
};

/// At most this many redirects are followed.
const MAX_REDIRECTS: usize = 5;

/// A downloaded file.
#[derive(Debug)]
pub struct Fetched {
    /// A file name derived from the URL (or `Content-Disposition`).
    pub name: String,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

/// Is this an address the server may connect to on a user's behalf?
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let s = v6.segments();
            let unique_local = (s[0] & 0xfe00) == 0xfc00;
            let link_local = (s[0] & 0xffc0) == 0xfe80;
            let site_local = (s[0] & 0xffc0) == 0xfec0;
            let documentation = s[0] == 0x2001 && s[1] == 0x0db8;
            // NAT64 / IPv4-compatible forms could reach internal IPv4 hosts.
            let nat64 = s[0] == 0x0064 && s[1] == 0xff9b;
            let v4_compatible = s[..6].iter().all(|x| *x == 0);
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || unique_local
                || link_local
                || site_local
                || documentation
                || nat64
                || v4_compatible)
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let shared = o[0] == 100 && (64..=127).contains(&o[1]); // 100.64/10 CGNAT
    let benchmarking = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let reserved = o[0] >= 240;
    let this_network = o[0] == 0;
    let ietf = o[0] == 192 && o[1] == 0 && o[2] == 0;
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || shared
        || benchmarking
        || reserved
        || this_network
        || ietf)
}

/// DNS resolver that drops non-public addresses (so DNS rebinding can't point
/// a public name at an internal service: the checked address is the one used).
struct PublicOnlyResolver {
    allow_private: bool,
}

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_private = self.allow_private;
        Box::pin(async move {
            let host = name.as_str().to_owned();
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|a| allow_private || is_public_ip(a.ip()))
                .collect();
            if addrs.is_empty() {
                return Err(format!("{host} does not resolve to a public address").into());
            }
            let addrs: Addrs = Box::new(addrs.into_iter());
            Ok(addrs)
        })
    }
}

fn check_url(url: &Url, allow_private: bool) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https URLs can be fetched".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with credentials are not allowed".into());
    }
    match url.host() {
        None => Err("the URL has no host".into()),
        Some(url::Host::Ipv4(ip)) if !allow_private && !is_public_ip(IpAddr::V4(ip)) => {
            Err("private, loopback and link-local addresses are not allowed".into())
        }
        Some(url::Host::Ipv6(ip)) if !allow_private && !is_public_ip(IpAddr::V6(ip)) => {
            Err("private, loopback and link-local addresses are not allowed".into())
        }
        Some(url::Host::Domain(d))
            if !allow_private
                && (d.eq_ignore_ascii_case("localhost")
                    || d.to_ascii_lowercase().ends_with(".localhost")) =>
        {
            Err("localhost is not allowed".into())
        }
        _ => Ok(()),
    }
}

fn file_name(url: &Url, disposition: Option<&str>) -> String {
    let from_header = disposition.and_then(|d| {
        d.split(';').find_map(|part| {
            let part = part.trim();
            part.strip_prefix("filename=")
                .map(|v| v.trim_matches('"').to_owned())
        })
    });
    from_header
        .or_else(|| {
            url.path_segments()
                .and_then(|mut s| s.next_back().map(str::to_owned))
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.replace("%20", " ")
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect()
                })
        })
        .unwrap_or_else(|| "download".to_owned())
}

/// Download `url` (at most `max_bytes`). `allow_private` disables the address
/// checks (tests only).
pub async fn fetch(url: &str, max_bytes: usize, allow_private: bool) -> Result<Fetched, String> {
    let mut url = Url::parse(url).map_err(|_| "not a valid URL".to_owned())?;
    // reqwest is built without a bundled TLS provider: use ring (as sqlx does).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(PublicOnlyResolver { allow_private }))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent("Planio attachment fetcher")
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    for _ in 0..=MAX_REDIRECTS {
        check_url(&url, allow_private)?;
        let res = client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| format!("download failed: {}", e.without_url()))?;
        let status = res.status();
        if status.is_redirection() {
            let location = res
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("redirect without a Location")?;
            url = url
                .join(location)
                .map_err(|_| "invalid redirect".to_owned())?;
            continue;
        }
        if !status.is_success() {
            return Err(format!("download failed: HTTP {}", status.as_u16()));
        }
        if res.content_length().is_some_and(|n| n > max_bytes as u64) {
            return Err(format!("the file is larger than {max_bytes} bytes"));
        }
        let content_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let name = file_name(
            &url,
            res.headers()
                .get(reqwest::header::CONTENT_DISPOSITION)
                .and_then(|v| v.to_str().ok()),
        );
        let mut bytes = Vec::new();
        let mut stream = res.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("download failed: {}", e.without_url()))?;
            if bytes.len() + chunk.len() > max_bytes {
                return Err(format!("the file is larger than {max_bytes} bytes"));
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(Fetched {
            name,
            content_type,
            bytes,
        });
    }
    Err("too many redirects".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_classes() {
        for blocked in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public_ip(blocked.parse().unwrap()), "{blocked}");
        }
        for public in ["93.184.216.34", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(is_public_ip(public.parse().unwrap()), "{public}");
        }
    }

    #[test]
    fn urls() {
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(check_url(&u("https://example.com/a.png"), false).is_ok());
        assert!(check_url(&u("http://127.0.0.1/"), false).is_err());
        assert!(check_url(&u("http://[::1]/"), false).is_err());
        assert!(check_url(&u("http://localhost:3000/"), false).is_err());
        assert!(check_url(&u("file:///etc/passwd"), false).is_err());
        assert!(check_url(&u("https://u:p@example.com/"), false).is_err());
        assert_eq!(file_name(&u("https://x.test/a/b%20c.pdf"), None), "b c.pdf");
        assert_eq!(
            file_name(
                &u("https://x.test/"),
                Some("attachment; filename=\"r.txt\"")
            ),
            "r.txt"
        );
    }

    #[tokio::test]
    async fn refuses_loopback() {
        let err = fetch("http://127.0.0.1:9/x", 1024, false)
            .await
            .unwrap_err();
        assert!(err.contains("not allowed"), "{err}");
    }
}
