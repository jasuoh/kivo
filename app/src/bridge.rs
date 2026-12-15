//! Bridge between the chrome view (`ui/`) and the app: JSON text messages
//! (see `docs/contracts/bridge.md`). Pure logic, no CEF types.

/// Origin of the privileged chrome view.
pub const CHROME_ORIGIN: &str = "browser://chrome";

/// Hard-coded state for the spike; the real state comes from `crates/model` later.
const SPIKE_STATE: &str = r##"{"type":"state","state":{"activeSpaceId":"s1","compact":false,"spaces":[{"id":"s1","name":"Personal","color":"#7c6cf2","icon":"home","pinned":[],"tabs":[{"id":"t1","url":"about:blank","title":"New Tab","favicon":null,"loading":false}],"activeTabId":"t1","split":null}],"shield":{"enabled":true,"blockedOnActiveTab":0}}}"##;

/// Spike only: the chrome UI does not send `ready` yet (follow-up UI issue), so the app
/// injects this into the chrome view after it loaded. It sends `ready` over `cefQuery`
/// and shows the `state` reply in the page.
pub const SPIKE_BOOTSTRAP_JS: &str = r#"(() => {
  if (typeof window.cefQuery !== 'function') { console.error('bridge: cefQuery missing'); return; }
  window.cefQuery({
    request: JSON.stringify({ type: 'ready' }),
    onSuccess: (reply) => {
      const msg = JSON.parse(reply);
      const out = document.createElement('pre');
      out.id = 'bridge-spike';
      out.style.cssText = 'white-space:pre-wrap;width:230px;font:12px monospace;color:#1a7f37';
      out.textContent = 'bridge: sent ready, got ' + msg.type + '\nactiveSpaceId: ' +
        msg.state.activeSpaceId + '\nspaces: ' + msg.state.spaces.length;
      document.body.appendChild(out);
      window.dispatchEvent(new CustomEvent('browser-bridge', { detail: msg }));
    },
    onFailure: (code, message) => console.error('bridge: failure', code, message),
  });
})();"#;

/// Handles one message from the chrome view and returns the JSON reply.
pub fn handle(request: &str) -> Result<String, String> {
    let message: serde_json::Value =
        serde_json::from_str(request).map_err(|e| format!("invalid JSON: {e}"))?;
    match message.get("type").and_then(|t| t.as_str()) {
        Some("ready") => Ok(SPIKE_STATE.to_string()),
        Some(other) => Err(format!("unknown message type: {other}")),
        None => Err("message has no type".to_string()),
    }
}

/// True if `url` belongs to the chrome view's origin.
pub fn is_chrome_url(url: &str) -> bool {
    url.strip_prefix(CHROME_ORIGIN)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a main-frame navigation to `url` may proceed in a view.
/// The chrome view stays on `browser://chrome`; content views never load `browser:`.
pub fn allow_navigation(is_chrome_view: bool, url: &str) -> bool {
    if is_chrome_view {
        is_chrome_url(url)
    } else {
        !url.to_ascii_lowercase().starts_with("browser:")
    }
}

/// The content view's start URL: the first non-switch argument if it is
/// `http:`, `https:` or `about:blank`, otherwise `about:blank`.
pub fn start_url<I: IntoIterator<Item = String>>(args: I) -> String {
    args.into_iter()
        .find(|arg| !arg.starts_with('-'))
        .filter(|url| {
            url == "about:blank" || url.starts_with("http://") || url.starts_with("https://")
        })
        .unwrap_or_else(|| "about:blank".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_is_answered_with_state() {
        let reply = handle(r#"{"type":"ready"}"#).unwrap();
        let value: serde_json::Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(value["type"], "state");
        assert_eq!(value["state"]["activeSpaceId"], "s1");
        assert!(value["state"]["spaces"].is_array());
    }

    #[test]
    fn unknown_type_and_bad_json_are_errors() {
        assert!(handle(r#"{"type":"nope"}"#).is_err());
        assert!(handle(r#"{"no":"type"}"#).is_err());
        assert!(handle("not json").is_err());
    }

    #[test]
    fn chrome_url_matches_origin_only() {
        assert!(is_chrome_url("browser://chrome/"));
        assert!(is_chrome_url("browser://chrome/index.html"));
        assert!(!is_chrome_url("browser://chromeevil/"));
        assert!(!is_chrome_url("browser://other/"));
        assert!(!is_chrome_url("https://chrome/"));
    }

    #[test]
    fn content_views_never_load_browser_scheme() {
        assert!(!allow_navigation(false, "browser://chrome/"));
        assert!(!allow_navigation(false, "BROWSER://chrome/"));
        assert!(allow_navigation(false, "https://example.org/"));
        assert!(allow_navigation(false, "about:blank"));
    }

    #[test]
    fn chrome_view_stays_on_chrome_origin() {
        assert!(allow_navigation(true, "browser://chrome/index.html"));
        assert!(!allow_navigation(true, "https://example.org/"));
    }

    #[test]
    fn start_url_takes_first_plain_argument() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(start_url(args(&[])), "about:blank");
        assert_eq!(
            start_url(args(&["--no-sandbox", "http://127.0.0.1:5206/"])),
            "http://127.0.0.1:5206/"
        );
        assert_eq!(
            start_url(args(&["https://example.org/", "x"])),
            "https://example.org/"
        );
        assert_eq!(start_url(args(&["file:///etc/passwd"])), "about:blank");
        assert_eq!(start_url(args(&["browser://chrome/"])), "about:blank");
        assert_eq!(start_url(args(&["javascript:alert(1)"])), "about:blank");
    }
}
