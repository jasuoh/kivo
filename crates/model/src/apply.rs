//! Applying bridge commands to the state.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use crate::devices::{Devices, SiteDevices};
use crate::input::{SearchEngine, loadable_url, origin, resolve_input};
use crate::types::{
    Bookmark, ClosedTab, Command, HistoryRange, Icon, ShieldState, Space, Split, State, Tab, Zoom,
};

/// What the app has to do after [`State::apply`] succeeded.
///
/// Every effect except the engine-only ones (`GoBack`, `GoForward`, `Reload`, `ReloadUncached`,
/// `Zoom`, `Print`, `OpenDevTools`, `ContentBounds`) means: the state changed, re-render the chrome.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Re-render the chrome from the current state.
    SendState,
    /// Load `url` in the tab (create its view if it has none), then re-render the chrome.
    Load {
        tab_id: String,
        url: String,
    },
    /// These tabs were removed: destroy their views, then re-render the chrome.
    Closed {
        tab_ids: Vec<String>,
    },
    GoBack {
        tab_id: String,
    },
    GoForward {
        tab_id: String,
    },
    Reload {
        tab_id: String,
    },
    ReloadUncached {
        tab_id: String,
    },
    Zoom {
        tab_id: String,
        zoom: Zoom,
    },
    Print {
        tab_id: String,
    },
    OpenDevTools {
        tab_id: String,
    },
    /// Delete the space's history in `range` (the app owns the history), then re-render.
    ClearHistory {
        space_id: String,
        range: HistoryRange,
    },
    /// Ask for the folder of an extension and add it (`Command::AddExtension`); no state changes.
    ChooseExtension,
    /// Download the filter lists (the app owns them); no state changes.
    UpdateFilterLists,
    /// Read the other browser's profile (the app does it) and add what it holds to the space.
    Import {
        source_id: String,
        space_id: String,
    },
    /// Lay the content views out in this rectangle (logical pixels, relative to the window).
    ContentBounds {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}

/// A command that cannot be applied; the state is unchanged. `Display` is the toast text.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelError {
    UnknownTab(String),
    UnknownSpace(String),
    LastSpace,
    NoActiveTab,
    InvalidColor(String),
    InvalidSplit(String),
    InvalidBounds,
    NotBookmarkable,
    NothingToReopen,
    ExtensionFolder,
    ExtensionKnown,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTab(id) => write!(f, "Tab {id} does not exist."),
            Self::UnknownSpace(id) => write!(f, "Space {id} does not exist."),
            Self::LastSpace => write!(f, "The last space cannot be deleted."),
            Self::NoActiveTab => write!(f, "There is no active tab."),
            Self::InvalidColor(c) => write!(f, "{c:?} is not a #rrggbb colour."),
            Self::InvalidSplit(why) => write!(f, "Invalid split view: {why}."),
            Self::InvalidBounds => write!(f, "Content bounds must be finite and not negative."),
            Self::NotBookmarkable => write!(f, "Only web pages can be bookmarked."),
            Self::NothingToReopen => write!(f, "No closed tab to reopen."),
            Self::ExtensionFolder => write!(
                f,
                "An extension's folder needs a full path without a comma."
            ),
            Self::ExtensionKnown => write!(f, "This extension is already in the list."),
        }
    }
}

impl std::error::Error for ModelError {}

/// Colour of the default space, and of restored spaces whose colour is invalid.
pub(crate) const DEFAULT_COLOR: &str = "#7c6cf2";

/// At most this many closed tabs are kept, over all spaces.
const MAX_CLOSED: usize = 25;

impl Default for State {
    /// One space "Personal" with no tabs.
    fn default() -> Self {
        let space = Space {
            id: new_id(),
            name: "Personal".into(),
            color: DEFAULT_COLOR.into(),
            icon: Icon::Home,
            pinned: Vec::new(),
            tabs: Vec::new(),
            active_tab_id: None,
            split: None,
            bookmarks: Arc::default(),
            history: true,
            storage: None,
        };
        Self {
            active_space_id: space.id.clone(),
            compact: false,
            spaces: vec![space],
            shield: ShieldState {
                off_sites: Vec::new(),
                enabled: true,
                blocked_on_active_tab: 0,
            },
            protected_content: false,
            glass: true,
            security_updates: false,
            new_versions: false,
            shared_storage: None,
            onboarding: false,
            developer_mode: false,
            extensions: Vec::new(),
            extension_removed: false,
            vim_mode: false,
            search_engine: SearchEngine::default(),
            site_devices: Vec::new(),
            closed: Vec::new(),
        }
    }
}

