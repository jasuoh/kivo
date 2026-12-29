//! Pure rules of the wiring: which tabs are visible and how page events change a tab.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::time::{Duration, Instant};

use base64::Engine as _;
use suvo_chrome::{DialogKind as ChromeDialogKind, DialogRequest};
use suvo_model::{Command, DeviceUse, Devices, Effect, ModelError, State, loadable_url, origin};
use suvo_webview::{DialogKind, Event};

/// The tabs whose pages are on screen: the active tab of the active space, or both tabs of its
/// split while the split is visible (`docs/contracts/bridge.md`, State).
pub fn visible_tabs(state: &State) -> Vec<String> {
    let Some(space) = state.spaces.iter().find(|s| s.id == state.active_space_id) else {
        return Vec::new();
    };
    let Some(active) = space.active_tab_id.clone() else {
        return Vec::new();
    };
    match &space.split {
        Some(split) if split.left == active || split.right == active => {
            vec![split.left.clone(), split.right.clone()]
        }
        _ => vec![active],
    }
}

/// Applies a page event about `tab_id` (address, title, favicon, loading) to the state.
/// Returns whether the state changed. Other events are handled by the caller.
pub fn apply_tab_event(state: &mut State, tab_id: &str, event: &Event) -> bool {
    let Some(tab) = state.tab_mut(tab_id) else {
        return false;
    };
    match event {
        // Trust: the address is always the committed URL, stored like typed input (WHATWG,
        // punycode hosts); anything that is not loadable (error pages) is not shown.
        // A new origin drops the old one's favicon: the new site's may never come (404, a
        // format CEF cannot draw), and the old icon must not stay next to another site.
        Event::AddressChanged(url) => match loadable_url(url) {
            Some(url) => {
                if origin(&url) != origin(&tab.url) {
                    tab.favicon = None;
                }
                // The last site's title must not stay over an empty page, which an opener can
                // write and whose title is not kept (`shows_openers_page`).
                if url == "about:blank" {
                    tab.title.clear();
                }
                tab.url = url;
            }
            None => return false,
        },
        // Already plain text and capped by the webview.
        Event::TitleChanged(title) => tab.title = title.clone(),
        // A download that finishes after the tab moved on to another site is dropped.
        Event::FaviconChanged { png, page_url } => {
            if origin(page_url) != origin(&tab.url) {
                return false;
            }
            tab.favicon = Some(favicon_data_url(png));
        }
        Event::LoadingChanged { loading, .. } => tab.loading = *loading,
        _ => return false,
    }
    true
}

/// What the chrome needs to draw a page's JavaScript dialog. Both URLs come from CEF, never
/// from page text and never from the model's `tab.url` (a typed navigation sets that to the
/// target before the page that asks has left): `frame_url` is the frame that asked, shown as
/// its origin; `page_url` is the main frame's URL, the key of counts and blocks. "Leave site?"
/// without a frame URL shows `page_url`; any other dialog without one a neutral label.
pub fn dialog_request(
    kind: DialogKind,
    frame_url: &str,
    page_url: &str,
    message: &str,
    default_prompt: &str,
) -> DialogRequest {
    let kind = match kind {
        DialogKind::Alert => ChromeDialogKind::Alert,
        DialogKind::Confirm => ChromeDialogKind::Confirm,
        DialogKind::Prompt => ChromeDialogKind::Prompt,
        DialogKind::BeforeUnload { reload } => ChromeDialogKind::Leave { reload },
    };
    let url = match kind {
        ChromeDialogKind::Leave { .. } if frame_url.is_empty() => page_url,
        _ => frame_url,
    };
    DialogRequest {
        kind,
        url: url.to_owned(),
        page_url: page_url.to_owned(),
        message: message.to_owned(),
        default_prompt: default_prompt.to_owned(),
    }
}

/// What the chrome needs to draw a sign-in (HTTP authentication): `url` is the refused request
/// from CEF, `proxy` the proxy if that asks. The chrome shows only the origin.
pub fn sign_in_request(url: &str, proxy: Option<&str>) -> DialogRequest {
    DialogRequest {
        kind: ChromeDialogKind::SignIn {
            proxy: proxy.is_some(),
        },
        url: proxy.unwrap_or(url).to_owned(),
        page_url: String::new(),
        message: String::new(),
        default_prompt: String::new(),
    }
}

/// Whether the sign-in for `asking` is void now that the tab's page reports the address `now`
/// (`before`: the last committed one): a page of another origin replaced the one that asked. A
/// page left behind that rewrites its own address while the asking one loads changes nothing.
pub fn sign_in_outdated(asking: &str, before: Option<&str>, now: &str) -> bool {
    let now = suvo_model::origin(now);
    now != suvo_model::origin(asking) && before.map(suvo_model::origin) != Some(now)
}

/// The confirm button of the system's file dialog, the only text of ours that dialog shows. It
/// names the page the user is on: CEF does not say which frame asked, so not "Upload to", which
/// would be wrong for a frame of another site. A long host keeps its end, which says whose it is.
/// The dialog takes `_` as a shortcut mark and hides it: doubled, it shows one. Plasma's (`kde`)
/// takes only the first one.
pub fn upload_label(page_url: &str, kde: bool) -> String {
    const MAX: usize = 60;
    let origin = origin(page_url);
    if !origin.starts_with("http") {
        return "Upload".to_owned();
    }
    let chars = origin.chars().count();
    let end: String = origin.chars().skip(chars.saturating_sub(MAX)).collect();
    let cut = if chars > MAX { "\u{2026}" } else { "" };
    format!(
        "Upload on {cut}{}",
        end.replacen('_', "__", if kde { 1 } else { MAX })
    )
}

/// Drops the entries of tabs that are no longer in `state` (closed, or moved out by a
/// restore). For pending dialogs, dropping one cancels it.
pub fn retain_open_tabs<T>(map: &mut HashMap<String, T>, state: &State) {
    map.retain(|id, _| {
        state
            .spaces
            .iter()
            .any(|s| s.pinned.iter().chain(&s.tabs).any(|t| &t.id == id))
    });
}

/// A favicon's PNG bytes as the `data:` URL the model stores.
pub fn favicon_data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// Whether a page's own close (`window.close()`) closes `tab_id`: only a tab that still exists
/// and that a page opened (`opened_by_page`: tab → the tab whose page opened it); typed and
/// restored tabs stay open.
pub fn page_may_close(
    state: &State,
    opened_by_page: &HashMap<String, String>,
    tab_id: &str,
) -> bool {
    opened_by_page.contains_key(tab_id)
        && state
            .spaces
            .iter()
            .any(|s| s.pinned.iter().chain(&s.tabs).any(|t| t.id == tab_id))
}

/// What to tell the user when `tab_id` has no page because the shared storage is blocked
/// (`shared_blocked`, [`suvo_webview::shared_storage_blocked`]); a space with its own storage is
/// not affected.
pub fn blocked_storage_notice(
    state: &State,
    tab_id: &str,
    shared_blocked: bool,
) -> Option<&'static str> {
    (shared_blocked && state.storage_of_tab(tab_id).is_none()).then_some(
        "This page stays closed: some privacy settings could not be applied. \
         Restart Suvo or install the latest version.",
    )
}

/// Whether a download that starts in `tab_id` leaves it empty: a page opened the tab at the file
/// (`target="_blank"`) and nothing committed in it. A popup opened at `about:blank` counts as
/// committed from the start (its opener can have written content into it) and stays. So does a
/// tab whose opener is gone: without a tab the download would end with it ([`opener_is_open`]).
pub fn opened_only_to_download(
    state: &State,
    committed: &HashMap<String, String>,
    opened_by_page: &HashMap<String, String>,
    tab_id: &str,
) -> bool {
    page_may_close(state, opened_by_page, tab_id)
        && !committed.contains_key(tab_id)
        && opened_by_page
            .get(tab_id)
            .is_some_and(|opener| opener_is_open(state, opener))
}

