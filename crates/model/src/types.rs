//! Types of the bridge contract (`docs/contracts/bridge.md`). Serde is for the session file only.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::devices::SiteDevices;
use crate::extensions::{Extension, ExtensionInfo};
use crate::input::SearchEngine;

/// The full browser state: the chrome renders it after every change, the app saves it as the
/// session file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub active_space_id: String,
    pub compact: bool,
    pub spaces: Vec<Space>,
    pub shield: ShieldState,
    /// The user allowed protected content (Widevine DRM, #89): the browser may download and use
    /// Google's Widevine CDM. Off by default; written to the session only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protected_content: bool,
    /// The desktop shows faintly through the window ground. On by default; written to the
    /// session only when off.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub glass: bool,
    /// The user turned on security updates (#29): the browser fetches the current CRLSet and
    /// certificate data from Google. Off by default; written to the session only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub security_updates: bool,
    /// The user wants to hear of new versions (#191): the browser asks GitHub for the list of
    /// releases. Off by default; written to the session only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_versions: bool,
    /// The storage of every space without its own ([`Space::storage`]); `None` is the engine's
    /// default one. Clearing the shared site data replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_storage: Option<String>,
    /// The first-run screen is still open (#11): only a profile without a session starts with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub onboarding: bool,
    /// Developer mode: the chrome shows the UI only developers need. Off: Everyday mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub developer_mode: bool,
    /// The unpacked extensions the user added (#94). They load at the start of the browser, and only
    /// in Developer mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<Extension>,
    /// An extension that this run started with was removed: it runs until the next start.
    #[serde(skip)]
    pub extension_removed: bool,
    /// Vim mode: single keys scroll, search and switch tabs while a page has the focus. Off by
    /// default; written to the session only when on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vim_mode: bool,
    /// Where typed words are searched.
    #[serde(default, skip_serializing_if = "SearchEngine::is_default")]
    pub search_engine: SearchEngine,
    /// The colours of the window: light, dark, or as the desktop is set.
    #[serde(default, skip_serializing_if = "Appearance::is_default")]
    pub appearance: Appearance,
    /// The remembered answers about camera, microphone and notifications (#150), one entry per site
    /// and storage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub site_devices: Vec<SiteDevices>,
    /// The tabs the user closed, newest last, for [`Command::ReopenTab`]. In memory only.
    #[serde(skip)]
    pub closed: Vec<ClosedTab>,
}

/// The colours of the browser window. Web pages choose their own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    #[default]
    Light,
    Dark,
    /// Light or dark as the desktop is set, also when that changes.
    Desktop,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::Desktop];

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::Desktop => "Like the desktop",
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A tab the user closed: what it takes to open it again at its place.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosedTab {
    pub space_id: String,
    /// Position in the space's `pinned` or `tabs`.
    pub index: usize,
    pub pinned: bool,
    /// `http(s)` only.
    pub url: String,
    pub title: String,
}

/// A space: its own pinned tabs, tabs, active tab and split view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub icon: Icon,
    pub pinned: Vec<Tab>,
    pub tabs: Vec<Tab>,
    pub active_tab_id: Option<String>,
    pub split: Option<Split>,
    /// The space's bookmarks, separate from its pinned tabs. They have their own file
    /// (`bookmarks.rs`); only the session of an older version holds them.
    /// Shared between copies of the state: the app copies and compares it on every page event, and
    /// an import (#101) can bring thousands. Change them with [`Arc::make_mut`].
    #[serde(default, skip_serializing)]
    pub bookmarks: Arc<Vec<Bookmark>>,
    /// Whether the app records the space's history (default on).
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub history: bool,
    /// The space's own storage (cookies, site data, cache, permissions), a UUID: it has separate
    /// logins (#10). `None`: it shares [`State::shared_storage`]. Fixed when the space is
    /// created; clearing its site data gives it a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<String>,
}

fn on() -> bool {
    true
}

fn is_on(value: &bool) -> bool {
    *value
}

/// A bookmark: a committed `http(s)` URL and the page's title when it was added (page text,
/// shown as plain text only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: String,
    pub url: String,
    pub title: String,
}

/// Which part of a space's history `ClearHistory` deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRange {
    LastHour,
    LastDay,
    All,
}

impl HistoryRange {
    /// The earliest visit time (Unix seconds) that is deleted; `None` deletes everything.
    pub fn since(self, now: u64) -> Option<u64> {
        match self {
            Self::LastHour => Some(now.saturating_sub(3600)),
            Self::LastDay => Some(now.saturating_sub(86_400)),
            Self::All => None,
        }
    }
}

/// One tab. `url` is `about:blank` or a serialized (WHATWG) `http(s)` URL with a host.
/// `favicon` is `None` or a `data:image/` URL. A favicon is only ever drawn as an image (decoded
/// to pixels); it is never loaded or rendered as a document, so an SVG favicon cannot run script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub loading: bool,
}