impl State {
    /// Applies one chrome command. On error the state is unchanged.
    pub fn apply(&mut self, command: Command) -> Result<Effect, ModelError> {
        match command {
            Command::OpenSettings => Ok(Effect::SendState),
            Command::NewTab { input } => {
                let input = input.as_deref().unwrap_or("");
                Ok(self.open_tab(&resolve_input(input, self.search_engine)))
            }
            Command::Navigate { input } => {
                let url = resolve_input(&input, self.search_engine);
                let space = self.active_space_mut();
                let Some(tab_id) = space.active_tab_id.clone() else {
                    return Ok(self.open_tab(&url));
                };
                if let Some(tab) = space
                    .pinned
                    .iter_mut()
                    .chain(&mut space.tabs)
                    .find(|t| t.id == tab_id)
                {
                    // Another site: the old one's favicon must not stay next to it, even if
                    // the new one never sends its own or the load ends on an error page.
                    if origin(&tab.url) != origin(&url) {
                        tab.favicon = None;
                    }
                    tab.url = url.clone();
                }
                Ok(Effect::Load { tab_id, url })
            }
            Command::ActivateTab { tab_id } => {
                let si = self.space_of_tab(&tab_id)?;
                self.active_space_id = self.spaces[si].id.clone();
                self.spaces[si].active_tab_id = Some(tab_id);
                Ok(Effect::SendState)
            }
            Command::CloseTab { tab_id } => {
                let closed = self.closed_tab(&tab_id);
                let effect = self.close_tab(&tab_id)?;
                self.closed.extend(closed);
                if self.closed.len() > MAX_CLOSED {
                    self.closed.remove(0);
                }
                Ok(effect)
            }
            Command::ReopenTab => {
                let i = self
                    .closed
                    .iter()
                    .rposition(|c| c.space_id == self.active_space_id)
                    .ok_or(ModelError::NothingToReopen)?;
                let closed = self.closed.remove(i);
                let tab_id = new_id();
                let space = self.active_space_mut();
                let list = if closed.pinned {
                    &mut space.pinned
                } else {
                    &mut space.tabs
                };
                let tab = Tab {
                    id: tab_id.clone(),
                    url: closed.url.clone(),
                    title: closed.title,
                    favicon: None,
                    loading: false,
                };
                list.insert(closed.index.min(list.len()), tab);
                space.active_tab_id = Some(tab_id.clone());
                Ok(Effect::Load {
                    tab_id,
                    url: closed.url,
                })
            }
            Command::MoveTab {
                tab_id,
                to_space_id,
                index,
                pinned,
            } => {
                let from = self.space_of_tab(&tab_id)?;
                let to = self.space_index(&to_space_id)?;
                let was_active =
                    self.spaces[from].active_tab_id.as_deref() == Some(tab_id.as_str());
                let (tab, pos) = take_tab(&mut self.spaces[from], &tab_id)
                    .ok_or_else(|| ModelError::UnknownTab(tab_id.clone()))?;
                if from != to {
                    after_removal(&mut self.spaces[from], &tab_id, pos);
                }
                let target = &mut self.spaces[to];
                let list = if pinned {
                    &mut target.pinned
                } else {
                    &mut target.tabs
                };
                list.insert(index.min(list.len()), tab);
                if (from == to && was_active) || target.active_tab_id.is_none() {
                    target.active_tab_id = Some(tab_id);
                }
                Ok(Effect::SendState)
            }
            Command::NewSpace {
                name,
                color,
                icon,
                isolated,
            } => {
                check_color(&color)?;
                let space = Space {
                    id: new_id(),
                    name,
                    color,
                    icon,
                    pinned: Vec::new(),
                    tabs: Vec::new(),
                    active_tab_id: None,
                    split: None,
                    bookmarks: Arc::default(),
                    history: true,
                    storage: isolated.then(new_id),
                };
                self.active_space_id = space.id.clone();
                self.spaces.push(space);
                Ok(Effect::SendState)
            }
            Command::ActivateSpace { space_id } => {
                self.space_index(&space_id)?;
                self.active_space_id = space_id;
                Ok(Effect::SendState)
            }
            Command::UpdateSpace {
                space_id,
                name,
                color,
                icon,
            } => {
                let si = self.space_index(&space_id)?;
                if let Some(color) = &color {
                    check_color(color)?;
                }
                let space = &mut self.spaces[si];
                if let Some(name) = name {
                    space.name = name;
                }
                if let Some(color) = color {
                    space.color = color;
                }
                if let Some(icon) = icon {
                    space.icon = icon;
                }
                Ok(Effect::SendState)
            }
            Command::DeleteSpace { space_id } => {
                let si = self.space_index(&space_id)?;
                if self.spaces.len() == 1 {
                    return Err(ModelError::LastSpace);
                }
                let space = self.spaces.remove(si);
                self.closed.retain(|c| c.space_id != space_id);
                if self.active_space_id == space_id {
                    self.active_space_id = self.spaces[si.min(self.spaces.len() - 1)].id.clone();
                }
                // The last shared space takes the shared storage with it: a later one starts empty.
                if space.storage.is_none() && self.spaces.iter().all(|s| s.storage.is_some()) {
                    self.shared_storage = Some(new_id());
                }
                self.drop_unused_site_devices();
                let tab_ids = space
                    .pinned
                    .into_iter()
                    .chain(space.tabs)
                    .map(|t| t.id)
                    .collect();
                Ok(Effect::Closed { tab_ids })
            }
            Command::SetCompact { compact } => {
                self.compact = compact;
                Ok(Effect::SendState)
            }
            Command::Split { split } => {
                let split = match split {
                    None => None,
                    Some(Split { left, right, ratio }) => {
                        let space = self.active_space_mut();
                        for id in [&left, &right] {
                            if !space.pinned.iter().chain(&space.tabs).any(|t| &t.id == id) {
                                return Err(ModelError::UnknownTab(id.clone()));
                            }
                        }
                        if left == right {
                            return Err(ModelError::InvalidSplit(
                                "both sides show the same tab".into(),
                            ));
                        }
                        if !ratio.is_finite() {
                            return Err(ModelError::InvalidSplit("ratio is not a number".into()));
                        }
                        Some(Split {
                            left,
                            right,
                            ratio: ratio.clamp(0.2, 0.8),
                        })
                    }
                };
                self.active_space_mut().split = split;
                Ok(Effect::SendState)
            }
            Command::SetShield { enabled } => {
                self.shield.enabled = enabled;
                Ok(Effect::SendState)
            }
            Command::SetSiteShield { site, enabled } => {
                self.shield.off_sites.retain(|s| *s != site);
                if !enabled {
                    self.shield.off_sites.push(site.clone());
                }
                // The user turns it off because the page on screen is broken. While it is off
                // everywhere, nothing changes for a page.
                let on_site = |tab: &mut Tab| crate::shield_site(&tab.url) == Some(site);
                let shown = self
                    .active_tab_id()
                    .ok()
                    .filter(|id| self.shield.enabled && self.tab_mut(id).is_some_and(on_site));
                Ok(match shown {
                    Some(tab_id) => Effect::Reload { tab_id },
                    None => Effect::SendState,
                })
            }
            Command::ToggleBookmark => {
                let tab_id = self.active_tab_id()?;
                let space = self.active_space_mut();
                let tab = space
                    .pinned
                    .iter()
                    .chain(&space.tabs)
                    .find(|t| t.id == tab_id)
                    .ok_or(ModelError::NoActiveTab)?;
                if !crate::input::is_web_url(&tab.url) {
                    return Err(ModelError::NotBookmarkable);
                }
                let (url, title) = (tab.url.clone(), tab.title.clone());
                let bookmarks = Arc::make_mut(&mut space.bookmarks);
                let before = bookmarks.len();
                bookmarks.retain(|b| b.url != url);
                if bookmarks.len() == before {
                    bookmarks.push(Bookmark {
                        id: new_id(),
                        url,
                        title,
                    });
                }
                Ok(Effect::SendState)
            }
            Command::SetHistory { enabled } => {
                self.active_space_mut().history = enabled;
                Ok(Effect::SendState)
            }
            Command::ClearHistory { range } => {
                let space_id = self.active_space_id.clone();
                // Closed tabs have no time: any range forgets them all.
                self.closed.retain(|c| c.space_id != space_id);
                Ok(Effect::ClearHistory { space_id, range })
            }
            Command::ClearSiteData { space_id } => {
                let si = self.space_index(&space_id)?;
                let shared = self.spaces[si].storage.is_none();
                let spaces = &self.spaces;
                self.closed.retain(|c| {
                    c.space_id != space_id
                        && !(shared
                            && spaces
                                .iter()
                                .any(|s| s.id == c.space_id && s.storage.is_none()))
                });
                // A new, empty storage: the app deletes one that no space uses any more.
                match &mut self.spaces[si].storage {
                    Some(own) => *own = new_id(),
                    None => self.shared_storage = Some(new_id()),
                }
                self.drop_unused_site_devices();
                Ok(Effect::SendState)
            }
            Command::ClearBrowsingData => {
                self.closed.clear();
                for own in self.spaces.iter_mut().filter_map(|s| s.storage.as_mut()) {
                    *own = new_id();
                }
                self.shared_storage = Some(new_id());
                self.drop_unused_site_devices();
                // They tell where the user was.
                self.shield.off_sites.clear();
                Ok(Effect::SendState)
            }
            Command::SetDeveloperMode { enabled } => {
                self.developer_mode = enabled;
                Ok(Effect::SendState)
            }
            Command::ChooseExtension => Ok(Effect::ChooseExtension),
            Command::AddExtension { folder, info } => {
                self.add_extension(folder, info)?;
                Ok(Effect::SendState)
            }
            Command::RemoveExtension { folder } => {
                self.remove_extension(&folder);
                Ok(Effect::SendState)
            }
            Command::SetSearchEngine { engine } => {
                self.search_engine = engine;
                Ok(Effect::SendState)
            }
            Command::FinishOnboarding => {
                self.onboarding = false;
                Ok(Effect::SendState)
            }
            Command::SetProtectedContent { enabled } => {
                self.protected_content = enabled;
                Ok(Effect::SendState)
            }
            Command::SetVimMode { enabled } => {
                self.vim_mode = enabled;
                Ok(Effect::SendState)
            }
            Command::ForgetSiteDevices { storage, origin } => {
                self.site_devices
                    .retain(|s| s.storage != storage || s.origin != origin);
                Ok(Effect::SendState)
            }
            Command::SetGlass { enabled } => {
                self.glass = enabled;
                Ok(Effect::SendState)
            }
            Command::SetSecurityUpdates { enabled } => {
                self.security_updates = enabled;
                Ok(Effect::SendState)
            }
            Command::SetNewVersions { enabled } => {
                self.new_versions = enabled;
                Ok(Effect::SendState)
            }
            Command::UpdateFilterLists => Ok(Effect::UpdateFilterLists),
            Command::Import {
                source_id,
                space_id,
            } => {
                self.space_index(&space_id)?;
                Ok(Effect::Import {
                    source_id,
                    space_id,
                })
            }
            Command::GoBack => Ok(Effect::GoBack {
                tab_id: self.active_tab_id()?,
            }),
            Command::GoForward => Ok(Effect::GoForward {
                tab_id: self.active_tab_id()?,
            }),
            Command::Reload => Ok(Effect::Reload {
                tab_id: self.active_tab_id()?,
            }),
            Command::ReloadUncached => Ok(Effect::ReloadUncached {
                tab_id: self.active_tab_id()?,
            }),
            Command::Zoom { zoom } => Ok(Effect::Zoom {
                tab_id: self.active_tab_id()?,
                zoom,
            }),
            Command::Print => Ok(Effect::Print {
                tab_id: self.active_tab_id()?,
            }),
            Command::OpenDevTools => Ok(Effect::OpenDevTools {
                tab_id: self.active_tab_id()?,
            }),
            Command::ContentBounds {
                x,
                y,
                width,
                height,
            } => {
                if [x, y, width, height]
                    .iter()
                    .any(|v| !v.is_finite() || *v < 0.0)
                {
                    return Err(ModelError::InvalidBounds);
                }
                Ok(Effect::ContentBounds {
                    x,
                    y,
                    width,
                    height,
                })
            }
        }
    }

