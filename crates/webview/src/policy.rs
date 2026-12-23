//! Pure Trust rules from `docs/contracts/bridge.md` that the CEF handlers apply: which URLs a
//! page may navigate to and how page-supplied text is cleaned before it leaves the crate.

use url::Url;

/// Longest title passed on, in characters (Trust: "caps title length").
pub const TITLE_MAX_CHARS: usize = 300;
/// Longest tooltip or status text passed on, in characters.
pub const TEXT_MAX_CHARS: usize = 1000;
/// Largest favicon passed on, in bytes of PNG.
pub const FAVICON_MAX_BYTES: usize = 64 * 1024;
/// Largest favicon edge requested from CEF, in pixels.
pub const FAVICON_MAX_EDGE: u32 = 64;

/// Origin of Chromium's built-in PDF viewer extension, which renders PDFs in a subframe.
const PDF_VIEWER: &str = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/";

fn is_about(url: &Url, path: &str) -> bool {
    url.scheme() == "about" && url.path() == path
}

/// Whether the main frame may navigate to `url`: `http:` or `https:` with a host, or
/// `about:blank`. Everything else (`file:`, `data:`, `javascript:`, `chrome:`, `devtools:`,
/// `view-source:`, external protocols, ...) is cancelled.
pub fn top_level_allowed(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    match url.scheme() {
        "http" | "https" => url.host_str().is_some_and(|h| !h.is_empty()),
        _ => is_about(&url, "blank"),
    }
}

/// Whether a subframe may navigate to `url`: everything a main frame may, plus the schemes real
/// pages need in frames (`about:srcdoc`, `blob:`, `data:` and the built-in PDF viewer).
pub fn subframe_allowed(url: &str) -> bool {
    if top_level_allowed(url) || url.starts_with(PDF_VIEWER) {
        return true;
    }
    Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "blob" | "data") || is_about(&u, "srcdoc"))
}

/// Whether a navigation to `url` may go ahead. `main_frame` is `None` when CEF gave no frame:
/// then the stricter main-frame rule applies (fail closed).
pub fn navigation_allowed(main_frame: Option<bool>, url: &str) -> bool {
    if main_frame.unwrap_or(true) {
        top_level_allowed(url)
    } else {
        subframe_allowed(url)
    }
}

/// Whether a page may open this kind of file dialog: files only, no folders and no writing to a
/// file the page asks for.
pub fn file_dialog_allowed(mode: cef::FileDialogMode) -> bool {
    mode == cef::FileDialogMode::OPEN || mode == cef::FileDialogMode::OPEN_MULTIPLE
}

/// Whether a page may open a popup to `url`: only after a user gesture, and only to a URL that
/// follows the page-URL rule.
pub fn popup_allowed(user_gesture: bool, url: &str) -> bool {
    user_gesture && page_url(url).is_some()
}

/// Whether CEF may destroy a page's browser when asked to close it. Our own closes
/// ([`crate::Page::close`], shutdown) always may. A page's own `window.close()` may close only a
/// tab a page opened (popup or link opened in a new tab); every other tab stays open
/// (`docs/contracts/bridge.md`, Trust).
pub fn close_allowed(requested_by_app: bool, opened_by_page: bool) -> bool {
    requested_by_app || opened_by_page
}

/// Whether the tab may show a sign-in (HTTP authentication) for a request to `asking`: only for
/// the origin of the page on screen or of the address its main frame is loading (`target`, empty
/// if none). A frame, image or request of another site gets none: next to a page the user
/// trusts, its question would look like one of that page.
pub fn sign_in_allowed(asking: &str, page: &str, target: &str) -> bool {
    let origin = |url: &str| Url::parse(url).ok().map(|u| u.origin());
    let Some(asking) = origin(asking).filter(|o| o.is_tuple()) else {
        return false;
    };
    [page, target]
        .into_iter()
        .any(|url| origin(url).as_ref() == Some(&asking))
}

/// The proxy that asks for a sign-in, as a URL whose origin names it.
pub fn proxy_url(host: &str, port: i32) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("http://[{host}]:{port}")
    } else {
        format!("http://{host}:{port}")
    }
}

/// A URL a page supplied (popup target, link in a context menu, drop): kept only if it follows
/// the top-level rule, never turned into a search.
pub fn page_url(url: &str) -> Option<String> {
    top_level_allowed(url).then(|| url.to_owned())
}

/// Characters that can make text look like other text: bidi controls and zero-width characters.
fn is_spoofing(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
    )
}

