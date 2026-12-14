//! Fetching untrusted URLs without server-side request forgery.
//!
//! [`fetch`] only talks to public addresses:
//! - `http`/`https` URLs without credentials, on port 80, 443 or ≥ 1024;
//! - the host is resolved by our own resolver, which refuses names that
//!   resolve to any private, loopback, link-local (incl. cloud metadata
//!   `169.254.169.254`), CGNAT, multicast, documentation or otherwise reserved
//!   address (IPv4 and IPv6, incl. IPv4-mapped/NAT64 forms); the connection uses
//!   exactly the checked addresses, so DNS rebinding between check and connect
//!   is not possible; IP-literal hosts are checked the same way;
//! - redirects are followed by hand (at most [`FetchLimits::max_redirects`]),
//!   each hop checked again;
//! - no proxies from the environment; a total timeout; the body is read up
//!   to [`FetchLimits::max_bytes`].

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, OnceLock},
    time::Duration,
};

use bytes::Bytes;
use futures::StreamExt;
use reqwest::{
    Client, StatusCode,
    dns::{Addrs, Name, Resolve, Resolving},
    header,
};
use url::Url;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct FetchLimits {
    pub max_bytes: usize,
    pub timeout: Duration,
    pub max_redirects: usize,
    /// When `true`, a body larger than `max_bytes` is truncated (HTML for a
    /// preview); otherwise it is an error (images).
    pub truncate: bool,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            max_bytes: 1024 * 1024,
            timeout: Duration::from_secs(8),
            max_redirects: 5,
            truncate: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Fetched {
    /// The URL that answered (after redirects).
    pub url: Url,
    pub status: StatusCode,
    pub content_type: String,
    pub body: Bytes,
}

/// Addresses a fetch may connect to. `allow` (tests only) admits specific
/// addresses that would otherwise be refused.
#[derive(Clone, Default)]
pub struct Policy {
    pub allow: Option<Arc<dyn Fn(IpAddr) -> bool + Send + Sync>>,
}

impl std::fmt::Debug for Policy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Policy")
            .field("allow", &self.allow.is_some())
            .finish()
    }
}

impl Policy {
    fn permits(&self, ip: IpAddr) -> bool {
        !is_forbidden_ip(ip) || self.allow.as_ref().is_some_and(|a| a(ip))
    }
}

/// True for every address a server-side fetch must never reach.
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => forbidden_v4(v4),
        IpAddr::V6(v6) => forbidden_v6(v6),
    }
}

fn forbidden_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || a == 0
        || a >= 240 // reserved
        || (a == 100 && (64..128).contains(&b)) // CGNAT (incl. Alibaba metadata 100.100.100.200)
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || (a == 192 && b == 88 && c == 99) // 6to4 relay anycast
}

fn forbidden_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return forbidden_v4(v4);
    }
    let seg = ip.segments();
    // NAT64 (64:ff9b::/96) and IPv4-compatible (::a.b.c.d) embed an IPv4 address.
    if (seg[0] == 0x64 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0]) || seg[..6] == [0; 6] {
        let v4 = Ipv4Addr::new(
            (seg[6] >> 8) as u8,
            seg[6] as u8,
            (seg[7] >> 8) as u8,
            seg[7] as u8,
        );
        if seg[..6] == [0; 6] && (ip.is_unspecified() || ip.is_loopback()) {
            return true;
        }
        return forbidden_v4(v4);
    }
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // unique local (fd00:ec2::254 metadata too)
        || (seg[0] & 0xffc0) == 0xfe80 // link-local
        || (seg[0] & 0xffc0) == 0xfec0 // site-local (deprecated)
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // documentation
        || (seg[0] == 0x2001 && seg[1] < 0x0200) // TEREDO, benchmarking, ORCHID…
        || seg[0] == 0x2002 // 6to4 (embeds arbitrary IPv4)
        || (seg[0] == 0x0100 && seg[1..4] == [0, 0, 0]) // discard-only
}

