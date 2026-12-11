//! The internet for the node's MCP clients (the Chat, the harness):
//! `pom.fetch` reads a web page as text and `pom.web_search` searches the web
//! (DuckDuckGo's HTML results page, no key). Only public addresses: a host
//! that resolves to a loopback, private, link-local, carrier-grade NAT or
//! unique-local address is refused, on every redirect too, and the connection
//! goes to the address that was checked, so a name cannot be re-resolved to an
//! internal one in between.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use reqwest::header::{HeaderValue, CONTENT_TYPE, LOCATION, USER_AGENT};

const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REDIRECTS: usize = 5;
/// The most bytes of a page read.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// The default and the largest number of characters a fetch returns.
pub(crate) const DEFAULT_CHARS: usize = 20_000;
pub(crate) const MAX_CHARS: usize = 100_000;
const AGENT: &str = "Mozilla/5.0 (compatible; POM web tools)";
const SEARCH_URL: &str = "https://html.duckduckgo.com/html/";
const MAX_RESULTS: usize = 8;

/// Whether an address is one the internet reaches.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                // carrier-grade NAT (also Tailscale's addresses)
                || (a == 100 && (64..128).contains(&b))
                // benchmarking and reserved
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00 // unique local
                || (first & 0xffc0) == 0xfe80) // link local
        }
    }
}

/// The address to connect to for `url`, refused when it is not public.
async fn checked_address(url: &url::Url) -> Result<SocketAddr, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http and https URLs".into());
    }
    let host = url.host_str().ok_or("the URL has no host")?;
    let port = url.port_or_known_default().ok_or("the URL has no port")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| format!("cannot resolve {host}: {e}"))?
        .collect();
    let first = addresses
        .first()
        .copied()
        .ok_or(format!("{host} has no address"))?;
    if let Some(blocked) = addresses.iter().find(|a| !public(a.ip())) {
        return Err(format!(
            "{host} is an address inside a private network ({}); only public sites are fetched",
            blocked.ip()
        ));
    }
    Ok(first)
}

/// GET (or POST a form) following redirects by hand, each hop checked.
async fn get(
    start: &str,
    form: Option<&[(&str, &str)]>,
) -> Result<(String, String, Vec<u8>), String> {
    let mut url = url::Url::parse(start.trim()).map_err(|_| format!("not a URL: {start}"))?;
    let mut form = form;
    for _ in 0..=MAX_REDIRECTS {
        let address = checked_address(&url).await?;
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .connect_timeout(Duration::from_secs(10));
        if let Some(host) = url.host_str() {
            if host.parse::<IpAddr>().is_err() {
                builder = builder.resolve(host, address);
            }
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        let request = match form {
            Some(fields) => client.post(url.clone()).form(fields),
            None => client.get(url.clone()),
        };
        let response = request
            .header(USER_AGENT, HeaderValue::from_static(AGENT))
            .send()
            .await
            .map_err(|e| format!("could not reach {}: {e}", url.host_str().unwrap_or("")))?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("a redirect without a location")?;
            url = url.join(location).map_err(|_| "a redirect to a bad URL")?;
            form = None;
            continue;
        }
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut body = Vec::new();
        let mut stream = response;
        while let Some(chunk) = stream.chunk().await.map_err(|e| e.to_string())? {
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_BODY {
                body.truncate(MAX_BODY);
                break;
            }
        }
        if !status.is_success() {
            return Err(format!("{url} answered HTTP {}", status.as_u16()));
        }
        return Ok((url.to_string(), content_type, body));
    }
    Err(format!("more than {MAX_REDIRECTS} redirects"))
}

/// `pom.fetch`: the page as text (HTML turned into readable text), its final
/// URL and title, cut at `max_chars`.
pub(crate) async fn fetch(url: &str, max_chars: Option<usize>) -> Result<String, String> {
    let limit = max_chars.unwrap_or(DEFAULT_CHARS).clamp(500, MAX_CHARS);
    let (final_url, content_type, body) = get(url, None).await?;
    let text = String::from_utf8_lossy(&body);
    let (title, content) = if content_type.contains("html") || looks_like_html(&text) {
        (title_of(&text), html_to_text(&text))
    } else if content_type.starts_with("text/")
        || content_type.contains("json")
        || content_type.contains("xml")
        || content_type.is_empty()
    {
        (None, text.into_owned())
    } else {
        return Err(format!("{final_url} is {content_type}, not text"));
    };
    let total = content.chars().count();
    let mut out = format!("URL: {final_url}\n");
    if let Some(title) = title {
        out.push_str(&format!("Title: {title}\n"));
    }
    out.push('\n');
    out.extend(content.chars().take(limit));
    if total > limit {
        out.push_str(&format!(
            "\n\n[cut at {limit} of {total} characters; ask with a larger max_chars for more]"
        ));
    }
    Ok(out)
}

/// `pom.web_search`: the first results (title, URL, snippet) for `query`.
pub(crate) async fn search(query: &str) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("`query` is required".into());
    }
    let (_, _, body) = get(SEARCH_URL, Some(&[("q", query)])).await?;
    let results = parse_results(&String::from_utf8_lossy(&body));
    if results.is_empty() {
        return Err(
            "the search gave no results (the search page may have refused the request)".into(),
        );
    }
    Ok(results
        .iter()
        .enumerate()
        .map(|(i, (title, url, snippet))| format!("{}. {title}\n   {url}\n   {snippet}", i + 1))
        .collect::<Vec<_>>()
        .join("\n\n"))
}

fn looks_like_html(text: &str) -> bool {
    let head: String = text.chars().take(512).collect::<String>().to_lowercase();
    head.contains("<html") || head.contains("<!doctype html")
}