    /// Closes a tab without keeping it for [`Command::ReopenTab`]: for tabs the user did not
    /// close. A page must not fill that list, and the tab of a download must not come back.
    pub fn close_tab(&mut self, tab_id: &str) -> Result<Effect, ModelError> {
        let si = self.space_of_tab(tab_id)?;
        let space = &mut self.spaces[si];
        let pos = take_tab(space, tab_id)
            .map(|(_, pos)| pos)
            .unwrap_or_default();
        after_removal(space, tab_id, pos);
        Ok(Effect::Closed {
            tab_ids: vec![tab_id.to_owned()],
        })
    }

    /// What to keep of an open tab when the user closes it; `None` if it shows no web page.
    fn closed_tab(&self, tab_id: &str) -> Option<ClosedTab> {
        let space = self.space_of(tab_id)?;
        let place = |list: &[Tab]| list.iter().position(|t| t.id == tab_id);
        let (index, pinned) = match place(&space.pinned) {
            Some(index) => (index, true),
            None => (place(&space.tabs)?, false),
        };
        let tab = if pinned {
            &space.pinned[index]
        } else {
            &space.tabs[index]
        };
        crate::input::is_web_url(&tab.url).then(|| ClosedTab {
            space_id: space.id.clone(),
            index,
            pinned,
            url: tab.url.clone(),
            title: tab.title.clone(),
        })
    }

