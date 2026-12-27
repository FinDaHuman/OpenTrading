//! Network rules for web_fetch: http upgraded to https, no credentials in URLs, no private addresses (checked
//! on the resolved addresses, and the connection goes to exactly those), same-site redirects followed,
//! redirects to another host reported back to the model.

use async_trait::async_trait;
use futures::StreamExt;
use ot_base::js;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const MAX_URL_CHARS: usize = 2000;
const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
pub const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0 Safari/537.36";

#[derive(Clone, Debug)]
pub struct Call {
    pub url: Url,
    pub headers: Vec<(&'static str, String)>,
    /// A JSON body, sent with POST.
    pub json: Option<Value>,
    /// Connect to these addresses only, and follow no redirect.
    pub pinned: Option<Vec<IpAddr>>,
}

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

#[async_trait]
pub trait Http: Send + Sync {
    /// The addresses of a host; none when it has none.
    async fn resolve(&self, host: &str) -> Option<Vec<IpAddr>>;

    async fn send(&self, call: Call) -> Result<Answer, String>;
}

#[derive(Default)]
pub struct Network(OnceLock<reqwest::Client>);

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        // DuckDuckGo answers this client with a challenge page over HTTP/2, and with results over HTTP/1.1.
        .http1_only()
        .connect_timeout(Duration::from_secs(20))
}

/// The reason, which reqwest hides one or two levels down, without the address: a query can hold a key.
fn reason(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(inner) = source {
        text = format!("{text}: {inner}");
        source = inner.source();
    }
    text
}

#[async_trait]
impl Http for Network {
    async fn resolve(&self, host: &str) -> Option<Vec<IpAddr>> {
        let found = tokio::net::lookup_host((host, 443)).await.ok()?;
        Some(found.map(|a| a.ip()).collect::<Vec<_>>()).filter(|list| !list.is_empty())
    }

    async fn send(&self, call: Call) -> Result<Answer, String> {
        let own;
        let client = match (&call.pinned, call.url.host_str()) {
            (Some(addresses), Some(host)) => {
                let addresses: Vec<SocketAddr> = addresses.iter().map(|a| SocketAddr::new(*a, 0)).collect();
                let pinned = builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .resolve_to_addrs(host, &addresses);
                own = pinned.build().map_err(reason)?;
                &own
            }
            _ => match self.0.get() {
                Some(shared) => shared,
                None => {
                    let shared = builder().build().map_err(reason)?;
                    self.0.get_or_init(|| shared)
                }
            },
        };
        let mut request = match &call.json {
            Some(body) => client.post(call.url).json(body),
            None => client.get(call.url),
        };
        for (name, value) in call.headers {
            request = request.header(name, value);
        }
        let response = request.send().await.map_err(reason)?;
        let text = |v: &reqwest::header::HeaderValue| String::from_utf8_lossy(v.as_bytes()).into_owned();
        let mut answer = Answer {
            status: response.status().as_u16(),
            headers: response
                .headers()
                .iter()
                .map(|(n, v)| (n.as_str().to_owned(), text(v)))
                .collect(),
            body: Vec::new(),
        };
        if response.status().is_redirection() {
            return Ok(answer);
        }
        // A larger body is an error rather than a silent cut.
        let max = MAX_BYTES / 1024 / 1024;
        if let Some(size) = response.content_length().filter(|size| *size > MAX_BYTES as u64) {
            return Err(format!(
                "The page is too large ({}MB > {max}MB).",
                size.div_ceil(1024 * 1024)
            ));
        }
        let mut chunks = response.bytes_stream();
        while let Some(chunk) = chunks.next().await {
            answer.body.extend_from_slice(&chunk.map_err(reason)?);
            if answer.body.len() > MAX_BYTES {
                return Err(format!("The page is too large (> {max}MB)."));
            }
        }
        Ok(answer)
    }
}

