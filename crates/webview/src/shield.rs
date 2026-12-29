//! Ad and tracker blocking in the page handlers (`crates/shield`): one shield for every page,
//! checked on CEF's IO thread for each request, and the cosmetic CSS injected into every frame
//! on load.

use std::collections::HashSet;
use std::sync::RwLock;
use std::time::Duration;

use cef::*;
use suvo_shield::{Decision, Shield};

static SHIELD: RwLock<Option<Shield>> = RwLock::new(None);
/// The sites whose pages the user turned blocking off for.
static OFF_SITES: RwLock<Option<HashSet<String>>> = RwLock::new(None);

/// Installs the shield every page uses from now on. Without one nothing is blocked.
pub fn set_shield(shield: Shield) {
    *SHIELD.write().unwrap_or_else(|e| e.into_inner()) = Some(shield);
}

/// Turns blocking on or off for the whole browser (the chrome's shield button).
pub fn set_shield_enabled(enabled: bool) {
    if let Some(shield) = SHIELD.write().unwrap_or_else(|e| e.into_inner()).as_mut() {
        shield.set_enabled(enabled);
    }
}

/// Turns blocking off for the pages of these sites ([`suvo_model::shield_site`]), and on again for
/// every other. It counts for the next request of an open page too; what is hidden in it already
/// stays hidden until it is loaded again.
pub fn set_shield_off_sites(sites: &[String]) {
    let sites = (!sites.is_empty()).then(|| sites.iter().cloned().collect());
    *OFF_SITES.write().unwrap_or_else(|e| e.into_inner()) = sites;
}

/// Whether the user turned blocking off for the site of this page: the one in the address bar, not
/// a frame in it.
pub(crate) fn is_off_for(page_url: &str) -> bool {
    let guard = OFF_SITES.read().unwrap_or_else(|e| e.into_inner());
    let Some(sites) = guard.as_ref() else {
        return false;
    };
    suvo_model::shield_site(page_url).is_some_and(|site| sites.contains(&site))
}

/// The page whose site decides about a request ([`is_off_for`]): the document that asks, if it is in
/// the main frame, since a new one can ask before the browser knows its address; else the page
/// around the frame. `initiator` is the origin of the document that asks.
pub(crate) fn deciding_page<'a>(
    main_frame: bool,
    initiator: &'a str,
    page_url: &'a str,
) -> &'a str {
    if main_frame && initiator.starts_with("http") {
        initiator
    } else {
        page_url
    }
}

/// The decision for one request. `source_url` is the page that makes it; empty for a main-frame
/// navigation, which is then checked against itself (first party).
pub(crate) fn check(url: &str, source_url: &str, kind: ResourceType) -> Decision {
    let guard = SHIELD.read().unwrap_or_else(|e| e.into_inner());
    let Some(shield) = guard.as_ref() else {
        return Decision::Allow;
    };
    let source = if source_url.is_empty() {
        url
    } else {
        source_url
    };
    shield.check(url, source, request_type(kind))
}

/// The handler for a request no page makes itself: a service worker's. Pages' own requests are
/// checked in `page.rs`; the app's own downloads (`fetch.rs`) have no initiator and are left alone.
pub(crate) fn worker_requests(
    browser: Option<&mut Browser>,
    initiator: Option<&CefString>,
) -> Option<ResourceRequestHandler> {
    let initiator = initiator.map(|i| i.to_string()).unwrap_or_default();
    (browser.is_none() && !initiator.is_empty()).then(|| WorkerResources::new(initiator))
}

/// The handler for a request in a DevTools window: the panels and DevTools pages of extensions are
/// frames in it (#94), and so is what these embed. What DevTools loads itself is left alone.
pub(crate) fn dev_tools_requests(initiator: Option<&CefString>) -> Option<ResourceRequestHandler> {
    let initiator = initiator.map(|i| i.to_string()).unwrap_or_default();
    let own = initiator.is_empty() || initiator.starts_with("devtools://");
    (!own).then(|| WorkerResources::new(initiator))
}

wrap_resource_request_handler! {
    struct WorkerResources {
        // Origin of the worker or extension.
        initiator: String,
    }

    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            // On CEF's IO thread, like `PageResources`. No page to count the blocked request on.
            let Some(request) = request else {
                return ReturnValue::CONTINUE;
            };
            let url = CefString::from(&request.url()).to_string();
            if is_off_for(&self.initiator) {
                return ReturnValue::CONTINUE;
            }
            match check(&url, &self.initiator, request.resource_type()) {
                Decision::Allow => ReturnValue::CONTINUE,
                Decision::Redirect(clean) => {
                    request.set_url(Some(&CefString::from(clean.as_str())));
                    ReturnValue::CONTINUE
                }
                Decision::Block => ReturnValue::CANCEL,
            }
        }
    }
}