    /// Whether the space has a bookmark for `url`.
    pub fn is_bookmarked(&self, space_id: &str, url: &str) -> bool {
        self.spaces
            .iter()
            .find(|s| s.id == space_id)
            .is_some_and(|s| s.bookmarks.iter().any(|b| b.url == url))
    }

    /// The storage the space's pages use (#10): its own, else the shared one. `None` is the
    /// engine's default storage.
    pub fn storage_of_space<'a>(&'a self, space: &'a Space) -> Option<&'a str> {
        space
            .storage
            .as_ref()
            .or(self.shared_storage.as_ref())
            .map(String::as_str)
    }

    /// The storage of the space that holds the tab.
    pub fn storage_of_tab(&self, tab_id: &str) -> Option<&str> {
        self.space_of(tab_id).and_then(|s| self.storage_of_space(s))
    }

    /// Every storage a space uses.
    pub fn storages(&self) -> HashSet<Option<String>> {
        let of = |s| self.storage_of_space(s).map(str::to_owned);
        self.spaces.iter().map(of).collect()
    }

    /// The remembered answers of a storage go with it.
    pub(crate) fn drop_unused_site_devices(&mut self) {
        let storages = self.storages();
        self.site_devices.retain(|s| storages.contains(&s.storage));
    }

    /// The remembered answers about camera, microphone and notifications for `origin` in the tab's storage.
    pub fn site_devices(&self, tab_id: &str, origin: &str) -> Option<&SiteDevices> {
        let storage = self.storage_of_tab(tab_id);
        self.site_devices
            .iter()
            .find(|s| s.storage.as_deref() == storage && s.origin == origin)
    }

