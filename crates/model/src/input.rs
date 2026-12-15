//! Turning what the user typed into a URL that may be loaded in a content view.

/// Search URL prefix of the default search engine; the encoded query is appended.
pub const DEFAULT_SEARCH_URL: &str = "https://duckduckgo.com/?q=";

/// Resolves user input from `navigate`/`newTab` to a loadable URL.
///
/// The result is always an `http:`/`https:` URL or `about:blank` (trust rule of the bridge
/// contract):
/// - empty input → `about:blank`; `about:blank` stays;
/// - an `http(s)://` URL with a host (after userinfo and port) and no whitespace, control or
///   spoofing characters (bidi controls, zero-width characters) stays (scheme lowercased);
/// - a bare host such as `example.org/path` or `münchen.de` gets `https://` (`localhost`, IPv4
///   and bracketed IPv6 such as `[::1]:8080` get `http://`); a port above 65535 makes it a search;
/// - anything else, including every other scheme, becomes a search with [`DEFAULT_SEARCH_URL`].
pub fn resolve_input(input: &str) -> String {
    let input = input.trim();
    if input.is_empty() || input.eq_ignore_ascii_case("about:blank") {
        return "about:blank".to_owned();
    }
    if !has_unsafe_chars(input) {
        for scheme in ["https", "http"] {
            let prefix_len = scheme.len() + 3;
            if input.len() > prefix_len
                && input.is_char_boundary(prefix_len)
                && input[..prefix_len].eq_ignore_ascii_case(&format!("{scheme}://"))
            {
                let rest = &input[prefix_len..];
                return if has_host(authority(rest)) {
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

/// Whether a URL that did not come from [`resolve_input`] (a restored session) may be loaded:
/// `about:blank`, or `http(s)://` with a host and no whitespace, control or spoofing characters.
pub(crate) fn is_loadable_url(url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    if has_unsafe_chars(url) {
        return false;
    }
    ["https://", "http://"].iter().any(|prefix| {
        url.len() > prefix.len()
            && url.is_char_boundary(prefix.len())
            && url[..prefix.len()].eq_ignore_ascii_case(prefix)
            && has_host(authority(&url[prefix.len()..]))
    })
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

/// Whether the authority has a non-empty host once userinfo (`user@`) and port (`:80`) are gone.
fn has_host(authority: &str) -> bool {
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = if host_port.starts_with('[') {
        host_port.split_once(']').map_or(host_port, |(h, _)| h)
    } else {
        host_port.rsplit_once(':').map_or(host_port, |(h, _)| h)
    };
    !host.trim_start_matches('[').is_empty()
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