fn title_of(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let start = lower.find("<title")?;
    let open_end = lower[start..].find('>')? + start + 1;
    let end = lower[open_end..].find("</title>")? + open_end;
    let title = decode_entities(html[open_end..end].trim());
    (!title.is_empty()).then(|| collapse(&title))
}

/// Removes the elements whose text is not content, case-insensitively.
fn drop_elements(html: &str, names: &[&str]) -> String {
    let mut out = html.to_owned();
    for name in names {
        loop {
            let lower = out.to_lowercase();
            let Some(start) = lower.find(&format!("<{name}")) else {
                break;
            };
            let close = format!("</{name}>");
            let end = lower[start..]
                .find(&close)
                .map(|i| start + i + close.len())
                .unwrap_or(out.len());
            out.replace_range(start..end, " ");
        }
    }
    out
}

/// Readable text of an HTML page: no scripts, styles or tags; block elements
/// become line breaks; entities decoded; blank runs collapsed.
pub(crate) fn html_to_text(html: &str) -> String {
    let html = drop_elements(
        html,
        &["script", "style", "noscript", "svg", "head", "template"],
    );
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html.as_str();
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[open + 1..open + close]
            .trim_start_matches('/')
            .to_lowercase();
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if matches!(
            name.as_str(),
            "p" | "br"
                | "div"
                | "li"
                | "tr"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "ul"
                | "ol"
                | "table"
                | "blockquote"
                | "pre"
        ) {
            out.push('\n');
        } else if matches!(name.as_str(), "td" | "th") {
            out.push('\t');
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    let decoded = decode_entities(&out);
    let mut lines: Vec<String> = Vec::new();
    for line in decoded.lines() {
        let line = collapse(line);
        if line.is_empty() {
            if lines.last().is_some_and(|last| !last.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(line);
        }
    }
    lines.join("\n").trim().to_owned()
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find(';').filter(|&i| i <= 10);
        let decoded = end.and_then(|end| {
            let entity = &after[..end];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            ch.map(|ch| (ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The value of attribute `name` in one tag's text.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')? + at;
    Some(decode_entities(&tag[at..end]))
}

/// The real target of a DuckDuckGo result link (`//duckduckgo.com/l/?uddg=...`).
fn result_target(href: &str) -> String {
    let absolute = if href.starts_with("//") {
        format!("https:{href}")
    } else {
        href.to_owned()
    };
    url::Url::parse(&absolute)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "uddg")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap_or(absolute)
}

/// Title, URL and snippet of each result of DuckDuckGo's HTML page.
fn parse_results(html: &str) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut rest = html;
    while results.len() < MAX_RESULTS {
        let Some(at) = rest.find("class=\"result__a\"") else {
            break;
        };
        let tag_start = rest[..at].rfind('<').unwrap_or(at);
        let Some(tag_end) = rest[at..].find('>').map(|i| at + i) else {
            break;
        };
        let tag = &rest[tag_start..tag_end];
        let Some(close) = rest[tag_end..].find("</a>").map(|i| tag_end + i) else {
            break;
        };
        let title = collapse(&html_to_text(&rest[tag_end + 1..close]));
        let url = attribute(tag, "href")
            .map(|h| result_target(&h))
            .unwrap_or_default();
        rest = &rest[close..];
        let snippet = rest
            .find("class=\"result__snippet\"")
            .filter(|&i| rest[..i].find("class=\"result__a\"").is_none())
            .and_then(|i| {
                let open = rest[i..].find('>')? + i + 1;
                let end = rest[open..]
                    .find("</a>")
                    .or_else(|| rest[open..].find("</div>"))?
                    + open;
                Some(collapse(&html_to_text(&rest[open..end])))
            })
            .unwrap_or_default();
        if !url.is_empty() && !title.is_empty() {
            results.push((title, url, snippet));
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_pass() {
        for blocked in [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.10",
            "172.16.5.4",
            "169.254.1.1",
            "100.85.81.27",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(!public(blocked.parse().unwrap()), "{blocked}");
        }
        for open in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            assert!(public(open.parse().unwrap()), "{open}");
        }
    }

    #[tokio::test]
    async fn internal_hosts_and_other_schemes_are_refused() {
        assert!(fetch("http://127.0.0.1:8080/", None)
            .await
            .unwrap_err()
            .contains("private network"));
        assert!(fetch("http://localhost/", None)
            .await
            .unwrap_err()
            .contains("private network"));
        assert!(fetch("file:///etc/passwd", None)
            .await
            .unwrap_err()
            .contains("http"));
    }

    #[test]
    fn html_becomes_readable_text() {
        let html = "<html><head><title>A &amp; B</title><style>x{}</style></head><body><script>bad()</script><h1>Hello</h1><p>One&nbsp;two &#233;</p><ul><li>a</li><li>b</li></ul></body></html>";
        assert_eq!(title_of(html).as_deref(), Some("A & B"));
        let text = html_to_text(html);
        assert!(text.contains("Hello\n"));
        assert!(text.contains("One two é"));
        let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(lines, ["Hello", "One two é", "a", "b"], "{text}");
        assert!(!text.contains("bad()") && !text.contains("x{}"));
    }

    #[test]
    fn search_results_are_read_from_the_page() {
        let page = r#"<div class="result"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fnews&amp;rut=x">Example <b>News</b></a>
        <a class="result__snippet" href="x">Latest <b>headlines</b> today</a></div>
        <div class="result"><a rel="nofollow" class="result__a" href="https://other.org/">Other</a></div>"#;
        let results = parse_results(page);
        assert_eq!(results.len(), 2);
        assert_eq!(
            results[0],
            (
                "Example News".into(),
                "https://example.com/news".into(),
                "Latest headlines today".into()
            )
        );
        assert_eq!(results[1].1, "https://other.org/");
        assert_eq!(results[1].2, "");
    }
}