/// JavaScript that adds the shield's cosmetic CSS for `url` as a `<style>` element, or `None`
/// when there is nothing to hide. App-to-page only: the script reports nothing back. Run in
/// every frame with that frame's URL (`PageLoadHandler::on_load_start`).
///
/// It runs in the page's main world, so the page can see and remove the `<style>` element.
/// CEF 158 offers nothing better: `ExecuteJavaScript` and the V8 contexts of the render process
/// handler are main world only, there is no user-origin stylesheet (the browser setting
/// `user_style_sheet_location` is gone, extensions' `insertCSS` is not available), and an
/// isolated world through DevTools (`Page.addScriptToEvaluateOnNewDocument` with `worldName`)
/// hides only the script: its `<style>` element lives in the same DOM the page sees.
pub(crate) fn cosmetic_script(url: &str) -> Option<String> {
    let css = SHIELD
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|s| s.cosmetic_css(url))
        .unwrap_or_default();
    if css.is_empty() {
        return None;
    }
    Some(format!(
        "(()=>{{const s=document.createElement('style');s.textContent={};\
         const add=()=>(document.head||document.documentElement).appendChild(s);\
         document.documentElement?add():document.addEventListener('DOMContentLoaded',add,{{once:true}});}})();",
        js_string(&css)
    ))
}

/// Whether an element in the page loads requests of this kind (`<img>`, `<iframe>`,
/// `<object>`, `<embed>`, `<video>`, `<audio>`): when the shield blocks one, the element is
/// collapsed ([`collapse_script`]).
pub(crate) fn collapsible(kind: ResourceType) -> bool {
    matches!(
        kind,
        ResourceType::IMAGE
            | ResourceType::SUB_FRAME
            | ResourceType::OBJECT
            | ResourceType::MEDIA
            | ResourceType::PLUGIN_RESOURCE
    )
}

/// How long the listener of a [`collapse_script`] stays. The load fails within milliseconds; the
/// rest is for elements that ask for the same URL meanwhile or are added to the page late.
pub(crate) const COLLAPSE_LISTENS: Duration = Duration::from_secs(4);

/// JavaScript that collapses the elements of a frame that load `url`, which the shield just
/// blocked or which led to a blocked URL, as uBlock Origin does: no broken-image icon and no
/// empty frame where an ad was.
/// It hides the matching elements now, every later one whose load fails with that URL (the
/// blocked request may fail before or after the script runs), and at the end those that were not
/// in the page when their load failed. Run in the frame that holds the element: the requesting
/// frame, or the parent of a blocked `<iframe>`.
/// Each call adds its own listener, with the URL in its closure: the URL may come from another
/// origin (a blocked frame that navigated itself), so it must never sit where the page can read
/// it, such as a set shared through the document. The listener goes after [`COLLAPSE_LISTENS`],
/// or every failed load of a long page would run all of them.
/// `<img>`, `<video>` and `<audio>` that did load are left alone, and images that still load or
/// wait to (`loading=lazy`) until they fail: `url` can be one that only sometimes leads to an ad.
/// The other elements do not tell whether they loaded, so all of them with that URL are hidden.
/// App-to-page only, in the page's main world like [`cosmetic_script`]; the page cannot
/// read the URL, only find out whether one it guessed in full is right.
pub(crate) fn collapse_script(url: &str) -> String {
    format!(
        "(()=>{{'use strict';const u={},q='img,iframe,frame,embed,object,video,audio,input[type=image]';\
         const f=e=>{{if(!(e instanceof Element)||!e.matches(q)||e.naturalWidth||e.readyState)return;\
         for(const v of[e.currentSrc,e.src,e.data])if(typeof v==='string'&&v.split('#')[0]===u)\
         return e.style.setProperty('display','none','important');}};\
         const all=()=>document.querySelectorAll(q).forEach(e=>e.complete===false||f(e)),l=x=>f(x.target);\
         all();addEventListener('error',l,true);\
         setTimeout(()=>{{removeEventListener('error',l,true);all();}},{});}})();",
        js_string(url),
        COLLAPSE_LISTENS.as_millis()
    )
}