/// Loopback, private, link-local, CGNAT, multicast and reserved ranges.
fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            matches!(a, 0 | 10 | 127 | 224..)
                || (a == 100 && (64..128).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..32).contains(&b))
                || (a == 192 && b == 168)
                || (a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            // An IPv4 address inside an IPv6 one: mapped, or behind NAT64.
            let inner = ip.to_ipv4_mapped().or_else(|| {
                let nat64 = s[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
                nat64.then(|| Ipv4Addr::from((u32::from(s[6]) << 16) | u32::from(s[7])))
            });
            inner.is_some_and(|v4| is_private(v4.into()))
                || ip.is_loopback()
                || ip.is_unspecified()
                || s[0] & 0xfe00 == 0xfc00
                || s[0] & 0xffc0 == 0xfe80
                || s[0] & 0xff00 == 0xff00
        }
    }
}

fn ip_of(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

/// Local by its name alone.
fn is_private_host(host: &str) -> bool {
    let host = host.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    host == "localhost"
        || [".localhost", ".local", ".internal"]
            .iter()
            .any(|s| host.ends_with(s))
        || ip_of(host).is_some_and(is_private)
}

/// The addresses to connect to; refused when the name or any address is private.
async fn public_addresses(http: &dyn Http, host: &str) -> Result<Vec<IpAddr>, String> {
    if is_private_host(host) {
        return Err("Local addresses (localhost, LAN) are not fetched.".into());
    }
    if let Some(ip) = ip_of(host) {
        return Ok(vec![ip]);
    }
    let found = http
        .resolve(host)
        .await
        .ok_or_else(|| format!("Could not resolve the domain {host}."))?;
    if found.iter().any(|ip| is_private(*ip)) {
        return Err(format!(
            "The domain {host} points to a local address; not fetched."
        ));
    }
    Ok(found)
}

/// A URL the model gave: https, no credentials, a real host.
pub fn check_url(raw: &str) -> Result<Url, String> {
    if js::len(raw) > MAX_URL_CHARS {
        return Err(format!("The URL is longer than {MAX_URL_CHARS} characters."));
    }
    let mut url = Url::parse(raw).map_err(|_| format!("Invalid URL: {}", js::head(raw, 200)))?;
    if url.scheme() == "http" {
        let _ = url.set_scheme("https");
    }
    if url.scheme() != "https" {
        return Err("Only http(s) can be fetched.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("The URL must not contain a username or password.".into());
    }
    let host = url.host_str().unwrap_or_default();
    if !host.contains('.') {
        return Err(format!("Invalid domain: {host}"));
    }
    Ok(url)
}

/// The same site, ignoring www.
fn same_site(a: &Url, b: &Url) -> bool {
    let host = |u: &Url| {
        let host = u.host_str().unwrap_or_default().to_lowercase();
        host.strip_prefix("www.").map(str::to_owned).unwrap_or(host)
    };
    host(a) == host(b) && a.scheme() == b.scheme() && a.port() == b.port()
}

pub enum Fetched {
    Page {
        url: Url,
        answer: Answer,
    },
    /// To another host: the model decides.
    Redirect {
        to: Url,
        status: u16,
    },
}

/// GET a public URL. Same-site redirects are followed, each hop checked again. A Cloudflare challenge on the
/// browser's name is tried once more with a plain one.
pub async fn fetch_public(http: &dyn Http, start: &Url) -> Result<Fetched, String> {
    let mut url = start.clone();
    for hop in 0.. {
        let addresses = public_addresses(http, url.host_str().unwrap_or_default()).await?;
        let get = |agent: &str| {
            let headers = vec![
                ("user-agent", agent.to_owned()),
                ("accept", "text/markdown;q=1.0, text/html;q=0.9, application/pdf;q=0.8, text/plain;q=0.8, */*;q=0.1".into()),
                ("accept-language", "vi,en;q=0.8".into()),
            ];
            http.send(Call {
                url: url.clone(),
                headers,
                json: None,
                pinned: Some(addresses.clone()),
            })
        };
        let mut answer = get(BROWSER).await?;
        if answer.status == 403 && answer.header("cf-mitigated") == Some("challenge") {
            answer = get("OpenTrading/0.8 (+market-research)").await?;
        }
        let location = answer
            .header("location")
            .filter(|_| (300..400).contains(&answer.status));
        let Some(location) = location else {
            return Ok(Fetched::Page { url, answer });
        };
        let mut next = url
            .join(location)
            .map_err(|_| "The page redirects to an invalid address.")?;
        if next.scheme() == "http" {
            let mut secure = next.clone();
            if secure.set_scheme("https").is_ok() && same_site(&secure, &url) {
                next = secure;
            }
        }
        if !matches!(next.scheme(), "http" | "https") {
            return Err("The page redirects to a non-http(s) address.".into());
        }
        if !same_site(&next, &url) {
            return Ok(Fetched::Redirect {
                to: next,
                status: answer.status,
            });
        }
        if hop >= MAX_REDIRECTS {
            break;
        }
        url = next;
    }
    Err(format!("Too many redirects (> {MAX_REDIRECTS})."))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::testing::{answer, bench};
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/tools/web/net";
        check_plain(module, "isPrivateAddress", |a| {
            ip_of(a[0].as_str().unwrap()).is_some_and(is_private).into()
        });
        check_plain(module, "isPrivateHost", |a| {
            is_private_host(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "checkUrl", |a| match check_url(a[0].as_str().unwrap()) {
            Ok(url) => url.as_str().into(),
            Err(why) => serde_json::json!({ "throws": why }),
        });
        for private in [
            "64:ff9b::a00:5",
            "::ffff:10.0.0.1",
            "fd00::1",
            "fe80::1",
            "169.254.169.254",
        ] {
            assert!(is_private_host(private), "{private}");
        }
        assert!(
            is_private_host("LOCALHOST.")
                && !is_private_host("fc-bank.vn")
                && !is_private_host("2606:4700::1111")
        );
        assert_eq!(check_url("http://127.1/a").unwrap().host_str(), Some("127.0.0.1"));
    }

    #[tokio::test]
    async fn redirects_stay_on_the_site() {
        let b = bench(None, &[], |call| {
            let to = match call.url.path() {
                "/a" => "http://www.a.vn/b",
                "/b" => "/c",
                "/ngoai" => "https://b.vn/x",
                "/vong" => "/vong",
                "/file" => "file:///etc/passwd",
                "/chan" if call.headers[0].1 == BROWSER => {
                    let mut blocked = answer(403, "text/html", "");
                    blocked.headers.push(("cf-mitigated".into(), "challenge".into()));
                    return (Duration::ZERO, Ok(blocked));
                }
                _ => return (Duration::ZERO, Ok(answer(200, "text/plain", "đây"))),
            };
            let mut moved = answer(302, "", "");
            moved.headers.push(("location".into(), to.into()));
            (Duration::ZERO, Ok(moved))
        });
        let get = async |url: &str| fetch_public(&*b.web.http, &check_url(url).unwrap()).await;
        assert!(
            matches!(get("https://a.vn/a").await, Ok(Fetched::Page { url, .. }) if url.as_str() == "https://www.a.vn/c")
        );
        assert!(
            matches!(get("https://a.vn/ngoai").await, Ok(Fetched::Redirect { to, status: 302 }) if to.as_str() == "https://b.vn/x")
        );
        assert!(
            matches!(get("https://a.vn/chan").await, Ok(Fetched::Page { answer, .. }) if answer.status == 200)
        );
        let before = b.sent.lock().unwrap().len();
        assert!(
            get("https://a.vn/vong")
                .await
                .is_err_and(|e| e.contains("Too many redirects"))
        );
        assert_eq!(b.sent.lock().unwrap().len() - before, MAX_REDIRECTS + 1);
        assert!(
            get("https://a.vn/file")
                .await
                .is_err_and(|e| e.contains("non-http"))
        );
        let before = b.sent.lock().unwrap().len();
        assert!(
            get("https://noi-bo.a.vn/")
                .await
                .is_err_and(|e| e.contains("points to a local address"))
        );
        assert!(get("https://10.0.0.1/").await.is_err());
        assert_eq!(b.sent.lock().unwrap().len(), before);
        assert_eq!(
            b.sent.lock().unwrap()[0].pinned.as_ref().unwrap()[0].to_string(),
            "93.184.216.34"
        );
    }
}
