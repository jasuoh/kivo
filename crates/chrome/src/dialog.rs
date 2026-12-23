//! JavaScript dialogs (`alert`, `confirm`, `prompt`, "Leave site?") and sign-ins (HTTP
//! authentication) the chrome draws tab-modal
//! inside the tab's content slot (`docs/contracts/bridge.md`, Trust: Prompts). This module is
//! the state without drawing: which tab has which dialog open, and which pages may show no
//! more dialogs.

use std::collections::{HashMap, HashSet};

use url::{Origin, Url};

use crate::palette::plain;

/// Longest dialog message or prompt default shown, in characters; longer text is cut with an
/// ellipsis.
pub const DIALOG_MAX_CHARS: usize = 1000;

/// From this many dialogs of one site in one tab on, the dialog offers to block more of them.
pub const OFFER_BLOCK_FROM: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    /// "Leave site?" (`beforeunload`); `reload` when the page is being reloaded. The page's
    /// own message is never shown.
    Leave {
        reload: bool,
    },
    /// A server, or with `proxy` the proxy at `url`, wants a user name and password (HTTP
    /// authentication). Only the origin and our own text are shown.
    SignIn {
        proxy: bool,
    },
}

/// A dialog a page asked for. Everything but `kind` is untrusted page data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogRequest {
    pub kind: DialogKind,
    /// The URL of the frame that asked, as CEF reports it, or the tab's committed URL; the
    /// chrome shows only its origin.
    pub url: String,
    /// The tab's committed (top-level) URL: dialog counts and blocks go by its origin, so a
    /// page cannot escape a block by asking from frames of other subdomains or ports.
    pub page_url: String,
    pub message: String,
    /// The prompt's initial answer.
    pub default_prompt: String,
}

/// The answer to a tab's dialog, emitted by the chrome: `accept` is OK / Leave, otherwise
/// Cancel / Stay; `input` is the prompt's answer or the sign-in's user name, `password` the
/// sign-in's password (both empty for other kinds).
#[derive(Clone, PartialEq, Eq)]
pub struct DialogReply {
    pub tab_id: String,
    pub accept: bool,
    pub input: String,
    pub password: String,
}

/// Without what the user typed: it must not reach a log.
impl std::fmt::Debug for DialogReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialogReply")
            .field("tab_id", &self.tab_id)
            .field("accept", &self.accept)
            .finish_non_exhaustive()
    }
}

/// The answer given without asking when the page's dialogs are blocked: alerts are dismissed,
/// confirm, prompt and sign-in cancelled, "Leave site?" leaves (a page never traps the user).
pub fn blocked_answer(kind: DialogKind) -> bool {
    matches!(kind, DialogKind::Alert | DialogKind::Leave { .. })
}

/// The title of a dialog from `origin`, also the name of its text field without a message.
pub(crate) fn says(origin: &str) -> String {
    format!("{origin} says")
}

/// What the chrome shows as the dialog's sender: the WHATWG origin of `url`,
/// `scheme://host[:port]` with a punycode host, never a path, query or user info. Opaque
/// origins show only the scheme (`data:`, `file:`, `blob:`), `about:blank` and `about:srcdoc`
/// as is; a `blob:` URL shows its inner origin. Anything that does not parse is "This page".
pub fn origin(url: &str) -> String {
    let Ok(url) = Url::parse(url.trim()) else {
        return "This page".to_owned();
    };
    match url.origin() {
        Origin::Tuple(..) => url.origin().ascii_serialization(),
        Origin::Opaque(_) => match (url.scheme(), url.path()) {
            ("about", path @ ("blank" | "srcdoc")) => format!("about:{path}"),
            (scheme, _) => format!("{scheme}:"),
        },
    }
}