/// Whether the tab whose page opened a download still exists, in any space: a page kept without a
/// tab for its download ends with it.
pub fn opener_is_open(state: &State, opener: &str) -> bool {
    state.space_of(opener).is_some()
}

/// What a click on a notification of a page brings to the front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickShows {
    Nothing,
    /// Only the window, with the tab it shows.
    Window,
    /// The window with the page's tab, which gets the keyboard.
    Tab,
}

/// A renderer says that the user clicked a notification of its page. `allowed` is whether the site
/// may show any (Trust: no other site can move a tab). `sign_in`: the user is typing one, or a page
/// just ended one, and the rest of the password must not go to this page. `opened`: how long ago this
/// page opened the active tab, if it did; just now means for this click, so that tab stays.
pub fn notification_click(
    allowed: Option<bool>,
    sign_in: bool,
    opened: Option<Duration>,
) -> ClickShows {
    if allowed != Some(true) {
        ClickShows::Nothing
    } else if sign_in || opened.is_some_and(|ago| ago < Duration::from_secs(1)) {
        ClickShows::Window
    } else {
        ClickShows::Tab
    }
}

/// Whether an event of a page kept without a tab for its download ends that page: it does more
/// than download (its opener navigated it, or it opens something), which belongs in a tab.
/// Loading and an empty title do not: those of its first navigation, the one that became the
/// download, can arrive after the download (another channel). A new page ends it with its commit
/// (`AddressChanged`); nothing of it runs before.
pub fn ends_download_page(event: &Event) -> bool {
    match event {
        Event::TitleChanged(title) => !title.is_empty(),
        Event::LoadingChanged { .. }
        | Event::Shown(_)
        | Event::BlockedCount(_)
        | Event::DevicesReset
        | Event::DropRefused(_)
        | Event::FolderRefused
        | Event::Tooltip(_)
        | Event::StatusMessage(_) => false,
        _ => true,
    }
}

/// Whether the space still exists and still uses `storage`: if not, what runs in it must end.
pub fn space_keeps_storage(state: &State, space_id: &str, storage: Option<&str>) -> bool {
    state
        .spaces
        .iter()
        .any(|s| s.id == space_id && state.storage_of_space(s) == storage)
}

/// The visible tabs whose page is fullscreen, and what the chrome's notice must do compared
/// with `before` (the last result): `Some(true)` when a fullscreen page came on screen (a page
/// entered fullscreen, or a tab still fullscreen became visible again), `Some(false)` when none
/// is left on screen, `None` otherwise (bridge.md, Trust: "Fullscreen shows a visible notice").
pub fn fullscreen_on_screen(
    visible: &[String],
    fullscreen: &HashSet<String>,
    before: &[String],
) -> (Vec<String>, Option<bool>) {
    let now: Vec<String> = visible
        .iter()
        .filter(|id| fullscreen.contains(*id))
        .cloned()
        .collect();
    let change = if now.iter().any(|id| !before.contains(id)) {
        Some(true)
    } else if now.is_empty() && !before.is_empty() {
        Some(false)
    } else {
        None
    };
    (now, change)
}

/// The visible tabs that need a webview: no page yet and a browser that did not die. A tab
/// whose browser died stays without a page until a user action revives it ([`revived_tab`]), so
/// a page that gets its browser destroyed can never drive a create/destroy loop (Trust: web
/// pages never control the browser).
pub fn tabs_to_open(
    visible: &[String],
    has_page: impl Fn(&str) -> bool,
    dead: &HashSet<String>,
) -> Vec<String> {
    visible
        .iter()
        .filter(|id| !has_page(id) && !dead.contains(*id))
        .cloned()
        .collect()
}

/// The tab a user action asks to show again after its browser died: activating it, reloading,
/// going back or forward in it, or loading a URL into it (Enter in the command bar).
pub fn revived_tab(command: &Command, effect: &Effect) -> Option<String> {
    if let Command::ActivateTab { tab_id } = command {
        return Some(tab_id.clone());
    }
    match effect {
        Effect::Load { tab_id, .. }
        | Effect::Reload { tab_id }
        | Effect::ReloadUncached { tab_id }
        | Effect::GoBack { tab_id }
        | Effect::GoForward { tab_id } => Some(tab_id.clone()),
        _ => None,
    }
}

/// How long a tab stays hidden before its page is discarded when nothing is set.
pub const DISCARD_AFTER_DEFAULT: Duration = Duration::from_secs(10 * 60);

/// The discard threshold from the `SUVO_DISCARD_AFTER_SECS` setting (whole seconds): unset
/// or not a number keeps [`DISCARD_AFTER_DEFAULT`], `0` turns discarding off.
pub fn discard_threshold(setting: Option<OsString>) -> Duration {
    setting
        .and_then(|s| s.into_string().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map_or(DISCARD_AFTER_DEFAULT, Duration::from_secs)
}

/// What keeps a hidden page loaded although its time is up: discarding it would stop or lose
/// something the user cares about. `typed` and `audio` cover the page's current document only
/// (the webview resets them when a new document commits); see [`suvo_webview::Page`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Keep {
    /// The page played sound.
    pub audio: bool,
    /// The page is fullscreen.
    pub fullscreen: bool,
    /// A dialog or a question of the page waits for an answer.
    pub dialog: bool,
    /// The page uses the camera or the microphone.
    pub capturing: bool,
    /// The site may show notifications: a discarded page shows none.
    pub notifies: bool,
    /// The user typed into the page: it may hold unsubmitted input (CEF cannot tell whether a
    /// form is dirty or a `beforeunload` handler would ask).
    pub typed: bool,
    /// A download the page started is running: it would end with the page.
    pub downloading: bool,
}

/// Whether a page is discarded: hidden (`hidden_for` is `None` while it is visible) for at
/// least `threshold`, nothing in `keep` holds it, and discarding is on (`threshold` > 0).
pub fn should_discard(hidden_for: Option<Duration>, threshold: Duration, keep: Keep) -> bool {
    let Keep {
        audio,
        fullscreen,
        dialog,
        capturing,
        notifies,
        typed,
        downloading,
    } = keep;
    !threshold.is_zero()
        && hidden_for.is_some_and(|hidden| hidden >= threshold)
        && !(audio || fullscreen || dialog || capturing || notifies || typed || downloading)
}

/// The tabs that use the camera or the microphone, in the order of the sidebar and its spaces, with
/// the site CEF reports for each: never a typed target that the page has not left for yet.
pub fn devices_in_use(
    state: &State,
    committed: &HashMap<String, String>,
    in_use: &HashMap<String, Devices>,
) -> Vec<(String, DeviceUse)> {
    let tabs = state.spaces.iter();
    tabs.flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .filter_map(|tab| {
            let devices = *in_use.get(&tab.id)?;
            let origin = suvo_model::origin(committed.get(&tab.id).unwrap_or(&tab.url));
            Some((tab.id.clone(), DeviceUse { origin, devices }))
        })
        .collect()
}

/// Closes a tab whose page closed itself (`window.close()`, see [`page_may_close`]). If it
/// was its space's active tab and its `opener` is still in the same space, the opener is
/// shown again instead of the neighbour that closing would show: a page's own close never
/// picks another tab (which may be discarded) to show. Otherwise it closes as after Ctrl+W.
pub fn close_page_opened_tab(
    state: &mut State,
    tab_id: &str,
    opener: Option<&str>,
) -> Result<Effect, ModelError> {
    let space_of = |state: &State, id: &str| {
        state
            .spaces
            .iter()
            .position(|s| s.pinned.iter().chain(&s.tabs).any(|t| t.id == id))
    };
    let space = space_of(state, tab_id);
    let was_active =
        space.is_some_and(|si| state.spaces[si].active_tab_id.as_deref() == Some(tab_id));
    let effect = state.close_tab(tab_id)?;
    if let (true, Some(si), Some(opener)) = (was_active, space, opener)
        && space_of(state, opener) == Some(si)
    {
        state.spaces[si].active_tab_id = Some(opener.to_owned());
    }
    Ok(effect)
}