struct GuardedResolver {
    policy: Policy,
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.policy.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if addrs.is_empty() {
                return Err(format!("{host} does not resolve").into());
            }
            // Refuse the name if any answer is private: an attacker controls
            // which of several answers a client would pick.
            if let Some(bad) = addrs.iter().find(|a| !policy.permits(a.ip())) {
                return Err(format!("{host} resolves to a blocked address ({})", bad.ip()).into());
            }
            let out: Addrs = Box::new(addrs.into_iter());
            Ok(out)
        })
    }
}

fn client(policy: &Policy, timeout: Duration) -> Result<Client> {
    Client::builder()
        .dns_resolver(Arc::new(GuardedResolver {
            policy: policy.clone(),
        }))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(4).min(timeout))
        .timeout(timeout)
        .user_agent("Mozilla/5.0 (compatible; PlanioLinkPreview/1.0; +https://github.com/planio)")
        .build()
        .map_err(|e| Error::Internal(format!("http client: {e}")))
}

/// An HTTP client that only connects to addresses `policy` permits (guarded
/// resolver, no redirects, no proxies), for other server-side requests to
/// user-supplied URLs (outgoing webhooks). Call [`check_url`] before each
/// request.
pub fn guarded_client(policy: &Policy, timeout: Duration) -> Result<Client> {
    client(policy, timeout)
}

/// Check a URL before requesting it (scheme, credentials, port, IP literal).
pub fn check_url(url: &Url, policy: &Policy) -> Result<()> {
    let bad = |m: &str| Error::Invalid(format!("this link can't be fetched: {m}"));
    if !matches!(url.scheme(), "http" | "https") {
        return Err(bad("only http and https links are supported"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("links with credentials are not supported"));
    }
    let port = url.port_or_known_default().unwrap_or(0);
    if !(port == 80 || port == 443 || port >= 1024) {
        return Err(bad("port not allowed"));
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) if !policy.permits(IpAddr::V4(ip)) => Err(bad("private address")),
        Some(url::Host::Ipv6(ip)) if !policy.permits(IpAddr::V6(ip)) => Err(bad("private address")),
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            // Resolved and checked anyway; refuse obvious internal names early.
            if d == "localhost"
                || d.ends_with(".localhost")
                || d.ends_with(".internal")
                || d.ends_with(".local")
            {
                return Err(bad("private address"));
            }
            Ok(())
        }
        None => Err(bad("no host")),
        _ => Ok(()),
    }
}

/// Fetch `url` with the default policy.
pub async fn fetch(url: &str, limits: &FetchLimits) -> Result<Fetched> {
    fetch_with(url, limits, &Policy::default()).await
}