/// A dialog on screen: cleaned text, ready to draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDialog {
    pub kind: DialogKind,
    pub origin: String,
    /// The origin of the tab's top-level page: the key of the dialog count and the block. A
    /// sign-in has its own, so blocking a site's alerts keeps nobody from signing in.
    pub site: String,
    pub message: String,
    pub default_prompt: String,
    /// Offer "Don't allow more dialogs from this site".
    pub offer_block: bool,
}

/// The open dialogs by tab id, and the dialog counts and blocks by tab and origin.
#[derive(Default)]
pub struct Dialogs {
    open: HashMap<String, OpenDialog>,
    counts: HashMap<(String, String), u32>,
    blocked: HashSet<(String, String)>,
}

impl Dialogs {
    /// A page in `tab_id` asks for a dialog. Returns the answer to give right away if the
    /// site's dialogs are blocked in this tab; otherwise the dialog is open (replacing an older
    /// one of the tab) and `None` is returned. An open sign-in is never replaced: the page still
    /// runs behind it, and its own prompt would get the rest of the password being typed.
    pub fn request(&mut self, tab_id: &str, request: DialogRequest) -> Option<bool> {
        if self.is_sign_in(tab_id) {
            return Some(blocked_answer(request.kind));
        }
        let origin = origin(&request.url);
        let site = match request.kind {
            DialogKind::SignIn { .. } => format!("sign in to {origin}"),
            _ => self::origin(&request.page_url),
        };
        let key = (tab_id.to_owned(), site.clone());
        if self.blocked.contains(&key) {
            return Some(blocked_answer(request.kind));
        }
        let count = self.counts.entry(key).or_insert(0);
        *count = count.saturating_add(1);
        let offer_block = *count >= OFFER_BLOCK_FROM;
        let message = match request.kind {
            DialogKind::Leave { .. } | DialogKind::SignIn { .. } => String::new(),
            _ => plain(&request.message, DIALOG_MAX_CHARS),
        };
        let default_prompt = match request.kind {
            DialogKind::Prompt => plain(&request.default_prompt, DIALOG_MAX_CHARS),
            _ => String::new(),
        };
        self.open.insert(
            tab_id.to_owned(),
            OpenDialog {
                kind: request.kind,
                origin,
                site,
                message,
                default_prompt,
                offer_block,
            },
        );
        None
    }

    pub fn get(&self, tab_id: &str) -> Option<&OpenDialog> {
        self.open.get(tab_id)
    }

    fn is_sign_in(&self, tab_id: &str) -> bool {
        self.get(tab_id)
            .is_some_and(|d| matches!(d.kind, DialogKind::SignIn { .. }))
    }

    /// The user answered the tab's dialog; with `block`, later dialogs of the same site in this
    /// tab are answered without asking ([`blocked_answer`]). `None` if no dialog was open.
    pub fn answer(
        &mut self,
        tab_id: &str,
        accept: bool,
        input: &str,
        password: &str,
        block: bool,
    ) -> Option<DialogReply> {
        let dialog = self.open.remove(tab_id)?;
        if block && dialog.offer_block {
            self.blocked.insert((tab_id.to_owned(), dialog.site));
        }
        let (input, password) = match dialog.kind {
            DialogKind::Prompt if accept => (input, ""),
            DialogKind::SignIn { .. } if accept => (input, password),
            _ => ("", ""),
        };
        Some(DialogReply {
            tab_id: tab_id.to_owned(),
            accept,
            input: input.to_owned(),
            password: password.to_owned(),
        })
    }

    /// The page dropped its dialog (navigation, CEF reset it): hide it without an answer.
    pub fn close(&mut self, tab_id: &str) -> bool {
        self.open.remove(tab_id).is_some()
    }

    /// Forgets everything about tabs not in `live` (closed tabs).
    pub fn retain_tabs(&mut self, live: &HashSet<String>) {
        self.open.retain(|tab, _| live.contains(tab));
        self.counts.retain(|(tab, _), _| live.contains(tab));
        self.blocked.retain(|(tab, _)| live.contains(tab));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: DialogKind, url: &str, message: &str) -> DialogRequest {
        DialogRequest {
            kind,
            url: url.into(),
            page_url: url.into(),
            message: message.into(),
            default_prompt: "fallback".into(),
        }
    }