/// `text` as a JavaScript string literal.
fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str("\\u003c"),
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `adblock` request type for a CEF resource type.
fn request_type(kind: ResourceType) -> &'static str {
    match kind {
        ResourceType::MAIN_FRAME | ResourceType::NAVIGATION_PRELOAD_MAIN_FRAME => "document",
        ResourceType::SUB_FRAME | ResourceType::NAVIGATION_PRELOAD_SUB_FRAME => "subdocument",
        ResourceType::STYLESHEET => "stylesheet",
        ResourceType::SCRIPT | ResourceType::WORKER | ResourceType::SHARED_WORKER => "script",
        ResourceType::IMAGE | ResourceType::FAVICON => "image",
        ResourceType::FONT_RESOURCE => "font",
        ResourceType::OBJECT | ResourceType::PLUGIN_RESOURCE => "object",
        ResourceType::MEDIA => "media",
        ResourceType::XHR => "xmlhttprequest",
        ResourceType::PING => "ping",
        ResourceType::CSP_REPORT => "csp_report",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Shield {
        let list = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../data/sample/filters/sample.txt"
        ))
        .unwrap();
        Shield::from_lists(&[list])
    }

    #[test]
    fn checks_requests_and_builds_the_cosmetic_script() {
        // One test owns the global shield: tests run in parallel.
        let page = "https://news.example.org/";
        assert_eq!(
            check(
                "https://tracker.example-metrics.test/t.js",
                page,
                ResourceType::SCRIPT
            ),
            Decision::Allow,
            "no shield installed yet"
        );
        assert_eq!(cosmetic_script(page), None);

        set_shield(sample());
        assert_eq!(
            check(
                "https://tracker.example-metrics.test/t.js",
                page,
                ResourceType::SCRIPT
            ),
            Decision::Block
        );
        assert_eq!(
            check(
                "https://ads.example-adnet.test/a.png",
                page,
                ResourceType::IMAGE
            ),
            Decision::Block
        );
        assert_eq!(
            check(
                "https://ads.example-adnet.test/",
                "",
                ResourceType::MAIN_FRAME
            ),
            Decision::Allow,
            "a navigation is first party to itself"
        );
        let script = cosmetic_script("https://example.org/").expect("css");
        assert!(script.contains(".promo-box"), "{script}");
        assert!(script.contains("sponsored-"), "{script}");

        set_shield_enabled(false);
        assert_eq!(
            check(
                "https://tracker.example-metrics.test/t.js",
                page,
                ResourceType::SCRIPT
            ),
            Decision::Allow
        );
        assert_eq!(cosmetic_script("https://example.org/"), None);
        set_shield_enabled(true);
    }

    #[test]
    fn blocking_is_off_for_the_pages_of_a_site() {
        assert!(!is_off_for("https://off.example/"));
        set_shield_off_sites(&["off.example".into()]);
        assert!(is_off_for("https://www.off.example/a") && is_off_for("http://off.example:81/"));
        for url in [
            "https://on.example/",
            "https://mail.off.example/",
            "about:blank",
            "",
        ] {
            assert!(!is_off_for(url), "{url}");
        }
        // The page before was of that site, and the other way round.
        let (off, on) = ("https://off.example", "https://on.example");
        assert!(!is_off_for(deciding_page(true, on, off)));
        assert!(is_off_for(deciding_page(true, off, on)));
        // A frame follows its page, and so does a request without an origin.
        assert!(!is_off_for(deciding_page(false, off, on)));
        assert!(is_off_for(deciding_page(false, on, off)));
        assert!(is_off_for(deciding_page(true, "null", off)));
        set_shield_off_sites(&[]);
        assert!(!is_off_for("https://off.example/"));
    }

    #[test]
    fn css_cannot_break_out_of_the_string_literal() {
        assert_eq!(js_string("a\"b\\c\nd"), r#""a\"b\\c\nd""#);
        assert_eq!(js_string("</style>\u{2028}"), r#""\u003c/style>\u{2028}""#);
    }

    #[test]
    fn elements_of_blocked_subresources_are_collapsed() {
        assert!(collapsible(ResourceType::IMAGE));
        assert!(collapsible(ResourceType::SUB_FRAME));
        assert!(collapsible(ResourceType::MEDIA));
        assert!(collapsible(ResourceType::OBJECT));
        assert!(
            !collapsible(ResourceType::MAIN_FRAME),
            "a blocked page is not collapsed"
        );
        assert!(
            !collapsible(ResourceType::SCRIPT),
            "no element shows a script"
        );
        assert!(!collapsible(ResourceType::XHR));
        let script = collapse_script("https://ads.example-adnet.test/a.png");
        assert!(
            script.contains(r#"const u="https://ads.example-adnet.test/a.png""#),
            "{script}"
        );
        assert!(script.contains("'display','none','important'"), "{script}");
        assert!(script.contains("addEventListener('error'"), "{script}");
        assert!(
            script.contains("removeEventListener('error',l,true);all();},4000)"),
            "{script}"
        );
        assert!(script.contains("||e.naturalWidth||e.readyState)return"));
        // A URL cannot break out of the string literal.
        // The URL can be another origin's secret (a blocked frame that navigated itself): it
        // stays in the closure, where the page cannot read it. Nothing is kept on the document,
        // and strict mode hides the script's functions from `Function.caller`.
        assert!(script.starts_with("(()=>{'use strict';"), "{script}");
        for shared in ["Symbol", "defineProperty", "new Set", "window", "document["] {
            assert!(!script.contains(shared), "{shared}: {script}");
        }
        let evil = collapse_script("https://x.test/\";alert(1)//</script>");
        assert!(
            evil.contains(r#""https://x.test/\";alert(1)//\u003c/script>""#),
            "{evil}"
        );
    }

    #[test]
    fn resource_types_map_to_adblock_types() {
        assert_eq!(request_type(ResourceType::MAIN_FRAME), "document");
        assert_eq!(request_type(ResourceType::XHR), "xmlhttprequest");
        assert_eq!(request_type(ResourceType::SUB_RESOURCE), "other");
    }
}