    /// Remembers the user's answer about `devices` for `origin` in the tab's storage.
    pub fn remember_devices(&mut self, tab_id: &str, origin: &str, devices: Devices, allow: bool) {
        self.site_devices_mut(tab_id, origin)
            .remember(devices, allow);
    }

    /// Whether `origin` may show notifications in the tab's storage; `None`: not answered yet.
    pub fn site_notifications(&self, tab_id: &str, origin: &str) -> Option<bool> {
        self.site_devices(tab_id, origin)?.notifications
    }

    /// Remembers whether `origin` may show notifications in the tab's storage.
    pub fn remember_notifications(&mut self, tab_id: &str, origin: &str, allow: bool) {
        self.site_devices_mut(tab_id, origin).notifications = Some(allow);
    }

    /// The entry of `origin` in the tab's storage, a new one if it has none.
    fn site_devices_mut(&mut self, tab_id: &str, origin: &str) -> &mut SiteDevices {
        let storage = self.storage_of_tab(tab_id).map(str::to_owned);
        let known = self
            .site_devices
            .iter()
            .position(|s| s.storage == storage && s.origin == origin);
        let index = known.unwrap_or_else(|| {
            self.site_devices.push(SiteDevices {
                storage,
                origin: origin.to_owned(),
                allowed: Devices::default(),
                blocked: Devices::default(),
                notifications: None,
            });
            self.site_devices.len() - 1
        });
        &mut self.site_devices[index]
    }

    /// The space that holds the tab, if any.
    pub fn space_of(&self, tab_id: &str) -> Option<&Space> {
        self.space_of_tab(tab_id).ok().map(|i| &self.spaces[i])
    }

    /// The tab with this id in any space, for updates from the engine (url, title, favicon,
    /// loading).
    pub fn tab_mut(&mut self, tab_id: &str) -> Option<&mut Tab> {
        self.spaces
            .iter_mut()
            .flat_map(|s| s.pinned.iter_mut().chain(&mut s.tabs))
            .find(|t| t.id == tab_id)
    }

