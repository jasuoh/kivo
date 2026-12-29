//! Pure Trust rules from `docs/contracts/bridge.md` that the CEF handlers apply: which URLs a
//! page may navigate to and how page-supplied text is cleaned before it leaves the crate.

use std::path::PathBuf;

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

/// What a reader does with a navigation.
#[derive(Debug, PartialEq, Eq)]
pub enum ReaderStep {
    Load,
    /// The page under it goes there.
    Follow(String),
    Nothing,
}

/// A reader loads only its own page (`own`); a link in it that the user clicked is one for the page
/// under it.
pub fn reader_navigation(own: &str, url: &str, user_gesture: bool) -> ReaderStep {
    if url == own {
        return ReaderStep::Load;
    }
    match page_url(url).filter(|_| user_gesture) {
        Some(url) => ReaderStep::Follow(url),
        None => ReaderStep::Nothing,
    }
}

/// Whether a page may open this kind of file dialog: files only, no folders and no writing to a file
/// the page asks for. With a folder Chromium 158 opens its own question about the number of files,
/// which ends an off-screen browser (`FileSelectHelper::OnListDone`, SIGTRAP; #176).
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

/// The target of a link as plain text, without user info. That goes before the text is cut: cut
/// inside it, the rest of a long name would look like the host.
pub fn link_target(url: &str, max_chars: usize) -> String {
    match url::Url::parse(url) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            plain_text(parsed.as_str(), max_chars)
        }
        _ => plain_text(url, max_chars),
    }
}

/// Page text (title, tooltip, dialog message) as plain text: control, bidi and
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

/// The file types a file field takes, both empty for all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AcceptedTypes {
    /// `image/*`, `text/plain`.
    pub mime_types: Vec<String>,
    /// `png`, without the dot.
    pub extensions: Vec<String>,
}

/// The types of a field from CEF's lists: `accept` has what the page wrote (MIME types and
/// extensions), `known` the extensions Chromium knows for each, as `.png;.jpg`. The words go to
/// another program: only plain ones, and not without end.
pub(crate) fn accepted_types(
    accept: impl IntoIterator<Item = String>,
    known: impl IntoIterator<Item = String>,
) -> AcceptedTypes {
    const MAX: usize = 200;
    let plain = |text: &str, more: &[u8]| {
        !text.is_empty()
            && text.len() <= 100
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-._".contains(&b) || more.contains(&b))
    };
    let mut types = AcceptedTypes::default();
    let (mut mime_types, mut extensions) = (Vec::new(), Vec::new());
    for word in accept {
        match word.strip_prefix('.') {
            Some(extension) => extensions.push(extension.to_owned()),
            None if word == "*/*" => return types,
            None => mime_types.push(word),
        }
    }
    for list in known {
        extensions.extend(
            list.split(';')
                .filter_map(|e| Some(e.strip_prefix('.')?.to_owned())),
        );
    }
    for kind in mime_types {
        let parts = kind.split_once('/');
        if parts.is_some_and(|(a, b)| plain(a, b"") && plain(b, b"*"))
            && !types.mime_types.contains(&kind)
            && types.mime_types.len() < MAX
        {
            types.mime_types.push(kind);
        }
    }
    for extension in extensions {
        if plain(&extension, b"")
            && !types.extensions.contains(&extension)
            && types.extensions.len() < MAX
        {
            types.extensions.push(extension);
        }
    }
    types
}

/// What a page gets of the files the user chose for it: nothing once it has another document
/// (`same_page`), and `None` if a name is not UTF-8, because CEF takes text only.
pub(crate) fn chosen_files(paths: &[PathBuf], same_page: bool) -> Option<Vec<&str>> {
    let texts: Option<Vec<&str>> = paths.iter().map(|p| p.to_str()).collect();
    texts.map(|texts| if same_page { texts } else { Vec::new() })
}

/// Why a page does not get the files the user dropped on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropRefused {
    /// One of them is a folder, or gone.
    NotAFile,
    /// CEF takes text only.
    Name,
    /// GPUI reads no more than [`DROP_LIST_MAX`]: the rest would be missing without a word.
    TooMany,
}

/// The most bytes of a list of dropped files that GPUI 0.3 reads on X11
/// (`gpui_platform_linux`, `SelectionNotify`).
const DROP_LIST_MAX: usize = 4096;