/// Fetch `url` (GET) under `policy`; see the module docs.
pub async fn fetch_with(url: &str, limits: &FetchLimits, policy: &Policy) -> Result<Fetched> {
    static DEFAULT: OnceLock<Client> = OnceLock::new();
    let custom;
    let http = if policy.allow.is_none() && limits.timeout == FetchLimits::default().timeout {
        match DEFAULT.get() {
            Some(c) => c,
            None => {
                let c = client(policy, limits.timeout)?;
                DEFAULT.get_or_init(|| c)
            }
        }
    } else {
        custom = client(policy, limits.timeout)?;
        &custom
    };
    let mut current =
        Url::parse(url.trim()).map_err(|_| Error::Invalid("not a valid link".into()))?;
    let fetch_err = |e: reqwest::Error| {
        let mut msg = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            msg = format!("{msg}: {s}");
            src = s.source();
        }
        Error::Invalid(format!("the link could not be fetched ({msg})"))
    };
    for hop in 0..=limits.max_redirects {
        check_url(&current, policy)?;
        let res = http
            .get(current.clone())
            .header(
                header::ACCEPT,
                "text/html,application/xhtml+xml,image/*;q=0.9,*/*;q=0.5",
            )
            .send()
            .await
            .map_err(fetch_err)?;
        let status = res.status();
        if status.is_redirection() {
            let Some(loc) = res
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err(Error::Invalid("redirect without a location".into()));
            };
            if hop == limits.max_redirects {
                return Err(Error::Invalid("too many redirects".into()));
            }
            current = current
                .join(loc)
                .map_err(|_| Error::Invalid("invalid redirect".into()))?;
            continue;
        }
        let content_type = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if let Some(len) = res.content_length()
            && len as usize > limits.max_bytes
            && !limits.truncate
        {
            return Err(Error::Invalid("the linked file is too large".into()));
        }
        let mut body = Vec::new();
        let mut stream = res.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(fetch_err)?;
            if body.len() + chunk.len() > limits.max_bytes {
                if limits.truncate {
                    body.extend_from_slice(&chunk[..limits.max_bytes - body.len()]);
                    break;
                }
                return Err(Error::Invalid("the linked file is too large".into()));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(Fetched {
            url: current,
            status,
            content_type,
            body: body.into(),
        });
    }
    Err(Error::Invalid("too many redirects".into()))
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[test]
    fn blocks_private_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.100.200",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(is_forbidden_ip(ip.parse().unwrap()), "{ip} must be blocked");
        }
        for ip in [
            "93.184.215.14",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "8.8.8.8",
        ] {
            assert!(
                !is_forbidden_ip(ip.parse().unwrap()),
                "{ip} must be allowed"
            );
        }
    }

    #[test]
    fn checks_urls() {
        let p = Policy::default();
        let c = |u: &str| check_url(&Url::parse(u).unwrap(), &p);
        assert!(c("https://example.com/x").is_ok());
        assert!(c("http://example.com:8080/x").is_ok());
        for u in [
            "file:///etc/passwd",
            "ftp://example.com/",
            "http://user:pw@example.com/",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://localhost:8080/",
            "http://example.com:22/",
            "gopher://example.com/",
        ] {
            assert!(c(u).is_err(), "{u} must be refused");
        }
    }

    /// A tiny HTTP server answering every request with `response`.
    async fn serve(response: String) -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    return;
                };
                let response = response.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(response.as_bytes()).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        addr
    }

    fn only(addr: SocketAddr) -> Policy {
        Policy {
            allow: Some(Arc::new(move |ip| ip == addr.ip())),
        }
    }

    #[tokio::test]
    async fn refuses_private_targets_and_redirects() {
        let limits = FetchLimits::default();
        // Direct requests to private addresses.
        for u in [
            "http://127.0.0.1:9/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]:8080/",
            "http://localhost:3000/",
        ] {
            assert!(fetch(u, &limits).await.is_err(), "{u}");
        }
        // A (test-allowed) server that redirects to the metadata service and to
        // localhost by name: every hop is checked.
        let ok = serve(
            "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 26\r\n\r\n<title>Hello there</title>"
                .into(),
        )
        .await;
        let res = fetch_with(&format!("http://{ok}/"), &limits, &only(ok))
            .await
            .unwrap();
        assert_eq!(res.status, 200);
        assert!(res.content_type.starts_with("text/html"));
        for target in [
            "http://169.254.169.254/latest/meta-data/".to_owned(),
            "http://10.0.0.1/".to_owned(),
            "http://localhost:1/".to_owned(),
            "http://[fd00::1]/".to_owned(),
        ] {
            let redirect = serve(format!(
                "HTTP/1.1 302 Found\r\nlocation: {target}\r\ncontent-length: 0\r\n\r\n"
            ))
            .await;
            let err = fetch_with(&format!("http://{redirect}/"), &limits, &only(redirect)).await;
            assert!(err.is_err(), "redirect to {target} must be refused");
        }
        // Redirect loops end.
        let looping =
            serve("HTTP/1.1 302 Found\r\nlocation: /again\r\ncontent-length: 0\r\n\r\n".into())
                .await;
        assert!(
            fetch_with(&format!("http://{looping}/"), &limits, &only(looping))
                .await
                .is_err()
        );
        // Size limits.
        let big = serve(format!(
            "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 5000\r\n\r\n{}",
            "x".repeat(5000)
        ))
        .await;
        let strict = FetchLimits {
            max_bytes: 1000,
            truncate: false,
            ..FetchLimits::default()
        };
        assert!(
            fetch_with(&format!("http://{big}/"), &strict, &only(big))
                .await
                .is_err()
        );
        let lax = FetchLimits {
            max_bytes: 1000,
            ..FetchLimits::default()
        };
        let cut = fetch_with(&format!("http://{big}/"), &lax, &only(big))
            .await
            .unwrap();
        assert_eq!(cut.body.len(), 1000);
    }
}