    #[test]
    fn the_origin_never_shows_path_query_or_user_name() {
        assert_eq!(
            origin("https://a.example.com:8443/path?q=1#x"),
            "https://a.example.com:8443"
        );
        assert_eq!(origin("HTTPS://example.com"), "https://example.com");
        assert_eq!(
            origin("https://bank.example@evil.example/login"),
            "https://evil.example"
        );
        assert_eq!(origin("http://127.0.0.1:3056/"), "http://127.0.0.1:3056");
        assert_eq!(origin("data:text/html,<b>bank.example says</b>"), "data:");
        assert_eq!(origin("about:blank"), "about:blank");
        assert_eq!(origin(""), "This page");
    }

    #[test]
    fn bidi_hosts_are_refused_and_control_characters_dropped() {
        assert_eq!(origin("https://exa\u{202e}mple.com/x"), "This page");
        assert_eq!(origin("https://exa\nmple.com\t/x"), "https://example.com");
    }

    #[test]
    fn a_dialog_opens_with_plain_capped_text() {
        let mut dialogs = Dialogs::default();
        let long = format!("line one\nline\u{202e} two {}", "x".repeat(5000));
        assert_eq!(
            dialogs.request(
                "t1",
                request(DialogKind::Alert, "https://a.example/", &long)
            ),
            None
        );
        let open = dialogs.get("t1").unwrap();
        assert_eq!(open.origin, "https://a.example");
        assert!(open.message.starts_with("line one line two x"));
        assert_eq!(open.message.chars().count(), DIALOG_MAX_CHARS);
        assert!(open.message.ends_with('\u{2026}'));
        assert_eq!(open.default_prompt, "", "only a prompt keeps its default");
        assert!(!open.offer_block, "the first dialog offers no block");
        assert!(
            dialogs.get("t2").is_none(),
            "tab-modal: other tabs have none"
        );
    }

    #[test]
    fn leave_site_never_shows_the_page_message() {
        let mut dialogs = Dialogs::default();
        dialogs.request(
            "t1",
            request(
                DialogKind::Leave { reload: false },
                "https://a.example/",
                "Your bank says: stay!",
            ),
        );
        assert_eq!(dialogs.get("t1").unwrap().message, "");
    }

    #[test]
    fn replies_carry_the_answer_and_close_the_dialog() {
        let mut dialogs = Dialogs::default();
        dialogs.request(
            "t1",
            request(DialogKind::Prompt, "https://a.example/", "Name?"),
        );
        assert_eq!(dialogs.get("t1").unwrap().default_prompt, "fallback");
        assert_eq!(
            dialogs.answer("t1", true, "Ada", "", false),
            Some(DialogReply {
                tab_id: "t1".into(),
                accept: true,
                input: "Ada".into(),
                password: String::new(),
            })
        );
        assert!(dialogs.get("t1").is_none());
        assert_eq!(dialogs.answer("t1", true, "again", "", false), None);

        dialogs.request(
            "t1",
            request(DialogKind::Prompt, "https://a.example/", "Name?"),
        );
        let cancelled = dialogs.answer("t1", false, "typed", "", false).unwrap();
        assert_eq!((cancelled.accept, cancelled.input.as_str()), (false, ""));

        dialogs.request(
            "t1",
            request(DialogKind::Confirm, "https://a.example/", "Sure?"),
        );
        let ok = dialogs.answer("t1", true, "ignored", "", false).unwrap();
        assert_eq!((ok.accept, ok.input.as_str()), (true, ""));
    }