/// The files a page gets when the user drops `paths` on it: all of them or none.
pub(crate) fn dropped_files(paths: &[PathBuf]) -> Result<Vec<String>, DropRefused> {
    // The list has one `file://localhost/...` a line; a program may escape every special character.
    let bytes = paths.iter().map(|path| {
        let path = path.as_os_str().as_encoded_bytes();
        let escaped = |b: &u8| !(b.is_ascii_alphanumeric() || b"/.-_".contains(b));
        "file://localhost\r\n".len() + path.len() + 2 * path.iter().filter(|b| escaped(b)).count()
    });
    if bytes.sum::<usize>() >= DROP_LIST_MAX {
        return Err(DropRefused::TooMany);
    }
    let file = |path: &PathBuf| match path.to_str() {
        None => Err(DropRefused::Name),
        Some(text) if path.is_file() => Ok(text.to_owned()),
        Some(_) => Err(DropRefused::NotAFile),
    };
    paths.iter().map(file).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_stays_on_its_page() {
        let own = "data:text/html;charset=utf-8;base64,eA==";
        let step = |url: &str, gesture| reader_navigation(own, url, gesture);
        assert_eq!(step(own, false), ReaderStep::Load);
        let link = "https://a.example/x";
        assert_eq!(step(link, true), ReaderStep::Follow(link.into()));
        assert_eq!(step(link, false), ReaderStep::Nothing);
        for url in ["data:text/html,other", "javascript:alert(1)", "file:///etc/passwd", ""] {
            assert_eq!(step(url, true), ReaderStep::Nothing, "{url}");
        }
    }

    #[test]
    fn a_link_target_never_ends_inside_its_user_info() {
        let name = "a".repeat(975);
        let url = format!("https://{name}.www.bank.example:x@evil.example/");
        assert_eq!(link_target(&url, 1000), "https://evil.example/");
        assert_eq!(
            link_target("mailto:me@a.example", 1000),
            "mailto:me@a.example"
        );
        assert_eq!(link_target("https://a.example/x", 15), "https://a.examp");
    }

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

    #[test]
    fn a_field_s_types_are_plain_words() {
        let types = |accept: &[&str], known: &[&str]| {
            let own = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            let types = accepted_types(own(accept), own(known));
            (types.mime_types.join(" "), types.extensions.join(" "))
        };
        assert_eq!(types(&[], &[]), Default::default());
        assert_eq!(
            types(
                &["image/png", ".tar.gz", "image/*"],
                &[".png", "", ".png;.jpg"]
            ),
            ("image/png image/*".into(), "tar.gz png jpg".into())
        );
        assert_eq!(types(&["*/*", ".heic"], &[]), Default::default(), "all");
        // No pattern, no path and no text of the page.
        for odd in [
            "*",
            ".*",
            ".[a]",
            ".a/b",
            "a/b/c",
            "*/*",
            "image/ png",
            ".\u{202e}gnp",
            ".",
        ] {
            assert_eq!(types(&[odd], &[]), Default::default(), "{odd}");
        }
        let many: Vec<String> = (0..500).map(|i| format!(".x{i}")).collect();
        assert_eq!(accepted_types(many, []).extensions.len(), 200);
    }

    #[test]
    fn a_page_gets_all_dropped_files_or_none() {
        use std::os::unix::ffi::OsStringExt as _;
        let dir = std::env::temp_dir().join(format!("suvo-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = [dir.as_os_str().as_encoded_bytes(), b"/\xff"].concat();
        let odd = PathBuf::from(std::ffi::OsString::from_vec(bytes));
        let (a, b) = (dir.join("a b.txt"), dir.join("\u{e4}"));
        for file in [&a, &b, &odd] {
            std::fs::write(file, "x").unwrap();
        }
        let text = |p: &PathBuf| p.to_str().unwrap().to_owned();
        let drop = |paths: &[&PathBuf]| {
            dropped_files(&paths.iter().map(|p| (*p).clone()).collect::<Vec<_>>())
        };
        assert_eq!(drop(&[&a, &b]), Ok(vec![text(&a), text(&b)]));
        assert_eq!(drop(&[&a, &dir]), Err(DropRefused::NotAFile), "a folder");
        assert_eq!(drop(&[&dir.join("gone")]), Err(DropRefused::NotAFile));
        assert_eq!(drop(&[&a, &odd]), Err(DropRefused::Name));
        // GPUI would have cut the list.
        let many = vec![&a; DROP_LIST_MAX / text(&a).len()];
        assert_eq!(drop(&many), Err(DropRefused::TooMany));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_gets_all_chosen_files_unless_it_navigated() {
        use std::os::unix::ffi::OsStringExt as _;
        let odd = PathBuf::from(std::ffi::OsString::from_vec(b"/\xff".into()));
        let (a, b) = (PathBuf::from("/a b.txt"), PathBuf::from("/\u{e4}"));
        let both = [a.clone(), b];
        assert_eq!(chosen_files(&both, true), Some(vec!["/a b.txt", "/\u{e4}"]));
        assert_eq!(chosen_files(&both, false), Some(vec![]), "another document");
        assert_eq!(chosen_files(&[], true), Some(vec![]), "cancelled");
        for same_page in [true, false] {
            assert_eq!(chosen_files(&[a.clone(), odd.clone()], same_page), None);
        }
    }
}