/// Two tabs side by side; `ratio` is the width share of the left tab (0.2–0.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Split {
    pub left: String,
    pub right: String,
    pub ratio: f64,
}

/// Ad/tracker blocking status shown in the chrome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShieldState {
    /// Off means off everywhere.
    pub enabled: bool,
    /// The sites the user turned it off for ([`crate::shield_site`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_sites: Vec<String>,
    pub blocked_on_active_tab: u32,
}

/// The icons a space can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Icon {
    Home,
    Work,
    Code,
    Star,
    Heart,
    Book,
    Music,
    Globe,
}

/// One step of the page zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    /// Back to 100 %.
    Reset,
}

/// Commands from the chrome to the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Navigate {
        input: String,
    },
    NewTab {
        input: Option<String>,
    },
    ActivateTab {
        tab_id: String,
    },
    CloseTab {
        tab_id: String,
    },
    /// Open the last closed tab of the active space again, at its old place.
    ReopenTab,
    MoveTab {
        tab_id: String,
        to_space_id: String,
        /// Position within the target list (`pinned` or `tabs`); clamped to its length.
        index: usize,
        pinned: bool,
    },
    NewSpace {
        name: String,
        color: String,
        icon: Icon,
        /// With its own logins and site data (#10), or sharing them.
        isolated: bool,
    },
    ActivateSpace {
        space_id: String,
    },
    UpdateSpace {
        space_id: String,
        name: Option<String>,
        color: Option<String>,
        icon: Option<Icon>,
    },
    DeleteSpace {
        space_id: String,
    },
    SetCompact {
        compact: bool,
    },
    Split {
        split: Option<Split>,
    },
    GoBack,
    GoForward,
    Reload,
    /// Reload without the cache.
    ReloadUncached,
    /// Zoom the active page. Chromium keeps the zoom per site.
    Zoom {
        zoom: Zoom,
    },
    /// Print the active page.
    Print,
    OpenDevTools,
    SetShield {
        enabled: bool,
    },
    /// Turn blocking on or off for the pages of one site ([`crate::shield_site`]).
    SetSiteShield {
        site: String,
        enabled: bool,
    },
    /// Bookmark the active tab in the active space, or remove its bookmark (Ctrl+D).
    ToggleBookmark,
    /// Turn history recording of the active space on or off.
    SetHistory {
        enabled: bool,
    },
    /// Delete the active space's history in `range`.
    ClearHistory {
        range: HistoryRange,
    },
    /// Delete the cookies and site data the space uses, with those of every space that shares
    /// them (#10).
    ClearSiteData {
        space_id: String,
    },
    /// Delete the history, cookies and site data of every space (#11).
    ClearBrowsingData,
    /// Developer mode on, or Everyday mode.
    SetDeveloperMode {
        enabled: bool,
    },
    /// Let the user pick the folder of an unpacked extension; the app then adds it (#94).
    ChooseExtension,
    /// Sent by the app with what the folder's manifest says. Takes effect at the next start.
    AddExtension {
        folder: String,
        info: ExtensionInfo,
    },
    /// Forget an extension; its folder stays. Takes effect at the next start.
    RemoveExtension {
        folder: String,
    },
    SetSearchEngine {
        engine: SearchEngine,
    },
    /// The colours of the window; takes effect at once.
    SetAppearance {
        appearance: Appearance,
    },
    /// Turns Vim mode on or off; takes effect at once.
    SetVimMode {
        enabled: bool,
    },
    /// The user is done with the first-run screen.
    FinishOnboarding,
    /// Show the settings page. The chrome opens it itself; the app never gets this command.
    OpenSettings,
    /// Allow or stop protected content (Widevine, #89); takes effect at the next start.
    SetProtectedContent {
        enabled: bool,
    },
    /// Remove the remembered answers about camera and microphone for a site (#150).
    ForgetSiteDevices {
        storage: Option<String>,
        origin: String,
    },
    /// Turn the see-through window ground on or off; takes effect at once.
    SetGlass {
        enabled: bool,
    },
    /// Turn security updates (CRLSet, certificate data) on or off (#29). Off stops new requests at
    /// once; on takes effect at the next start.
    SetSecurityUpdates {
        enabled: bool,
    },
    /// Turn the question for new versions on or off (#191); takes effect at once.
    SetNewVersions {
        enabled: bool,
    },
    /// Download the shield's filter lists now (#82). The only thing that ever downloads them.
    UpdateFilterLists,
    /// Copy the bookmarks and the history of another browser's profile on this machine
    /// ([`crate::ImportSource`]) into a space (#101).
    Import {
        source_id: String,
        space_id: String,
    },
    ContentBounds {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}