    #[test]
    fn repeated_dialogs_can_be_blocked_for_the_site_in_that_tab() {
        let mut dialogs = Dialogs::default();
        let site = "https://spam.example/a";
        dialogs.request("t1", request(DialogKind::Alert, site, "1"));
        // Blocking is offered only from the second dialog on; earlier it is ignored.
        dialogs.answer("t1", true, "", "", true);
        dialogs.request("t1", request(DialogKind::Alert, site, "2"));
        assert!(dialogs.get("t1").unwrap().offer_block);
        dialogs.answer("t1", true, "", "", true);

        // Blocked: answered without opening; a page never traps the user.
        for (kind, answer) in [
            (DialogKind::Alert, true),
            (DialogKind::Confirm, false),
            (DialogKind::Prompt, false),
            (DialogKind::Leave { reload: true }, true),
        ] {
            assert_eq!(
                dialogs.request("t1", request(kind, "https://spam.example/b", "x")),
                Some(answer),
                "{kind:?}"
            );
            assert!(dialogs.get("t1").is_none());
        }
        // Another page in the same tab, and the same page in another tab, still ask.
        assert_eq!(
            dialogs.request(
                "t1",
                request(DialogKind::Alert, "https://other.example/", "x")
            ),
            None
        );
        assert_eq!(
            dialogs.request("t2", request(DialogKind::Alert, site, "x")),
            None
        );
    }

    #[test]
    fn closed_tabs_are_forgotten() {
        let mut dialogs = Dialogs::default();
        let site = "https://spam.example/";
        for _ in 0..2 {
            dialogs.request("t1", request(DialogKind::Alert, site, "x"));
        }
        dialogs.answer("t1", true, "", "", true);
        dialogs.request("t2", request(DialogKind::Alert, site, "x"));
        dialogs.retain_tabs(&HashSet::from(["t1".to_owned()]));
        assert!(dialogs.get("t2").is_none());
        assert_eq!(
            dialogs.request("t1", request(DialogKind::Alert, site, "x")),
            Some(true)
        );
        dialogs.retain_tabs(&HashSet::new());
        assert_eq!(
            dialogs.request("t1", request(DialogKind::Alert, site, "x")),
            None
        );
    }

    #[test]
    fn a_reset_closes_the_dialog_without_an_answer() {
        let mut dialogs = Dialogs::default();
        dialogs.request(
            "t1",
            request(DialogKind::Confirm, "https://a.example/", "?"),
        );
        assert!(dialogs.close("t1"));
        assert!(!dialogs.close("t1"));
        assert_eq!(dialogs.answer("t1", true, "", "", false), None);
    }

    #[test]
    fn long_user_info_never_pushes_the_host_out() {
        let url = format!("https://{}@evil.example/", "bank.example.".repeat(80));
        assert_eq!(origin(&url), "https://evil.example");
    }

    #[test]
    fn opaque_origins_show_only_the_scheme() {
        assert_eq!(
            origin("data:text/html;x=https://bank.example/,<b>hi</b>"),
            "data:"
        );
        assert_eq!(origin("about:srcdoc"), "about:srcdoc");
        assert_eq!(origin("about:blank#https://bank.example/"), "about:blank");
        assert_eq!(origin("file:///home/user/https://bank.example/"), "file:");
        assert_eq!(
            origin("blob:https://a.example:8443/0b1c-uuid"),
            "https://a.example:8443"
        );
        assert_eq!(origin("blob:null/0b1c-uuid"), "blob:");
        assert_eq!(origin("not a url"), "This page");
    }

    #[test]
    fn the_block_follows_the_top_level_page_not_the_frame() {
        let mut dialogs = Dialogs::default();
        let from = |frame: &str| DialogRequest {
            kind: DialogKind::Alert,
            url: frame.into(),
            page_url: "https://spam.example/".into(),
            message: "x".into(),
            default_prompt: String::new(),
        };
        dialogs.request("t1", from("https://a.spam.example/"));
        dialogs.answer("t1", true, "", "", false);
        // A frame of another subdomain or port still counts for the same page.
        dialogs.request("t1", from("https://b.spam.example:8443/"));
        let open = dialogs.get("t1").unwrap();
        assert!(open.offer_block);
        assert_eq!(
            open.origin, "https://b.spam.example:8443",
            "shows the frame"
        );
        dialogs.answer("t1", true, "", "", true);
        assert_eq!(
            dialogs.request("t1", from("https://c.spam.example:9000/")),
            Some(true)
        );
    }