/// The URL a tab without a page opens at when it is shown: the last URL its page committed in
/// this run (`committed`), not `tab.url`, which a typed navigation sets before it commits (a
/// download, a 204 or "Stay" on "Leave site?" never commits). Restored tabs have no committed
/// URL yet and open at their saved one.
pub fn reopen_url(
    state: &State,
    committed: &HashMap<String, String>,
    tab_id: &str,
) -> Option<String> {
    let tab = state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .find(|t| t.id == tab_id)?;
    Some(committed.get(tab_id).unwrap_or(&tab.url).clone())
}

/// Before the user closes a tab: puts the URL its page committed into the state, so that
/// `ReopenTab` loads that page and not a typed target that was still pending. A tab that never
/// committed a page keeps its target.
pub fn show_committed_url(state: &mut State, committed: &HashMap<String, String>, tab_id: &str) {
    if let Some(url) = committed.get(tab_id)
        && let Some(tab) = state.tab_mut(tab_id)
    {
        tab.url = url.clone();
    }
}

/// Applies a page event like [`apply_tab_event`] and, for an accepted `AddressChanged`, records
/// the tab's URL as committed (`committed`). Returns whether the state changed.
pub fn record_page_event(
    state: &mut State,
    committed: &mut HashMap<String, String>,
    tab_id: &str,
    event: &Event,
) -> bool {
    if !apply_tab_event(state, tab_id, event) {
        return false;
    }
    if let (Event::AddressChanged(_), Some(tab)) = (event, state.tab_mut(tab_id)) {
        committed.insert(tab_id.to_owned(), tab.url.clone());
    }
    true
}

/// The state as the session saves it: each tab at its last committed URL (see [`reopen_url`]),
/// not at a typed target that never committed (a download, a 204, "Stay" on "Leave site?").
/// A tab on `about:blank` is saved without a title: only its opener can have written one, and
/// after a restart nothing says any more who that was (bridge.md, Trust: Spoofing).
pub fn session_state(state: &State, committed: &HashMap<String, String>) -> State {
    let mut saved = state.clone();
    for space in &mut saved.spaces {
        for tab in space.pinned.iter_mut().chain(&mut space.tabs) {
            if let Some(url) = committed.get(&tab.id) {
                tab.url.clone_from(url);
            }
            if tab.url == "about:blank" {
                tab.title.clear();
            }
        }
    }
    saved
}

/// Notes what a tab's page shows (`AddressChanged`, `Shown`). An initial empty document has no URL.
pub fn record_shown(shown: &mut HashMap<String, String>, tab_id: &str, url: &str) {
    if let Some(url) = loadable_url(url) {
        shown.insert(tab_id.to_owned(), url);
    }
}

/// The URL of what each of the `pages` (tab ids) shows, for the bar above it: what the page
/// reported (`shown`), or the URL committed before the page was opened again. A tab a page opened
/// shows `about:blank` until then: its opener can write that document, under any URL it asked for
/// (bridge.md, Trust: Spoofing). Any other page without a report is empty and has no entry.
pub fn page_urls<'a>(
    pages: impl Iterator<Item = &'a String>,
    shown: &HashMap<String, String>,
    committed: &HashMap<String, String>,
    opened_by_page: &HashMap<String, String>,
) -> HashMap<String, String> {
    pages
        .filter_map(|id| {
            let opened = || {
                opened_by_page
                    .contains_key(id)
                    .then(|| "about:blank".into())
            };
            let url = shown.get(id).or_else(|| committed.get(id)).cloned();
            Some((id.clone(), url.or_else(opened)?))
        })
        .collect()
}

/// Whether the tab still shows the empty page its opener can write (see [`page_urls`]): a title of
/// that page is the opener's, and must not be saved under the address the popup asked for. Tabs
/// opened with a middle click or Ctrl+click count too; they get their title with their page.
pub fn shows_openers_page(
    tab_id: &String,
    shown: &HashMap<String, String>,
    committed: &HashMap<String, String>,
    opened_by_page: &HashMap<String, String>,
) -> bool {
    opened_by_page.contains_key(tab_id)
        && page_urls(std::iter::once(tab_id), shown, committed, opened_by_page)
            .get(tab_id)
            .is_some_and(|url| url == "about:blank")
}

/// Whether the tab shows a URL its page has not committed: a typed navigation that is still
/// loading (or never commits), or a page opened in this run (`has_page`) that has committed
/// nothing yet. A restored tab without a page shows its saved, committed URL. A bookmark is
/// refused meanwhile, so it never names an uncommitted URL with the old page's title.
pub fn navigation_pending(
    state: &State,
    committed: &HashMap<String, String>,
    has_page: bool,
    tab_id: &str,
) -> bool {
    let Some(tab) = state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .find(|t| t.id == tab_id)
    else {
        return false;
    };
    match committed.get(tab_id) {
        Some(url) => *url != tab.url,
        None => has_page,
    }
}

/// Blocking changed for `site`: the active tab is loaded again if the page on screen is of that site,
/// which is the one that committed, not a typed address. If another one is loading, that goes on and
/// follows the new setting. While blocking is off everywhere, nothing changes for a page.
pub fn reload_for_shield(
    state: &State,
    committed: &HashMap<String, String>,
    tab_id: Option<String>,
    site: &str,
) -> Effect {
    let mut tabs = state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs));
    let tab = tabs.find(|t| Some(&t.id) == tab_id.as_ref());
    match (tab, tab_id) {
        (Some(tab), Some(tab_id)) if state.shield.enabled => {
            let page = committed.get(&tab_id).unwrap_or(&tab.url);
            let leaves = tab.loading && *page != tab.url;
            if !leaves && suvo_model::shield_site(page).as_deref() == Some(site) {
                return Effect::Reload { tab_id };
            }
            Effect::SendState
        }
        _ => Effect::SendState,
    }
}

/// Keeps `hidden_since` to the pages that are hidden now: a page that is hidden and has no entry
/// starts its clock at `now`, a visible page or a page that is gone (closed, discarded) loses its
/// entry, so a page shown and hidden again starts over.
pub fn track_hidden<'a>(
    hidden_since: &mut HashMap<String, Instant>,
    pages: impl IntoIterator<Item = &'a String>,
    visible: &[String],
    now: Instant,
) {
    let mut kept = HashMap::new();
    for id in pages.into_iter().filter(|id| !visible.contains(id)) {
        let since = hidden_since.get(id).copied().unwrap_or(now);
        kept.insert(id.clone(), since);
    }
    *hidden_since = kept;
}

/// How many hidden pages keep their image, so that going back to one shows it at once.
const HIDDEN_IMAGES: usize = 3;

/// The hidden pages whose image is freed (about 10 MB each in a 1280x800 window): all but the
/// [`HIDDEN_IMAGES`] hidden last and those `keep` names. Longest hidden first.
pub fn images_to_release(
    hidden_since: &HashMap<String, Instant>,
    keep: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut hidden: Vec<_> = hidden_since.iter().filter(|(id, _)| !keep(id)).collect();
    hidden.sort_by_key(|(id, since)| (**since, *id));
    hidden.truncate(hidden.len().saturating_sub(HIDDEN_IMAGES));
    hidden.into_iter().map(|(id, _)| id.clone()).collect()
}

/// The tabs the chrome shows as discarded: no page (discarded, or restored and not shown yet)
/// and a browser that did not die (those show the placeholder until revived).
pub fn discarded_tabs(
    state: &State,
    has_page: impl Fn(&str) -> bool,
    dead: &HashSet<String>,
) -> HashSet<String> {
    state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .filter(|t| !has_page(&t.id) && !dead.contains(&t.id))
        .map(|t| t.id.clone())
        .collect()
}