/// Page text (title, tooltip, status, dialog message) as plain text: control, bidi and
/// zero-width characters removed, whitespace runs collapsed to one space, at most `max_chars`.
pub fn plain_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in text.chars() {
        if count == max_chars {
            break;
        }
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if c.is_control() || is_spoofing(c) {
            continue;
        }
        if space {
            // A space only with the character after it: no trailing space at the cap.
            if count + 2 > max_chars {
                break;
            }
            out.push(' ');
            count += 1;
        }
        space = false;
        out.push(c);
        count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_closes_only_a_tab_a_page_opened() {
        assert!(!close_allowed(false, false), "typed or restored tab");
        assert!(
            close_allowed(false, true),
            "popup or link opened in a new tab"
        );
        assert!(close_allowed(true, false), "the app closes any tab");
    }

    #[test]
    fn top_level_allows_only_http_https_and_about_blank() {
        for url in [
            "http://127.0.0.1:8765/",
            "https://example.com/a?b#c",
            "about:blank",
        ] {
            assert!(top_level_allowed(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "data:text/html,<b>x</b>",
            "javascript:alert(1)",
            "chrome://settings",
            "devtools://devtools/bundled/inspector.html",
            "view-source:https://example.com/",
            "blob:https://example.com/0b2c",
            "about:srcdoc",
            "about:version",
            "mailto:a@example.com",
            "browser://chrome/",
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html",
            "",
            "not a url",
        ] {
            assert!(!top_level_allowed(url), "{url}");
        }
    }

    #[test]
    fn subframes_may_also_use_srcdoc_blob_data_and_the_pdf_viewer() {
        for url in [
            "https://example.com/",
            "about:blank",
            "about:srcdoc",
            "blob:https://example.com/0b2c",
            "data:text/html,hi",
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html",
        ] {
            assert!(subframe_allowed(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "chrome://settings",
            "chrome-extension://aaaabbbbccccddddeeeeffffgggghhhh/",
            "devtools://devtools/",
            "mailto:a@example.com",
        ] {
            assert!(!subframe_allowed(url), "{url}");
        }
    }

    #[test]
    fn navigation_uses_the_frame_rule_and_fails_closed_without_a_frame() {
        assert!(navigation_allowed(Some(true), "https://example.com/"));
        assert!(!navigation_allowed(Some(true), "data:text/html,hi"));
        assert!(navigation_allowed(Some(false), "data:text/html,hi"));
        assert!(!navigation_allowed(Some(false), "file:///etc/passwd"));
        // No frame: treated as the main frame.
        assert!(!navigation_allowed(None, "data:text/html,hi"));
        assert!(!navigation_allowed(None, "about:srcdoc"));
        assert!(navigation_allowed(None, "https://example.com/"));
    }

    #[test]
    fn pages_may_only_ask_for_files() {
        use cef::FileDialogMode as Mode;
        assert!(file_dialog_allowed(Mode::OPEN));
        assert!(file_dialog_allowed(Mode::OPEN_MULTIPLE));
        assert!(!file_dialog_allowed(Mode::OPEN_FOLDER));
        assert!(!file_dialog_allowed(Mode::SAVE));
    }

    #[test]
    fn popups_need_a_gesture_and_a_page_url() {
        assert!(popup_allowed(true, "https://example.com/"));
        assert!(popup_allowed(true, "about:blank"));
        assert!(!popup_allowed(false, "https://example.com/"));
        assert!(!popup_allowed(true, "javascript:alert(1)"));
        assert!(!popup_allowed(true, "data:text/html,hi"));
        assert!(!popup_allowed(true, "mailto:a@example.com"));
    }

    #[test]
    fn page_urls_follow_the_top_level_rule_and_are_never_searched() {
        assert_eq!(
            page_url("https://example.com/"),
            Some("https://example.com/".into())
        );
        assert_eq!(page_url("javascript:alert(1)"), None);
        assert_eq!(page_url("magnet:?xt=urn:btih:abc"), None);
    }

    #[test]
    fn plain_text_strips_controls_bidi_and_zero_width() {
        assert_eq!(
            plain_text("a\u{202e}b\u{200b}c\u{0007}d\u{feff}", 100),
            "abcd"
        );
        assert_eq!(plain_text("  one \n\t two  ", 100), "one two");
        assert_eq!(plain_text("<b>bold</b>", 100), "<b>bold</b>");
    }

    #[test]
    fn plain_text_caps_the_length() {
        assert_eq!(
            plain_text(&"x".repeat(500), TITLE_MAX_CHARS)
                .chars()
                .count(),
            300
        );
        assert_eq!(plain_text("ab cd", 3), "ab");
        assert_eq!(plain_text("äöü", 2), "äö");
    }

    #[test]
    fn only_the_page_or_where_its_tab_is_going_may_ask_for_a_sign_in() {
        let page = "https://a.example/start";
        assert!(sign_in_allowed("https://a.example/api", page, ""));
        // A frame, image or request of another site, port or scheme.
        for other in [
            "https://b.example/",
            "https://a.example:8443/",
            "http://a.example/",
            "https://api.a.example/",
        ] {
            assert!(!sign_in_allowed(other, page, ""), "{other}");
        }
        // The tab is on its way there: a typed address, a link, the first page of a tab.
        assert!(sign_in_allowed(
            "https://b.example/x",
            page,
            "https://b.example/"
        ));
        assert!(sign_in_allowed(
            "https://b.example/",
            "",
            "https://b.example/"
        ));
        // Opaque origins never count as equal.
        assert!(!sign_in_allowed("https://b.example/", "", ""));
        assert!(!sign_in_allowed("data:,x", "data:,x", "data:,x"));
        assert!(!sign_in_allowed("", "", ""));
    }

    #[test]
    fn a_proxy_is_named_by_host_and_port() {
        assert_eq!(
            proxy_url("proxy.example", 3128),
            "http://proxy.example:3128"
        );
        assert_eq!(proxy_url("::1", 3128), "http://[::1]:3128");
        assert_eq!(proxy_url("[::1]", 3128), "http://[::1]:3128");
    }
}