    fn sign_in(url: &str) -> DialogRequest {
        request(DialogKind::SignIn { proxy: false }, url, "")
    }

    #[test]
    fn a_sign_in_names_the_asking_origin_and_nothing_else() {
        let mut dialogs = Dialogs::default();
        let url = "https://bank.example@staging.example:8443/x?y=1";
        let mut asked = sign_in(url);
        asked.message = "Your bank asks".into();
        assert_eq!(dialogs.request("t1", asked), None);
        let open = dialogs.get("t1").unwrap();
        assert_eq!(open.origin, "https://staging.example:8443");
        assert_eq!(
            (open.message.as_str(), open.default_prompt.as_str()),
            ("", "")
        );
    }

    #[test]
    fn nothing_replaces_an_open_sign_in() {
        // The page keeps running behind it: its `prompt()` would get the rest of the password.
        let mut dialogs = Dialogs::default();
        dialogs.request("t1", sign_in("https://a.example/"));
        for (kind, answer) in [
            (DialogKind::Alert, true),
            (DialogKind::Prompt, false),
            (DialogKind::Leave { reload: false }, true),
            (DialogKind::SignIn { proxy: false }, false),
        ] {
            assert_eq!(
                dialogs.request("t1", request(kind, "https://b.example/", "x")),
                Some(answer),
                "{kind:?}"
            );
        }
        assert_eq!(dialogs.get("t1").unwrap().origin, "https://a.example");
        assert_eq!(
            dialogs.request("t2", request(DialogKind::Alert, "https://b.example/", "x")),
            None,
            "other tabs are not affected"
        );
    }

    #[test]
    fn blocked_dialogs_and_blocked_sign_ins_are_separate() {
        let mut dialogs = Dialogs::default();
        let site = "https://a.example/";
        for _ in 0..2 {
            dialogs.request("t1", request(DialogKind::Alert, site, "x"));
            dialogs.answer("t1", true, "", "", true);
        }
        assert_eq!(
            dialogs.request("t1", request(DialogKind::Alert, site, "x")),
            Some(true)
        );
        // Blocking alerts keeps nobody from signing in.
        assert_eq!(dialogs.request("t1", sign_in(site)), None);
        assert!(!dialogs.get("t1").unwrap().offer_block);
        dialogs.answer("t1", false, "", "", false);
        // A page that asks again and again can be stopped too.
        dialogs.request("t1", sign_in(site));
        assert!(dialogs.get("t1").unwrap().offer_block);
        dialogs.answer("t1", false, "", "", true);
        assert_eq!(dialogs.request("t1", sign_in(site)), Some(false));
    }

    #[test]
    fn the_password_leaves_only_with_an_accepted_sign_in_and_is_never_printed() {
        let mut dialogs = Dialogs::default();
        dialogs.request("t1", sign_in("https://a.example/"));
        let reply = dialogs.answer("t1", true, "ada", "s3cret", false).unwrap();
        assert_eq!(
            (reply.input.as_str(), reply.password.as_str()),
            ("ada", "s3cret")
        );
        let printed = format!("{reply:?}");
        assert!(
            !printed.contains("s3cret") && !printed.contains("ada"),
            "{printed}"
        );

        dialogs.request("t1", sign_in("https://a.example/"));
        let reply = dialogs.answer("t1", false, "ada", "s3cret", false).unwrap();
        assert_eq!((reply.input.as_str(), reply.password.as_str()), ("", ""));
    }
}