    /// Adds a tab a page opened (a popup, or a link opened in a new tab) right after its opener
    /// in the opener's space, without `NewTab` or [`resolve_input`]: `url` is used only if
    /// [`loadable_url`] accepts it, never searched. With `activate` the new tab becomes the
    /// active tab and its space the active space. Returns the new tab's id, or `None` if the
    /// opener is gone or the URL is refused. The caller loads the page (a popup arrives with its
    /// own browser).
    pub fn open_page_tab(
        &mut self,
        opener_tab_id: &str,
        url: &str,
        activate: bool,
    ) -> Option<String> {
        let url = loadable_url(url)?;
        let si = self.space_of_tab(opener_tab_id).ok()?;
        let tab = Tab {
            id: new_id(),
            url: url.clone(),
            title: url,
            favicon: None,
            loading: false,
        };
        let tab_id = tab.id.clone();
        let space = &mut self.spaces[si];
        let index = space
            .tabs
            .iter()
            .position(|t| t.id == opener_tab_id)
            .map_or(0, |i| i + 1);
        space.tabs.insert(index, tab);
        if activate {
            space.active_tab_id = Some(tab_id.clone());
            self.active_space_id = space.id.clone();
        }
        Some(tab_id)
    }

    fn open_tab(&mut self, url: &str) -> Effect {
        let tab = Tab {
            id: new_id(),
            url: url.to_owned(),
            title: url.to_owned(),
            favicon: None,
            loading: false,
        };
        let tab_id = tab.id.clone();
        let space = self.active_space_mut();
        space.tabs.push(tab);
        space.active_tab_id = Some(tab_id.clone());
        Effect::Load {
            tab_id,
            url: url.to_owned(),
        }
    }

    fn active_space_mut(&mut self) -> &mut Space {
        let id = &self.active_space_id;
        let i = self
            .spaces
            .iter()
            .position(|s| &s.id == id)
            .unwrap_or_default();
        &mut self.spaces[i]
    }

    fn active_tab_id(&mut self) -> Result<String, ModelError> {
        self.active_space_mut()
            .active_tab_id
            .clone()
            .ok_or(ModelError::NoActiveTab)
    }

    fn space_index(&self, space_id: &str) -> Result<usize, ModelError> {
        self.spaces
            .iter()
            .position(|s| s.id == space_id)
            .ok_or_else(|| ModelError::UnknownSpace(space_id.to_owned()))
    }

    /// Index of the space that holds the tab.
    fn space_of_tab(&self, tab_id: &str) -> Result<usize, ModelError> {
        self.spaces
            .iter()
            .position(|s| s.pinned.iter().chain(&s.tabs).any(|t| t.id == tab_id))
            .ok_or_else(|| ModelError::UnknownTab(tab_id.to_owned()))
    }
}

/// Removes the tab from the space; returns it and its position in `pinned ++ tabs`.
fn take_tab(space: &mut Space, tab_id: &str) -> Option<(Tab, usize)> {
    if let Some(i) = space.pinned.iter().position(|t| t.id == tab_id) {
        return Some((space.pinned.remove(i), i));
    }
    let i = space.tabs.iter().position(|t| t.id == tab_id)?;
    Some((space.tabs.remove(i), space.pinned.len() + i))
}

/// After a tab left the space: activate its neighbour if it was active, leave split view if it
/// was part of it.
fn after_removal(space: &mut Space, tab_id: &str, pos: usize) {
    if space.active_tab_id.as_deref() == Some(tab_id) {
        let order: Vec<&Tab> = space.pinned.iter().chain(&space.tabs).collect();
        let neighbour = order
            .get(pos)
            .or_else(|| pos.checked_sub(1).and_then(|p| order.get(p)));
        space.active_tab_id = neighbour.map(|t| t.id.clone());
    }
    if space
        .split
        .as_ref()
        .is_some_and(|s| s.left == tab_id || s.right == tab_id)
    {
        space.split = None;
    }
}

pub(crate) fn check_color(color: &str) -> Result<(), ModelError> {
    let ok = color.len() == 7
        && color.starts_with('#')
        && color[1..].bytes().all(|b| b.is_ascii_hexdigit());
    if ok {
        Ok(())
    } else {
        Err(ModelError::InvalidColor(color.to_owned()))
    }
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}