/// A restored session as it starts: nothing is loading and nothing is blocked yet, and nothing is
/// known about the extensions but their folders.
pub fn restored(mut state: State) -> State {
    for space in &mut state.spaces {
        for tab in space.pinned.iter_mut().chain(&mut space.tabs) {
            tab.loading = false;
        }
    }
    state.shield.blocked_on_active_tab = 0;
    for extension in &mut state.extensions {
        extension.info = None;
        extension.loaded = false;
    }
    state.extension_removed = false;
    state
}

/// The tabs that use another storage than in `before` (moved to a space with other logins, or
/// their site data was cleared): their pages must be opened again (#10).
pub fn tabs_with_new_storage(before: &State, after: &State) -> Vec<String> {
    after
        .spaces
        .iter()
        .flat_map(|space| space.pinned.iter().chain(&space.tabs))
        .filter(|tab| before.space_of(&tab.id).is_some())
        .filter(|tab| before.storage_of_tab(&tab.id) != after.storage_of_tab(&tab.id))
        .map(|tab| tab.id.clone())
        .collect()
}

/// Whether applying `command` can change which storage a tab or a space uses.
pub fn changes_storage(command: &Command) -> bool {
    matches!(
        command,
        Command::MoveTab { .. }
            | Command::ClearSiteData { .. }
            | Command::ClearBrowsingData
            | Command::DeleteSpace { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_named_by_what_it_shows() {
        let ids = ["failed", "popup", "typed", "restored"].map(String::from);
        let url = "https://a.example/".to_owned();
        let committed = [&ids[0], &ids[3]].map(|id| (id.clone(), url.clone()));
        let by_page = HashMap::from([(ids[1].clone(), ids[0].clone())]);
        let mut shown = HashMap::new();
        // An error page: the URL that failed, not the page before it.
        record_shown(&mut shown, &ids[0], "https://dead.example/");
        // The empty document of a popup whose load ended without a page.
        record_shown(&mut shown, &ids[1], "");
        assert_eq!(
            page_urls(ids.iter(), &shown, &committed.into(), &by_page),
            HashMap::from([
                (ids[0].clone(), "https://dead.example/".to_owned()),
                (ids[1].clone(), "about:blank".to_owned()),
                (ids[3].clone(), url),
            ])
        );
    }

    #[test]
    fn a_popup_shows_its_openers_page_until_its_own_commits() {
        let (popup, tab) = ("p".to_owned(), "t".to_owned());
        let opened = HashMap::from([(popup.clone(), tab.clone())]);
        let (none, mut shown) = (HashMap::new(), HashMap::new());
        assert!(shows_openers_page(&popup, &shown, &none, &opened));
        assert!(!shows_openers_page(&tab, &shown, &none, &opened));
        let blank = HashMap::from([(popup.clone(), "about:blank".to_owned())]);
        assert!(shows_openers_page(&popup, &shown, &blank, &opened));
        record_shown(&mut shown, &popup, "https://asked.example/");
        assert!(!shows_openers_page(&popup, &shown, &none, &opened));
        // Sent back to the empty page: the opener can write it again.
        record_shown(&mut shown, &popup, "about:blank");
        assert!(shows_openers_page(&popup, &shown, &blank, &opened));
    }

    #[test]
    fn a_site_title_does_not_stay_over_an_empty_page() {
        let (mut state, ids) = with_tabs(&["https://a.example/"]);
        apply_tab_event(&mut state, &ids[0], &Event::TitleChanged("A".into()));
        let address = |url: &str| Event::AddressChanged(url.into());
        apply_tab_event(&mut state, &ids[0], &address("https://a.example/next"));
        assert_eq!(state.tab_mut(&ids[0]).unwrap().title, "A");
        apply_tab_event(&mut state, &ids[0], &address("about:blank"));
        assert_eq!(state.tab_mut(&ids[0]).unwrap().title, "");
    }
    use suvo_model::Split;

    fn with_tabs(urls: &[&str]) -> (State, Vec<String>) {
        let mut state = State::default();
        for url in urls {
            state
                .apply(Command::NewTab {
                    input: Some((*url).into()),
                })
                .unwrap();
        }
        let ids = state.spaces[0].tabs.iter().map(|t| t.id.clone()).collect();
        (state, ids)
    }

    #[test]
    fn the_upload_button_names_the_site() {
        assert_eq!(
            upload_label("https://user@files.example/a?b", false),
            "Upload on https://files.example"
        );
        assert_eq!(
            upload_label("https://my_shop.example/", false),
            "Upload on https://my__shop.example"
        );
        for (kde, label) in [
            (false, "Upload on https://a__b__c.example"),
            (true, "Upload on https://a__b_c.example"),
        ] {
            assert_eq!(upload_label("https://a_b_c.example/", kde), label);
        }
        assert_eq!(upload_label("about:blank", false), "Upload");
        assert_eq!(upload_label("", false), "Upload");
        let long = upload_label(
            &format!("https://bank.{}evil.example/", "a.".repeat(60)),
            false,
        );
        assert!(long.starts_with("Upload on \u{2026}") && long.ends_with(".evil.example"));
        assert_eq!(
            long.chars().count(),
            "Upload on \u{2026}".chars().count() + 60
        );
    }

    #[test]
    fn only_an_empty_tab_a_page_opened_closes_for_its_download() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let mut open = |url| state.open_page_tab(&ids[0], url, true).unwrap();
        let (file, blank) = (open("https://a.example/file.zip"), open("about:blank"));
        let by_page = HashMap::from([
            (file.clone(), ids[0].clone()),
            (blank.clone(), ids[0].clone()),
        ]);
        let mut committed = HashMap::from([(blank.clone(), "about:blank".to_owned())]);
        let closes =
            |committed: &_, id: &str| opened_only_to_download(&state, committed, &by_page, id);
        assert!(closes(&committed, &file));
        assert!(
            !closes(&committed, &blank),
            "its opener can have written it"
        );
        assert!(!closes(&committed, &ids[0]), "the user opened it");
        assert!(!closes(&committed, "gone"));
        committed.insert(file.clone(), "https://a.example/".to_owned());
        assert!(!closes(&committed, &file), "it shows a page");

        committed.remove(&file);
        assert!(opener_is_open(&state, &ids[0]));
        let tab_id = ids[0].clone();
        state.apply(Command::CloseTab { tab_id }).unwrap();
        assert!(!opener_is_open(&state, &ids[0]));
        assert!(
            !opened_only_to_download(&state, &committed, &by_page, &file),
            "without its opener the tab stays and keeps its download"
        );
    }

    #[test]
    fn a_page_kept_for_its_download_ends_when_it_does_anything_else() {
        let loading = |loading| Event::LoadingChanged {
            loading,
            can_go_back: false,
            can_go_forward: false,
        };
        assert!(!ends_download_page(&loading(false)));
        assert!(!ends_download_page(&loading(true)), "it can arrive late");
        // Sent when that load ends, with the empty document's URL.
        assert!(!ends_download_page(&Event::Shown(String::new())));
        assert!(
            !ends_download_page(&Event::DevicesReset),
            "an empty document"
        );
        let title = |title: &str| Event::TitleChanged(title.to_owned());
        assert!(!ends_download_page(&title("")), "it can arrive late");
        assert!(ends_download_page(&title("Your bank")));
        assert!(ends_download_page(&Event::AddressChanged(
            "https://a.example/".to_owned()
        )));
        assert!(ends_download_page(&Event::Closed));
    }

    #[test]
    fn a_deleted_space_or_storage_ends_what_runs_in_it() {
        let mut state = State::default();
        let id = state.spaces[0].id.clone();
        let old = state.storage_of_space(&state.spaces[0]).map(str::to_owned);
        assert!(space_keeps_storage(&state, &id, old.as_deref()));
        assert!(!space_keeps_storage(&state, "gone", old.as_deref()));
        state.apply(Command::ClearBrowsingData).unwrap();
        assert!(!space_keeps_storage(&state, &id, old.as_deref()));
    }

    #[test]
    fn devices_in_use_name_the_page_not_a_typed_target() {
        let (mut state, ids) = with_tabs(&["a.example", "b.example"]);
        let camera = Devices {
            camera: true,
            microphone: false,
        };
        let in_use = [(ids[1].clone(), camera), ("gone".to_owned(), camera)].into();
        let committed = [(ids[1].clone(), "https://b.example/call?id=1".to_owned())].into();
        state
            .apply(Command::Navigate {
                input: "https://typed.example/".into(),
            })
            .unwrap();
        let origin = "https://b.example".to_owned();
        let devices = camera;
        assert_eq!(
            devices_in_use(&state, &committed, &in_use),
            [(ids[1].clone(), DeviceUse { origin, devices })]
        );
    }

    #[test]
    fn the_active_tab_is_visible_or_both_split_tabs() {
        assert!(visible_tabs(&State::default()).is_empty());
        let (mut state, ids) = with_tabs(&["a.example", "b.example", "c.example"]);
        assert_eq!(visible_tabs(&state), [ids[2].clone()]);
        let split = Split {
            left: ids[0].clone(),
            right: ids[1].clone(),
            ratio: 0.5,
        };
        state.apply(Command::Split { split: Some(split) }).unwrap();
        assert_eq!(
            visible_tabs(&state),
            [ids[2].clone()],
            "c is outside the split"
        );
        state
            .apply(Command::ActivateTab {
                tab_id: ids[1].clone(),
            })
            .unwrap();
        assert_eq!(visible_tabs(&state), [ids[0].clone(), ids[1].clone()]);
    }

    #[test]
    fn page_events_update_the_tab() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let id = &ids[0];
        let tab = |s: &State| s.spaces[0].tabs[0].clone();

        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::TitleChanged("Hello".into())
        ));
        assert_eq!(tab(&state).title, "Hello");
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::LoadingChanged {
                loading: true,
                can_go_back: false,
                can_go_forward: false,
            }
        ));
        assert!(tab(&state).loading);
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://a.example/".into(),
            }
        ));
        assert_eq!(
            tab(&state).favicon.as_deref(),
            Some("data:image/png;base64,AQID")
        );
        assert!(!apply_tab_event(
            &mut state,
            "gone",
            &Event::TitleChanged("x".into())
        ));
        assert!(!apply_tab_event(
            &mut state,
            id,
            &Event::Tooltip("x".into())
        ));
    }

    #[test]
    fn the_address_is_the_committed_url_serialized_with_punycode_hosts() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let id = &ids[0];
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::AddressChanged("https://bücher.example/a".into())
        ));
        assert_eq!(
            state.spaces[0].tabs[0].url,
            "https://xn--bcher-kva.example/a"
        );
        // Error pages and other schemes never replace the address.
        for url in [
            "chrome-error://chromewebdata/",
            "data:text/html,x",
            "javascript:1",
        ] {
            assert!(!apply_tab_event(
                &mut state,
                id,
                &Event::AddressChanged(url.into())
            ));
        }
        assert_eq!(
            state.spaces[0].tabs[0].url,
            "https://xn--bcher-kva.example/a"
        );
    }

    #[test]
    fn a_new_site_drops_the_old_sites_favicon() {
        let (mut state, ids) = with_tabs(&["https://bank.example/"]);
        let id = &ids[0];
        let favicon = |state: &State| state.spaces[0].tabs[0].favicon.clone();
        apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://bank.example/".into(),
            },
        );
        // Same origin (another page, a fragment): the icon stays until a new one arrives.
        for url in [
            "https://bank.example/login",
            "https://bank.example/login#top",
        ] {
            apply_tab_event(&mut state, id, &Event::AddressChanged(url.into()));
            assert!(favicon(&state).is_some(), "{url}");
        }
        // Another origin: its icon may never come (404, a format CEF cannot draw), so the
        // bank's icon must not stay next to it.
        for url in [
            "https://evil.example/",
            "http://bank.example/",
            "https://bank.example:8443/",
            "https://bank.example@evil.example/",
            "http://bank.example@evil.example/",
            "about:blank",
        ] {
            let page_url = state.spaces[0].tabs[0].url.clone();
            assert!(apply_tab_event(
                &mut state,
                id,
                &Event::FaviconChanged {
                    png: vec![1, 2, 3],
                    page_url,
                }
            ));
            apply_tab_event(&mut state, id, &Event::AddressChanged(url.into()));
            assert_eq!(favicon(&state), None, "{url}");
        }
    }

    #[test]
    fn a_late_favicon_of_the_previous_site_is_ignored() {
        let (mut state, ids) = with_tabs(&["https://bank.example/"]);
        let id = &ids[0];
        apply_tab_event(
            &mut state,
            id,
            &Event::AddressChanged("https://evil.example/".into()),
        );
        // The bank's favicon download finishes only now.
        assert!(!apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://bank.example/".into(),
            }
        ));
        assert_eq!(state.spaces[0].tabs[0].favicon, None);
        assert!(apply_tab_event(
            &mut state,
            id,
            &Event::FaviconChanged {
                png: vec![1, 2, 3],
                page_url: "https://evil.example/other".into(),
            }
        ));
        assert!(state.spaces[0].tabs[0].favicon.is_some());
    }

    #[test]
    fn a_page_closes_only_a_tab_a_page_opened() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let typed = ids[0].clone();
        let opened = state
            .open_page_tab(&typed, "https://b.example/", false)
            .unwrap();
        let by_page = HashMap::from([(opened.clone(), typed.clone())]);
        assert!(
            !page_may_close(&state, &by_page, &typed),
            "typed tab survives"
        );
        assert!(
            page_may_close(&state, &by_page, &opened),
            "page-opened tab closes"
        );
        // A restored tab: same id, but no page opened it in this run.
        let restored_state = restored(state.clone());
        assert!(!page_may_close(&restored_state, &HashMap::new(), &opened));
        // A tab that is already gone.
        state
            .apply(Command::CloseTab {
                tab_id: opened.clone(),
            })
            .unwrap();
        assert!(!page_may_close(&state, &by_page, &opened));
    }

    #[test]
    fn the_fullscreen_notice_follows_the_pages_on_screen() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let fullscreen = HashSet::from(["a".to_string(), "c".to_string()]);
        // a goes fullscreen while on screen: notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &[]),
            (ids(&["a"]), Some(true))
        );
        // Nothing changed: no new notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &ids(&["a"])),
            (ids(&["a"]), None)
        );
        // Switched to b (not fullscreen): the notice goes.
        assert_eq!(
            fullscreen_on_screen(&ids(&["b"]), &fullscreen, &ids(&["a"])),
            (ids(&[]), Some(false))
        );
        // Back to a, still fullscreen: the notice shows again.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a"]), &fullscreen, &[]),
            (ids(&["a"]), Some(true))
        );
        // From a straight to c, also fullscreen: c gets its own notice.
        assert_eq!(
            fullscreen_on_screen(&ids(&["c"]), &fullscreen, &ids(&["a"])),
            (ids(&["c"]), Some(true))
        );
        // Split view a | b, then a leaves fullscreen: nothing on screen is fullscreen.
        assert_eq!(
            fullscreen_on_screen(&ids(&["a", "b"]), &HashSet::new(), &ids(&["a"])),
            (ids(&[]), Some(false))
        );
        // Nothing fullscreen before or after: nothing to tell the chrome.
        assert_eq!(
            fullscreen_on_screen(&ids(&["b"]), &fullscreen, &[]),
            (ids(&[]), None)
        );
    }

    #[test]
    fn only_a_user_action_revives_a_tab_whose_browser_died() {
        let id = || "t1".to_string();
        let revived = |command: Command, effect: Effect| revived_tab(&command, &effect);
        assert_eq!(
            revived(Command::ActivateTab { tab_id: id() }, Effect::SendState),
            Some(id())
        );
        assert_eq!(
            revived(Command::Reload, Effect::Reload { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(
                Command::ReloadUncached,
                Effect::ReloadUncached { tab_id: id() }
            ),
            Some(id())
        );
        assert_eq!(
            revived(Command::GoBack, Effect::GoBack { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(Command::GoForward, Effect::GoForward { tab_id: id() }),
            Some(id())
        );
        assert_eq!(
            revived(
                Command::Navigate {
                    input: "a.example".into()
                },
                Effect::Load {
                    tab_id: id(),
                    url: "https://a.example/".into()
                }
            ),
            Some(id())
        );
        // Not user actions on that tab: layout, state-only changes, DevTools.
        assert_eq!(
            revived(
                Command::ContentBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0
                },
                Effect::ContentBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0
                }
            ),
            None
        );
        assert_eq!(
            revived(Command::SetCompact { compact: true }, Effect::SendState),
            None
        );
        assert_eq!(
            revived(Command::OpenDevTools, Effect::OpenDevTools { tab_id: id() }),
            None
        );
    }

    #[test]
    fn visible_tabs_without_a_page_open_unless_their_browser_died() {
        let visible = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let has_page = HashSet::from(["a".to_string()]);
        let dead = HashSet::from(["b".to_string()]);
        assert_eq!(
            tabs_to_open(&visible, |id| has_page.contains(id), &dead),
            ["c".to_string()]
        );
    }

    #[test]
    fn a_hidden_page_is_discarded_after_the_threshold_unless_kept() {
        let min = |m: u64| Duration::from_secs(m * 60);
        let ten = min(10);
        let free = Keep::default();
        assert!(!should_discard(None, ten, free), "visible");
        assert!(!should_discard(Some(min(9)), ten, free), "not long enough");
        assert!(should_discard(Some(ten), ten, free));
        assert!(should_discard(Some(min(60)), ten, free));
        assert!(
            !should_discard(Some(min(60)), Duration::ZERO, free),
            "threshold 0 turns discarding off"
        );
        for keep in [
            Keep {
                audio: true,
                ..free
            },
            Keep {
                fullscreen: true,
                ..free
            },
            Keep {
                dialog: true,
                ..free
            },
            Keep {
                capturing: true,
                ..free
            },
            Keep {
                notifies: true,
                ..free
            },
            Keep {
                typed: true,
                ..free
            },
            Keep {
                downloading: true,
                ..free
            },
        ] {
            assert!(!should_discard(Some(min(60)), ten, keep), "{keep:?}");
        }
    }

    #[test]
    fn the_threshold_setting_is_whole_seconds_and_0_turns_it_off() {
        let set = |s: &str| discard_threshold(Some(OsString::from(s)));
        assert_eq!(discard_threshold(None), DISCARD_AFTER_DEFAULT);
        assert_eq!(DISCARD_AFTER_DEFAULT, Duration::from_secs(600));
        assert_eq!(set("5"), Duration::from_secs(5));
        assert_eq!(set(" 30 "), Duration::from_secs(30));
        assert_eq!(set("0"), Duration::ZERO);
        for bad in ["", "-1", "1.5", "ten"] {
            assert_eq!(set(bad), DISCARD_AFTER_DEFAULT, "{bad:?}");
        }
    }

    #[test]
    fn tabs_without_a_page_show_as_discarded_unless_their_browser_died() {
        let (mut state, ids) = with_tabs(&["a.example", "b.example", "c.example"]);
        state
            .apply(Command::MoveTab {
                tab_id: ids[0].clone(),
                to_space_id: state.active_space_id.clone(),
                index: 0,
                pinned: true,
            })
            .unwrap();
        let has_page = HashSet::from([ids[2].clone()]);
        let dead = HashSet::from([ids[1].clone()]);
        assert_eq!(
            discarded_tabs(&state, |id| has_page.contains(id), &dead),
            HashSet::from([ids[0].clone()]),
            "the pinned tab without a page is discarded too"
        );
    }

    #[test]
    fn showing_a_discarded_tab_reopens_it_and_page_events_never_do() {
        let (mut state, ids) = with_tabs(&["a.example", "b.example"]);
        let (a, b) = (ids[0].clone(), ids[1].clone());
        // b is shown with a page; a was discarded (no page).
        let pages = HashSet::from([b.clone()]);
        let none = HashSet::new();
        let to_open =
            |state: &State| tabs_to_open(&visible_tabs(state), |id| pages.contains(id), &none);
        assert!(to_open(&state).is_empty(), "a stays discarded while hidden");
        // Page events about the discarded tab change its state only, never what is shown.
        for event in [
            Event::TitleChanged("x".into()),
            Event::AddressChanged("https://a.example/next".into()),
            Event::LoadingChanged {
                loading: true,
                can_go_back: false,
                can_go_forward: false,
            },
        ] {
            apply_tab_event(&mut state, &a, &event);
            assert!(to_open(&state).is_empty(), "{event:?}");
        }
        // A page-opened tab from b: b's page asks for it, a stays hidden and discarded.
        let popup = state.open_page_tab(&b, "https://c.example/", true).unwrap();
        assert_eq!(to_open(&state), [popup]);
        // The user shows a: it reopens at its last committed URL.
        state
            .apply(Command::ActivateTab { tab_id: a.clone() })
            .unwrap();
        assert_eq!(to_open(&state), std::slice::from_ref(&a));
        assert_eq!(state.tab_mut(&a).unwrap().url, "https://a.example/next");
    }

    #[test]
    fn a_page_that_closes_itself_shows_its_opener_not_a_discarded_neighbour() {
        let (mut state, ids) = with_tabs(&["a.example", "c.example"]);
        let (a, c) = (ids[0].clone(), ids[1].clone());
        // A's page opens P (placed right after A, before C) and P becomes active.
        let p = state.open_page_tab(&a, "https://p.example/", true).unwrap();
        let effect = close_page_opened_tab(&mut state, &p, Some(&a)).unwrap();
        assert_eq!(effect, Effect::Closed { tab_ids: vec![p] });
        assert!(state.closed.is_empty(), "only the user's own closes");
        assert_eq!(
            visible_tabs(&state),
            std::slice::from_ref(&a),
            "the opener, not C"
        );

        // Opener gone: closes as after Ctrl+W (the neighbour is shown).
        let p = state.open_page_tab(&a, "https://p.example/", true).unwrap();
        state
            .apply(Command::CloseTab { tab_id: a.clone() })
            .unwrap();
        state
            .apply(Command::ActivateTab { tab_id: p.clone() })
            .unwrap();
        close_page_opened_tab(&mut state, &p, Some(&a)).unwrap();
        assert_eq!(visible_tabs(&state), std::slice::from_ref(&c));

        // Not the active tab: nothing else changes.
        let p = state
            .open_page_tab(&c, "https://p.example/", false)
            .unwrap();
        close_page_opened_tab(&mut state, &p, Some(&c)).unwrap();
        assert_eq!(visible_tabs(&state), [c]);
    }

    #[test]
    fn a_closed_tab_reopens_at_the_page_it_showed() {
        let (mut state, ids) = with_tabs(&["a.example", "b.example"]);
        let committed = HashMap::from([(ids[1].clone(), "https://b.example/".to_string())]);
        // Typed, but the page never got there.
        let input = "https://pending.example/".into();
        state.apply(Command::Navigate { input }).unwrap();
        for (tab_id, url) in [
            (ids[1].clone(), "https://b.example/"),
            (ids[0].clone(), "https://a.example/"),
        ] {
            show_committed_url(&mut state, &committed, &tab_id);
            state.apply(Command::CloseTab { tab_id }).unwrap();
            assert_eq!(state.closed.last().unwrap().url, url);
        }
    }

    #[test]
    fn a_discarded_tab_reopens_at_its_last_committed_url() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        let a = ids[0].clone();
        let mut committed = HashMap::new();
        // Restored or new: no commit yet, the saved URL.
        assert_eq!(
            reopen_url(&state, &committed, &a).as_deref(),
            Some("https://a.example/")
        );
        committed.insert(a.clone(), "https://a.example/page".to_owned());
        // A typed navigation that never commits (download, 204, "Stay"): tab.url is the target...
        state
            .apply(Command::Navigate {
                input: "b.example".into(),
            })
            .unwrap();
        assert_eq!(state.tab_mut(&a).unwrap().url, "https://b.example/");
        // ...but the page is still a.example/page, and that is what reopens.
        assert_eq!(
            reopen_url(&state, &committed, &a).as_deref(),
            Some("https://a.example/page")
        );
        assert_eq!(reopen_url(&state, &committed, "gone"), None);
    }

    #[test]
    fn the_hidden_clock_starts_when_a_page_is_hidden_and_restarts_after_it_was_shown() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);
        let t2 = t0 + Duration::from_secs(9);
        let mut since = HashMap::new();
        let pages = ids(&["a", "b", "c"]);
        track_hidden(&mut since, &pages, &ids(&["a"]), t0);
        assert_eq!(since, HashMap::from([("b".into(), t0), ("c".into(), t0)]));
        // Still hidden later: the clock keeps its start. a is hidden now, b is shown.
        track_hidden(&mut since, &pages, &ids(&["b"]), t1);
        assert_eq!(since, HashMap::from([("a".into(), t1), ("c".into(), t0)]));
        // b hidden again restarts; c closed or discarded (no page) loses its entry.
        track_hidden(&mut since, &ids(&["a", "b"]), &ids(&[]), t2);
        assert_eq!(since, HashMap::from([("a".into(), t1), ("b".into(), t2)]));
    }

    #[test]
    fn only_the_last_hidden_pages_keep_their_image() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let since = HashMap::from([
            ("oldest".to_owned(), at(1)),
            ("older".to_owned(), at(2)),
            ("b".to_owned(), at(3)),
            ("c".to_owned(), at(4)),
            ("a".to_owned(), at(5)),
        ]);
        let none = |_: &str| false;
        assert_eq!(images_to_release(&since, none), ["oldest", "older"]);
        // One that must keep its image takes no other page's place.
        assert_eq!(images_to_release(&since, |id| id == "oldest"), ["older"]);
        assert_eq!(images_to_release(&since, |id| id == "a"), ["oldest"]);
        let few = HashMap::from([("a".to_owned(), at(1))]);
        assert!(images_to_release(&few, none).is_empty());
    }

    #[test]
    fn a_restored_session_starts_idle() {
        let (mut state, _) = with_tabs(&["a.example"]);
        state.spaces[0].tabs[0].loading = true;
        state.shield.blocked_on_active_tab = 7;
        let state = restored(state);
        assert!(!state.spaces[0].tabs[0].loading);
        assert_eq!(state.shield.blocked_on_active_tab, 0);
    }

    #[test]
    fn dialogs_show_the_frame_origin_or_the_tab_address() {
        let alert = dialog_request(
            DialogKind::Prompt,
            "https://frame.example/x",
            "https://tab.example/",
            "Name?",
            "Ada",
        );
        assert_eq!(
            alert,
            DialogRequest {
                kind: ChromeDialogKind::Prompt,
                url: "https://frame.example/x".into(),
                page_url: "https://tab.example/".into(),
                message: "Name?".into(),
                default_prompt: "Ada".into(),
            }
        );
        let leave = dialog_request(
            DialogKind::BeforeUnload { reload: true },
            "",
            "https://tab.example/",
            "",
            "",
        );
        assert_eq!(leave.kind, ChromeDialogKind::Leave { reload: true });
        assert_eq!(leave.url, "https://tab.example/");
    }

    #[test]
    fn a_dialog_without_a_frame_url_shows_no_tab_address_unless_leave_site() {
        for kind in [DialogKind::Alert, DialogKind::Confirm, DialogKind::Prompt] {
            let request = dialog_request(kind, "", "https://tab.example/", "x", "");
            assert_eq!(
                request.url, "",
                "{kind:?}: the chrome shows a neutral label"
            );
            assert_eq!(request.page_url, "https://tab.example/");
        }
    }

    #[test]
    fn pending_dialogs_of_tabs_no_longer_in_the_state_are_dropped() {
        let (state, ids) = with_tabs(&["a.example", "b.example"]);
        let mut pending: HashMap<String, u32> =
            HashMap::from([(ids[0].clone(), 1), ("gone".to_owned(), 2)]);
        retain_open_tabs(&mut pending, &state);
        assert_eq!(pending, HashMap::from([(ids[0].clone(), 1)]));
    }

    #[test]
    fn leave_site_shows_and_keys_on_the_page_that_asks_not_the_typed_target() {
        // On a.example the user types b.example: the model already shows the target...
        let (mut state, ids) = with_tabs(&["a.example"]);
        state
            .apply(Command::Navigate {
                input: "b.example".into(),
            })
            .unwrap();
        assert_eq!(state.tab_mut(&ids[0]).unwrap().url, "https://b.example/");
        // ...but a.example's beforeunload asks: CEF reports its main frame URL.
        let leave = dialog_request(
            DialogKind::BeforeUnload { reload: false },
            "",
            "https://a.example/",
            "",
            "",
        );
        assert_eq!(leave.url, "https://a.example/");
        assert_eq!(leave.page_url, "https://a.example/");
    }

    #[test]
    fn a_navigation_is_pending_until_its_url_commits() {
        let (mut state, ids) = with_tabs(&["https://a.example/"]);
        let tab = &ids[0];
        let mut committed = HashMap::new();
        // Loaded in this run, nothing committed yet.
        assert!(navigation_pending(&state, &committed, true, tab));
        // Restored and not shown: its saved URL committed in an earlier run.
        assert!(!navigation_pending(&state, &committed, false, tab));
        committed.insert(tab.clone(), "https://a.example/".to_owned());
        assert!(!navigation_pending(&state, &committed, true, tab));
        state
            .apply(Command::Navigate {
                input: "https://b.example/".into(),
            })
            .unwrap();
        assert!(navigation_pending(&state, &committed, true, tab));
        assert!(navigation_pending(&state, &committed, false, tab));
        assert!(!navigation_pending(&state, &committed, true, "gone"));
    }

    #[test]
    fn a_blocked_shared_storage_is_explained_only_in_its_own_tabs() {
        let (mut state, ids) = with_tabs(&["a.example"]);
        assert_eq!(state.storage_of_tab(&ids[0]), None, "the shared storage");
        let notice = blocked_storage_notice(&state, &ids[0], true).expect("a notice");
        assert!(notice.contains("privacy settings"), "{notice}");
        assert_eq!(blocked_storage_notice(&state, &ids[0], false), None);

        state
            .apply(Command::NewSpace {
                name: "Own logins".into(),
                color: state.spaces[0].color.clone(),
                icon: state.spaces[0].icon,
                isolated: true,
            })
            .unwrap();
        state
            .apply(Command::NewTab {
                input: Some("b.example".into()),
            })
            .unwrap();
        let isolated = visible_tabs(&state)[0].clone();
        assert!(state.storage_of_tab(&isolated).is_some());
        assert_eq!(blocked_storage_notice(&state, &isolated, true), None);
    }

    #[test]
    fn pages_reopen_only_when_their_storage_changed() {
        let (mut state, ids) = with_tabs(&["a.example", "b.example"]);
        let first = state.active_space_id.clone();
        let mut spaces = [false, true].map(|isolated| {
            state
                .apply(Command::NewSpace {
                    name: "New".into(),
                    color: state.spaces[0].color.clone(),
                    icon: state.spaces[0].icon,
                    isolated,
                })
                .unwrap();
            state.active_space_id.clone()
        });
        let [shared, isolated] = &mut spaces;
        let mut run = |command: Command| {
            assert!(changes_storage(&command));
            let before = state.clone();
            state.apply(command).unwrap();
            let mut tabs = tabs_with_new_storage(&before, &state);
            tabs.sort();
            tabs
        };
        let move_to = |tab: &String, space: &String| Command::MoveTab {
            tab_id: tab.clone(),
            to_space_id: space.clone(),
            index: 0,
            pinned: false,
        };
        let clear = |space: &String| Command::ClearSiteData {
            space_id: space.clone(),
        };
        let none: [String; 0] = [];
        assert_eq!(run(move_to(&ids[0], shared)), none, "same logins");
        assert_eq!(run(move_to(&ids[0], isolated)), [ids[0].clone()]);
        assert_eq!(run(clear(isolated)), [ids[0].clone()]);
        assert_eq!(run(clear(&first)), [ids[1].clone()]);
        let mut all = ids.clone();
        all.sort();
        assert_eq!(run(Command::ClearBrowsingData), all);
        // Closed tabs are not reopened.
        let space_id = isolated.clone();
        assert_eq!(run(Command::DeleteSpace { space_id }), none);
    }

    #[test]
    fn an_opener_in_another_space_falls_back_to_the_neighbour() {
        let (mut state, ids) = with_tabs(&["a.example", "c.example"]);
        let (a, c) = (ids[0].clone(), ids[1].clone());
        let p = state.open_page_tab(&a, "https://p.example/", true).unwrap();
        state
            .apply(Command::NewSpace {
                name: "Other".into(),
                color: state.spaces[0].color.clone(),
                icon: state.spaces[0].icon,
                isolated: false,
            })
            .unwrap();
        let other = state.spaces[1].id.clone();
        state
            .apply(Command::MoveTab {
                tab_id: a.clone(),
                to_space_id: other,
                index: 0,
                pinned: false,
            })
            .unwrap();
        state
            .apply(Command::ActivateTab { tab_id: p.clone() })
            .unwrap();
        close_page_opened_tab(&mut state, &p, Some(&a)).unwrap();
        assert_eq!(
            visible_tabs(&state),
            [c],
            "not the opener in the other space"
        );
    }

    #[test]
    fn the_committed_url_changes_only_on_an_accepted_address() {
        let (mut state, ids) = with_tabs(&["https://a.example/"]);
        let tab = &ids[0];
        let mut committed = HashMap::new();
        let address = |url: &str| Event::AddressChanged(url.into());
        assert!(record_page_event(
            &mut state,
            &mut committed,
            tab,
            &address("https://b.example/")
        ));
        assert_eq!(committed[tab], "https://b.example/");
        // Not loadable (error page): refused, nothing recorded.
        assert!(!record_page_event(
            &mut state,
            &mut committed,
            tab,
            &address("chrome-error://chromewebdata/")
        ));
        assert_eq!(committed[tab], "https://b.example/");
        // Other events never touch it.
        assert!(record_page_event(
            &mut state,
            &mut committed,
            tab,
            &Event::TitleChanged("t".into())
        ));
        assert_eq!(committed[tab], "https://b.example/");
        // A typed navigation changes `tab.url` only.
        state
            .apply(Command::Navigate {
                input: "https://c.example/".into(),
            })
            .unwrap();
        assert_eq!(committed[tab], "https://b.example/");
    }

    #[test]
    fn blocking_changed_for_a_site_reloads_its_page_on_screen() {
        let (mut state, ids) = with_tabs(&["https://a.example/file.zip"]);
        let tab_id = ids[0].clone();
        let mut committed = HashMap::new();
        let effect = |state: &State, committed: &HashMap<_, _>, site: &str| {
            reload_for_shield(state, committed, Some(ids[0].clone()), site)
        };
        let reload = Effect::Reload {
            tab_id: tab_id.clone(),
        };
        // Nothing came, not even an error page.
        assert_eq!(effect(&state, &committed, "a.example"), reload);
        assert_eq!(effect(&state, &committed, "b.example"), Effect::SendState);
        // The typed address was a download: the page before it is still there.
        committed.insert(tab_id.clone(), "https://b.example/".into());
        assert_eq!(effect(&state, &committed, "b.example"), reload);
        assert_eq!(effect(&state, &committed, "a.example"), Effect::SendState);
        // It is still loading.
        state.tab_mut(&tab_id).unwrap().loading = true;
        for site in ["a.example", "b.example"] {
            assert_eq!(effect(&state, &committed, site), Effect::SendState);
        }
        // The page on screen is.
        committed.insert(tab_id.clone(), "https://a.example/file.zip".into());
        assert_eq!(effect(&state, &committed, "a.example"), reload);
        state.shield.enabled = false;
        assert_eq!(effect(&state, &committed, "a.example"), Effect::SendState);
        let none = reload_for_shield(&state, &committed, None, "a.example");
        assert_eq!(none, Effect::SendState);
    }

    #[test]
    fn the_session_saves_committed_urls_not_typed_targets() {
        let (mut state, ids) = with_tabs(&["https://a.example/", "https://b.example/"]);
        let mut committed = HashMap::new();
        committed.insert(ids[0].clone(), "https://a.example/done".to_owned());
        state
            .apply(Command::ActivateTab {
                tab_id: ids[0].clone(),
            })
            .unwrap();
        state
            .apply(Command::Navigate {
                input: "https://typed.example/".into(),
            })
            .unwrap();
        let saved = session_state(&state, &committed);
        assert_eq!(saved.spaces[0].tabs[0].url, "https://a.example/done");
        assert_eq!(
            saved.spaces[0].tabs[1].url, "https://b.example/",
            "no commit yet"
        );
        assert_eq!(
            state.spaces[0].tabs[0].url, "https://typed.example/",
            "state untouched"
        );
    }

    #[test]
    fn a_blank_popup_is_saved_without_the_title_its_opener_wrote() {
        let (mut state, ids) = with_tabs(&["opener.example"]);
        state.tab_mut(&ids[0]).unwrap().title = "Opener".into();
        let popup = state.open_page_tab(&ids[0], "about:blank", true).unwrap();
        state.tab_mut(&popup).unwrap().title = "Sign in to your bank".into();
        let saved = session_state(&state, &HashMap::new());
        assert_eq!(saved.spaces[0].tabs[0].title, "Opener");
        assert_eq!(saved.spaces[0].tabs[1].title, "");
    }

    #[test]
    fn a_click_on_a_notification_shows_its_tab_only_for_an_allowed_site() {
        let yes = Some(true);
        assert_eq!(notification_click(yes, false, None), ClickShows::Tab);
        for allowed in [None, Some(false)] {
            assert_eq!(
                notification_click(allowed, false, None),
                ClickShows::Nothing
            );
        }
        // The rest of a password must not go to the page.
        assert_eq!(notification_click(yes, true, None), ClickShows::Window);
        // The page opened a tab for the click; one from before the click gives way.
        let ago = |ms| Some(Duration::from_millis(ms));
        assert_eq!(notification_click(yes, false, ago(50)), ClickShows::Window);
        assert_eq!(notification_click(yes, false, ago(5000)), ClickShows::Tab);
    }

    #[test]
    fn a_sign_in_shows_the_server_or_the_proxy_that_asks() {
        let site = sign_in_request("https://a.example/x", None);
        assert_eq!(site.kind, ChromeDialogKind::SignIn { proxy: false });
        assert_eq!(site.url, "https://a.example/x");
        let proxy = sign_in_request("https://a.example/x", Some("http://proxy.example:3128"));
        assert_eq!(proxy.kind, ChromeDialogKind::SignIn { proxy: true });
        assert_eq!(proxy.url, "http://proxy.example:3128");
    }

    #[test]
    fn a_sign_in_ends_when_another_page_commits() {
        let (staging, app) = ("https://staging.example/x", "https://app.example/");
        // The asking page itself, also a later one of its origin.
        assert!(!sign_in_outdated(
            staging,
            Some(app),
            "https://staging.example/y"
        ));
        // The page left behind rewrites its address while the asking one loads.
        assert!(!sign_in_outdated(
            staging,
            Some(app),
            "https://app.example/#2"
        ));
        // The page that asked was replaced, or a new tab ended up elsewhere.
        assert!(sign_in_outdated(staging, Some(staging), app));
        assert!(sign_in_outdated(staging, None, app));
    }
}
