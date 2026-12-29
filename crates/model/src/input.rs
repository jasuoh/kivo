//! Turning what the user typed into a URL that may be loaded in a content view.

use serde::{Deserialize, Serialize};

/// The search engines the user can choose from (#11).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchEngine {
    #[default]
    DuckDuckGo,
    Startpage,
    Brave,
    Kagi,
    Google,
}

impl SearchEngine {
    pub const ALL: [Self; 5] = [
        Self::DuckDuckGo,
        Self::Startpage,
        Self::Brave,
        Self::Kagi,
        Self::Google,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::DuckDuckGo => "DuckDuckGo",
            Self::Startpage => "Startpage",
            Self::Brave => "Brave Search",
            Self::Kagi => "Kagi",
            Self::Google => "Google",
        }
    }

    /// The URL that searches for `query`.
    pub fn search_url(self, query: &str) -> String {
        let mut url = match self {
            Self::DuckDuckGo => "https://duckduckgo.com/?q=",
            Self::Startpage => "https://www.startpage.com/sp/search?query=",
            Self::Brave => "https://search.brave.com/search?q=",
            Self::Kagi => "https://kagi.com/search?q=",
            Self::Google => "https://www.google.com/search?q=",
        }
        .to_owned();
        for byte in query.bytes() {
            match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    url.push(byte as char)
                }
                b' ' => url.push('+'),
                _ => url.push_str(&format!("%{byte:02X}")),
            }
        }
        url
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Resolves user input from `navigate`/`newTab` to a loadable URL.
///
/// The result is always an `http:`/`https:` URL or `about:blank` (trust rule of the bridge
/// contract). URLs are parsed with the WHATWG URL Standard (the rules Chromium uses) and stored
/// serialized, so the host the model sees is the host Chromium loads:
/// - empty input → `about:blank`; `about:blank` stays;
/// - an `http(s)://` URL with a non-empty authority that parses with a host and has no
///   whitespace, control or spoofing characters (bidi controls, zero-width characters) is kept in
///   serialized form (scheme and host lowercased, IDN hosts in punycode, default port dropped, an
///   empty path serialized as `/`, non-ASCII path, query and fragment percent-encoded);
/// - a bare host such as `example.org/path` or `münchen.de` gets `https://` (`localhost`, IPv4
///   and bracketed IPv6 such as `[::1]:8080` get `http://`); a port above 65535 makes it a search;
/// - anything else, including every other scheme, becomes a search with `engine`.
pub fn resolve_input(input: &str, engine: SearchEngine) -> String {
    let input = input.trim();
    if input.is_empty() || input.eq_ignore_ascii_case("about:blank") {
        return "about:blank".to_owned();
    }
    if has_http_prefix(input) {
        return explicit_http(input).unwrap_or_else(|| engine.search_url(input));
    }
    if !has_unsafe_chars(input)
        && let Some(scheme) = bare_host_scheme(input)
        && let Some(url) = parse_http(&format!("{scheme}://{input}"))
    {
        return url;
    }
    engine.search_url(input)
}

/// The WHATWG origin of `url` (`scheme://host[:port]`, punycode host, no user info, path,
/// query or fragment); a URL with an opaque origin (`about:blank`) or that does not parse is
/// returned whole. Two tabs show the same site exactly when their origins are equal.
pub fn origin(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) if parsed.origin().is_tuple() => parsed.origin().ascii_serialization(),
        _ => url.to_owned(),
    }
}

/// The site of an `http(s)` page for which blocking can be turned off: its host without `www.`, on
/// any port. Other subdomains are sites of their own.
pub fn shield_site(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let host = url
        .host_str()
        .filter(|_| url.scheme().starts_with("http"))?;
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

/// A URL that did not come from [`resolve_input`] (a restored session, an address a page
/// committed) in serialized form, if it may be loaded: `about:blank`, or an `http(s)://` URL that
/// [`resolve_input`] would keep. Never a search: anything else is `None`.
pub fn loadable_url(url: &str) -> Option<String> {
    if url == "about:blank" {
        return Some(url.to_owned());
    }
    explicit_http(url)
}

/// Whether `s` starts with `http://` or `https://` (ASCII case-insensitive).
fn has_http_prefix(s: &str) -> bool {
    ["http://", "https://"].iter().any(|p| {
        s.get(..p.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(p))
    })
}

/// The serialized URL if `s` is an `http(s)://` URL with a non-empty authority (`https:///x` is
/// a typo, not the host `x`), a host, and no whitespace, control or spoofing characters.
fn explicit_http(s: &str) -> Option<String> {
    if !has_http_prefix(s) || has_unsafe_chars(s) {
        return None;
    }
    let rest = &s[s.find("//")? + 2..];
    if rest.is_empty() || rest.starts_with(['/', '\\']) {
        return None;
    }
    parse_http(s)
}

/// The serialized URL if `s` parses (WHATWG) as an `http(s)` URL with a non-empty host.
fn parse_http(s: &str) -> Option<String> {
    let url = url::Url::parse(s).ok()?;
    let has_host = url.host_str().is_some_and(|h| !h.is_empty());
    (matches!(url.scheme(), "http" | "https") && has_host).then(|| url.into())
}

/// Whitespace, control characters, and the invisible format characters that can make a URL look
/// like another one: bidi controls (U+200E, U+200F, U+202A–U+202E, U+2066–U+2069) and
/// zero-width characters (U+200B–U+200D, U+FEFF).
fn has_unsafe_chars(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
    })
}

fn authority(rest: &str) -> &str {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    &rest[..end]
}

/// Scheme for input that looks like `host[:port][/path]`, or `None` if it does not.
fn bare_host_scheme(input: &str) -> Option<&'static str> {
    let authority = authority(input);
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => {
            let (ipv6, after) = rest.split_once(']')?;
            ipv6.parse::<std::net::Ipv6Addr>().ok()?;
            let host = &authority[..ipv6.len() + 2];
            match after {
                "" => (host, None),
                _ => (host, Some(after.strip_prefix(':')?)),
            }
        }
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    if let Some(port) = port
        && (!port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err())
    {
        return None;
    }
    if host.starts_with('[') || host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some("http");
    }
    let labels: Vec<&str> = host.split('.').collect();
    let valid_labels = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
    let tld = labels.last().copied().unwrap_or_default();
    (valid_labels && tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic))
        .then_some("https")
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

/// Whether a serialized URL is an `http:` or `https:` page (what history and bookmarks keep).
pub fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}
