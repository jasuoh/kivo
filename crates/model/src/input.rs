//! Turning what the user typed into a URL that may be loaded in a content view.

/// Search URL prefix of the default search engine; the encoded query is appended.
pub const DEFAULT_SEARCH_URL: &str = "https://duckduckgo.com/?q=";

/// Resolves user input from `navigate`/`newTab` to a loadable URL.
///
/// The result is always an `http:`/`https:` URL or `about:blank` (trust rule of the bridge
/// contract):
/// - empty input → `about:blank`; `about:blank` stays;
/// - an `http(s)://` URL with a host and no whitespace stays (scheme lowercased);
/// - a bare host such as `example.org/path` gets `https://` (`localhost` and IPv4 get `http://`);
/// - anything else, including every other scheme, becomes a search with [`DEFAULT_SEARCH_URL`].
pub fn resolve_input(input: &str) -> String {
    let input = input.trim();
    if input.is_empty() || input.eq_ignore_ascii_case("about:blank") {
        return "about:blank".to_owned();
    }
    if input.chars().all(|c| !c.is_whitespace() && !c.is_control()) {
        for scheme in ["https", "http"] {
            let prefix_len = scheme.len() + 3;
            if input.len() > prefix_len
                && input.is_char_boundary(prefix_len)
                && input[..prefix_len].eq_ignore_ascii_case(&format!("{scheme}://"))
            {
                let rest = &input[prefix_len..];
                return if !authority(rest).is_empty() {
                    format!("{scheme}://{rest}")
                } else {
                    search_url(input)
                };
            }
        }
        if let Some(scheme) = bare_host_scheme(input) {
            return format!("{scheme}://{input}");
        }
    }
    search_url(input)
}

fn authority(rest: &str) -> &str {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    &rest[..end]
}

/// Scheme for input that looks like `host[:port][/path]`, or `None` if it does not.
fn bare_host_scheme(input: &str) -> Option<&'static str> {
    let authority = authority(input);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if let Some(port) = port
        && (port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
        return Some("http");
    }
    let labels: Vec<&str> = host.split('.').collect();
    let valid_labels = labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    let tld = labels.last().copied().unwrap_or_default();
    (valid_labels && tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic()))
        .then_some("https")
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

fn search_url(query: &str) -> String {
    let mut url = DEFAULT_SEARCH_URL.to_owned();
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
