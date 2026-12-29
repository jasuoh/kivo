//! The settings page and the first-run screen (#11): the same few choices. Settings cover the
//! content card; the first-run screen covers the window and takes every key until it is done.

use super::*;
use suvo_model::{Appearance, ImportSource, PageAccess, SearchEngine};

/// Longer names of spaces and of profiles are cut.
const SPACE_NAME_CHARS: usize = 30;
const PROFILE_NAME_CHARS: usize = 60;

/// The controls in focus order. A group of choices is one stop: the arrow keys choose in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    Mode,
    /// "Remove" for the extension at this index of `State::extensions`.
    Extension(usize),
    AddExtension,
    Engine,
    Appearance,
    SecurityUpdates,
    NewVersions,
    Blocking,
    /// "Block again" for the site at this index of `ShieldState::off_sites`.
    OffSite(usize),
    /// "Remove" for the site at this index of `State::site_devices`.
    Site(usize),
    /// The space to import into.
    ImportSpace,
    /// "Import" for the source at this index of [`ImportList::sources`].
    Import(usize),
    ClearData,
    Done,
}

/// The controls the settings or the first-run screen have now, in focus order.
pub(super) fn settings_stops(
    state: &State,
    sources: &[ImportSource],
    first_run: bool,
) -> Vec<Stop> {
    let mut stops = vec![Stop::Mode];
    // A new profile has no extensions, one space, no answers and no data to clear.
    if !first_run && shows_extensions(state) {
        stops.extend((0..state.extensions.len()).map(Stop::Extension));
        stops.push(Stop::AddExtension);
    }
    stops.push(Stop::Engine);
    if !first_run {
        stops.push(Stop::Appearance);
    }
    stops.extend([Stop::SecurityUpdates, Stop::NewVersions]);
    if !first_run {
        stops.push(Stop::Blocking);
        stops.extend((0..state.shield.off_sites.len()).map(Stop::OffSite));
        stops.extend((0..state.site_devices.len()).map(Stop::Site));
        if !sources.is_empty() && state.spaces.len() > 1 {
            stops.push(Stop::ImportSpace);
        }
    }
    stops.extend((0..sources.len()).map(Stop::Import));
    if !first_run {
        stops.push(Stop::ClearData);
    }
    stops.push(Stop::Done);
    stops
}

/// The settings or the first-run screen show what can be imported: the app answers with
/// [`Chrome::set_import_sources`]. Until then nobody looks for other browsers (#101).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListImportSources;

impl EventEmitter<ListImportSources> for Chrome {}

/// What can be imported from other browsers, and how the last import went.
#[derive(Default)]
pub(super) struct ImportList {
    sources: Vec<ImportSource>,
    status: String,
    running: bool,
}

/// In Developer mode, and as long as an extension still runs after leaving it.
fn shows_extensions(state: &State) -> bool {
    state.developer_mode || state.extensions_need_restart()
}

/// At most this many hosts of an extension are named.
const MAX_HOSTS: usize = 10;

/// What an extension can do to pages, in words.
fn access_text(access: &PageAccess) -> String {
    match access {
        PageAccess::Every => "Can read and change every page".into(),
        PageAccess::Only(hosts) if hosts.is_empty() => "No access to pages".into(),
        PageAccess::Only(hosts) => {
            let (named, rest) = hosts.split_at(hosts.len().min(MAX_HOSTS));
            let more = match rest.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            format!("Can read and change pages on {}{more}", named.join(", "))
        }
    }
}

pub(super) struct Settings {
    pub(super) first_run: bool,
    stops: Vec<(Stop, FocusHandle)>,
    /// The stop that has the focus, or gets it back.
    current: usize,
    /// The current stop was removed: the next frame gives the new one the focus.
    moved: bool,
    /// What had the focus before.
    return_focus: Option<FocusHandle>,
    /// The id of the space chosen for an import; until then it is the active one.
    import_into: Option<String>,
}

impl Settings {
    pub(super) fn new(first_run: bool, stops: Vec<Stop>, cx: &App) -> Self {
        let mut settings = Self {
            first_run,
            stops: Vec::new(),
            current: 0,
            moved: false,
            return_focus: None,
            import_into: None,
        };
        settings.set_stops(stops, cx);
        settings
    }

    /// The controls are these now. The focus of one that is gone moves to the one before it.
    fn set_stops(&mut self, stops: Vec<Stop>, cx: &App) {
        let place = |stop: Stop| stops.iter().position(|s| *s == stop);
        if let Some((current, _)) = self.stops.get(self.current) {
            let before = self.stops[..self.current].iter().rev();
            self.moved |= place(*current).is_none();
            self.current = std::iter::once(current)
                .chain(before.map(|(stop, _)| stop))
                .find_map(|stop| place(*stop))
                .unwrap_or(0);
        }
        self.stops = stops
            .iter()
            .map(|stop| {
                let handle = self.handle(*stop).cloned();
                let handle = handle.unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                (*stop, handle)
            })
            .collect();
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.stops.iter().position(|(_, h)| h.is_focused(window))
    }

    fn handle(&self, stop: Stop) -> Option<&FocusHandle> {
        self.stops.iter().find(|(s, _)| *s == stop).map(|(_, h)| h)
    }

    /// Every frame: keeps the focus on the controls, also when a page took it meanwhile.
    pub(super) fn hold_focus(&mut self, window: &mut Window, cx: &mut App) {
        match self.focused(window) {
            Some(index) => self.current = index,
            None => {
                if !self.moved {
                    self.return_focus = window.focused(cx);
                }
                window.focus(&self.stops[self.current].1, cx);
            }
        }
        self.moved = false;
    }

    /// After closing: gives the focus back unless something else took it.
    pub(super) fn release_focus(&self, fallback: &FocusHandle, window: &mut Window, cx: &mut App) {
        if self.focused(window).is_some() || window.focused(cx).is_none() {
            window.focus(self.return_focus.as_ref().unwrap_or(fallback), cx);
        }
    }
}

/// Whether the user asked for a page with `command`: it shows instead of the settings.
pub(super) fn shows_a_page(command: &Command) -> bool {
    matches!(
        command,
        Command::Navigate { .. }
            | Command::NewTab { .. }
            | Command::ActivateTab { .. }
            | Command::ActivateSpace { .. }
            | Command::NewSpace { .. }
            | Command::Split { .. }
            | Command::GoBack
            | Command::GoForward
            | Command::Reload
            | Command::ReloadUncached
    )
}

/// One choice of a group.
struct Choice {
    key: String,
    label: SharedString,
    detail: Option<&'static str>,
    selected: bool,
    pick: Pick,
}

/// What a choice does.
#[derive(Clone)]
enum Pick {
    Send(Command),
    /// The next import goes into the space with this id.
    ImportInto(String),
}

impl Chrome {
    pub fn is_settings_open(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| !s.first_run)
    }

    /// The user asked for a page outside the chrome (a click on its notification): closes the
    /// command bar, the menus and the settings, which would keep the keys or cover it. The app calls this
    /// before it shows and focuses the page.
    pub fn uncover_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus(window, cx);
        self.close_command_bar(window, cx);
        if self.is_settings_open() {
            self.close_settings(cx);
        }
    }

    /// Opens the settings page, or closes it. Not during the first-run screen.
    pub(super) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_command_bar(window, cx);
        match &self.settings {
            Some(settings) if settings.first_run => {}
            Some(_) => self.close_settings(cx),
            None => {
                if !self.import.running {
                    self.import.status.clear();
                }
                let stops = settings_stops(&self.state, &self.import.sources, false);
                self.settings = Some(Settings::new(false, stops, cx));
                cx.emit(ListImportSources);
                cx.notify();
            }
        }
    }

    /// After the state or the sources changed.
    pub(super) fn update_settings_stops(&mut self, cx: &mut Context<Self>) {
        if let Some(settings) = &mut self.settings {
            let first_run = settings.first_run;
            settings.set_stops(
                settings_stops(&self.state, &self.import.sources, first_run),
                cx,
            );
        }
    }

    /// The profiles of other browsers on this machine: the answer to [`ListImportSources`].
    pub fn set_import_sources(&mut self, sources: Vec<ImportSource>, cx: &mut Context<Self>) {
        self.import.sources = sources;
        self.update_settings_stops(cx);
        cx.notify();
    }

    /// How the import goes, or how it went (then `running` is false). The settings show it; the end
    /// is a toast if they are closed.
    pub fn set_import_status(
        &mut self,
        status: impl Into<String>,
        running: bool,
        cx: &mut Context<Self>,
    ) {
        self.import.status = status.into();
        self.import.running = running;
        if !running && self.settings.is_none() {
            self.show_error(self.import.status.clone(), cx);
        }
        cx.notify();
    }

    /// Closes the settings or the first-run screen and gives the focus back, before the app gets a
    /// command sent after this: the app moves the focus on from a page it hides.
    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.take() else {
            return;
        };
        let (this, window) = (cx.entity().downgrade(), self.window);
        cx.defer(move |cx| {
            window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        settings.release_focus(&this.focus, window, cx);
                        // As when the command bar closes: a page may wait on its dialog.
                        if let Some(tab) = active_tab(&this.state).map(|t| t.id.clone()) {
                            this.focus_dialog_of(&tab, cx);
                        }
                    })
                    .ok();
                })
                .ok();
        });
        cx.notify();
    }

    /// A key while the settings or the first-run screen are open. Returns whether it was used;
    /// the first-run screen uses all of them.
    pub(super) fn on_settings_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(settings) = &mut self.settings else {
            return false;
        };
        let first_run = settings.first_run;
        let m = &k.modifiers;
        if m.control || m.alt || m.platform {
            // The tab behind the settings is not what the user means to close.
            if !first_run && m.secondary(cx) && !m.alt && !m.shift && k.key == "w" {
                self.close_settings(cx);
                return true;
            }
            return first_run;
        }
        let current = settings.focused(window).unwrap_or(settings.current);
        let (stop, count) = (settings.stops[current].0, settings.stops.len());
        match k.key.as_str() {
            "escape" if !first_run => self.close_settings(cx),
            "tab" => {
                let step = if m.shift { count - 1 } else { 1 };
                settings.current = (current + step) % count;
                window.focus(&settings.stops[settings.current].1, cx);
                cx.notify();
            }
            // Like the default button of a dialog: the defaults are one key away.
            "enter" if first_run && !matches!(stop, Stop::Import(_)) => self.finish_settings(cx),
            "enter" | "space" => match stop {
                Stop::Mode | Stop::Engine | Stop::Appearance | Stop::ImportSpace => {}
                Stop::SecurityUpdates => self.toggle_security_updates(cx),
                Stop::NewVersions => self.toggle_new_versions(cx),
                Stop::Blocking => self.toggle_blocking(cx),
                Stop::OffSite(index) => self.block_again(index, cx),
                Stop::Site(index) => self.forget_site(index, cx),
                Stop::Import(index) => self.import_from(index, cx),
                Stop::Extension(index) => self.remove_extension(index, cx),
                Stop::AddExtension => self.send(Command::ChooseExtension, cx),
                Stop::ClearData => self.send(Command::ClearBrowsingData, cx),
                Stop::Done => self.finish_settings(cx),
            },
            "down" | "right" => self.choose_next(stop, 1, cx),
            "up" | "left" => self.choose_next(stop, -1, cx),
            _ => return first_run,
        }
        true
    }

    fn choose_next(&mut self, stop: Stop, step: isize, cx: &mut Context<Self>) {
        let choices = match stop {
            Stop::Mode => self.modes(),
            Stop::Engine => self.engines(),
            Stop::Appearance => self.appearances(),
            Stop::ImportSpace => self.import_spaces(),
            _ => return,
        };
        let selected = choices.iter().position(|c| c.selected).unwrap_or(0);
        let next = (selected as isize + step).rem_euclid(choices.len() as isize) as usize;
        self.pick(choices[next].pick.clone(), cx);
    }

    fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        match pick {
            Pick::Send(command) => self.send(command, cx),
            Pick::ImportInto(space_id) => {
                if let Some(settings) = &mut self.settings {
                    settings.import_into = Some(space_id);
                    cx.notify();
                }
            }
        }
    }

    /// The space an import goes to: the chosen one while it exists, else the active one.
    fn import_space(&self) -> &Space {
        let chosen = self.settings.as_ref().and_then(|s| s.import_into.as_ref());
        chosen
            .and_then(|id| self.state.spaces.iter().find(|s| s.id == *id))
            .unwrap_or_else(|| active_space(&self.state))
    }

    fn import_from(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(source) = self.import.sources.get(index) {
            let (source_id, space_id) = (source.id.clone(), self.import_space().id.clone());
            self.send(
                Command::Import {
                    source_id,
                    space_id,
                },
                cx,
            );
        }
    }

    fn toggle_security_updates(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.security_updates;
        self.send(Command::SetSecurityUpdates { enabled }, cx);
    }

    fn toggle_new_versions(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.new_versions;
        self.send(Command::SetNewVersions { enabled }, cx);
    }

    fn toggle_blocking(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.state.shield.enabled;
        self.send(Command::SetShield { enabled }, cx);
    }

    fn block_again(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(site) = self.state.shield.off_sites.get(index).cloned() {
            self.at_stop(Stop::OffSite(index));
            let enabled = true;
            self.send(Command::SetSiteShield { site, enabled }, cx);
        }
    }

    fn forget_site(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(site) = self.state.site_devices.get(index) {
            let (storage, origin) = (site.storage.clone(), site.origin.clone());
            self.at_stop(Stop::Site(index));
            self.send(Command::ForgetSiteDevices { storage, origin }, cx);
        }
    }

    fn remove_extension(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(extension) = self.state.extensions.get(index) {
            let folder = extension.folder.clone();
            self.at_stop(Stop::Extension(index));
            self.send(Command::RemoveExtension { folder }, cx);
        }
    }

    /// The user pressed the button of `stop`, which is about to go. A screen reader does that without
    /// a frame that would notice its focus.
    fn at_stop(&mut self, stop: Stop) {
        if let Some(settings) = &mut self.settings {
            let at = settings.stops.iter().position(|(s, _)| *s == stop);
            settings.current = at.unwrap_or(0);
        }
    }

    fn finish_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings.as_ref().is_some_and(|s| s.first_run) {
            // The new state closes the screen.
            self.send(Command::FinishOnboarding, cx);
        } else {
            self.close_settings(cx);
        }
    }

    fn modes(&self) -> Vec<Choice> {
        let developer = self.state.developer_mode;
        let mode = |enabled, key: &str, label, detail| Choice {
            key: key.into(),
            label: SharedString::new_static(label),
            detail: Some(detail),
            selected: enabled == developer,
            pick: Pick::Send(Command::SetDeveloperMode { enabled }),
        };
        vec![
            mode(
                false,
                "mode-everyday",
                "Everyday",
                "Developer tools stay out of the way.",
            ),
            mode(
                true,
                "mode-developer",
                "Developer",
                "Developer tools are in the command bar.",
            ),
        ]
    }

    fn engines(&self) -> Vec<Choice> {
        SearchEngine::ALL
            .into_iter()
            .map(|engine| Choice {
                key: format!("engine-{}", engine.name()),
                label: engine.name().into(),
                detail: None,
                selected: engine == self.state.search_engine,
                pick: Pick::Send(Command::SetSearchEngine { engine }),
            })
            .collect()
    }

    fn appearances(&self) -> Vec<Choice> {
        Appearance::ALL
            .into_iter()
            .map(|appearance| Choice {
                key: format!("appearance-{}", appearance.name()),
                label: appearance.name().into(),
                detail: None,
                selected: appearance == self.state.appearance,
                pick: Pick::Send(Command::SetAppearance { appearance }),
            })
            .collect()
    }

    fn import_spaces(&self) -> Vec<Choice> {
        let selected = &self.import_space().id;
        let spaces = self.state.spaces.iter().enumerate();
        spaces
            .map(|(index, space)| Choice {
                key: format!("import-space-{index}"),
                label: plain(&space.name, SPACE_NAME_CHARS).into(),
                detail: None,
                selected: space.id == *selected,
                pick: Pick::ImportInto(space.id.clone()),
            })
            .collect()
    }

    /// The settings page over the content card, or the first-run screen over the window.
    pub(super) fn settings_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let settings = self.settings.as_ref()?;
        let first_run = settings.first_run;
        let t = &self.theme;
        let look = self.look();
        let (key, title) = if first_run {
            ("onboarding", "Welcome to Suvo")
        } else {
            ("settings", "Settings")
        };
        let column = div()
            .w(px(t.size.command_bar_width))
            .max_w_full()
            // Centred while it fits, scrolled from its top otherwise.
            .my_auto()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(24.))
            .py(px(24.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("settings-title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(title)
                            .text_size(px(t.font.title))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(look.ink)
                            .child(title),
                    )
                    .when(first_run, |d| {
                        d.child(self.hint(
                            "Four choices, then you can browse. Change them any time in \
                             Settings (Ctrl+,).",
                        ))
                    }),
            )
            .child(
                self.section("Mode")
                    .child(self.choices("Mode", Stop::Mode, self.modes(), cx))
                    .child(self.hint("F12 opens DevTools in both.")),
            )
            .when(!first_run && shows_extensions(&self.state), |d| {
                d.child(self.extensions(cx))
            })
            .child(
                self.section("Search engine")
                    .child(self.choices("Search engine", Stop::Engine, self.engines(), cx))
                    .child(self.hint(
                        "What you type goes there only when you press Enter. Kagi needs an \
                         account.",
                    )),
            )
            .when(!first_run, |d| {
                d.child(
                    self.section("Appearance")
                        .child(self.choices("Appearance", Stop::Appearance, self.appearances(), cx))
                        .child(self.hint("The colours of the window. Pages choose their own.")),
                )
            })
            .child(self.security_updates(cx))
            .child(self.new_versions(cx))
            .when(!first_run, |d| d.child(self.blocking(cx)))
            .when(!first_run && !self.state.site_devices.is_empty(), |d| {
                d.child(self.sites(cx))
            })
            // A new user without another browser has nothing to import.
            .when(!first_run || !self.import.sources.is_empty(), |d| {
                d.child(self.import_section(first_run, cx))
            })
            .when(!first_run, |d| {
                d.child(
                    self.section("Clear data")
                        .child(self.hint(
                            "Deletes the history, cookies and site data of all spaces. Tabs and \
                             bookmarks stay.",
                        ))
                        .child(div().flex().child(self.action(
                            "clear-data",
                            "Clear data\u{2026}",
                            Stop::ClearData,
                            |this, cx| this.send(Command::ClearBrowsingData, cx),
                            cx,
                        ))),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(12.))
                    .child(self.hint(if first_run {
                        "Tab and arrow keys to choose, Enter to start"
                    } else {
                        "Changes are saved at once"
                    }))
                    .child(self.action(
                        "settings-done",
                        if first_run { "Start browsing" } else { "Done" },
                        Stop::Done,
                        |this, cx| this.finish_settings(cx),
                        cx,
                    )),
            );
        let ground: Hsla = if first_run {
            t.ground(&active_space(&self.state).color)
        } else {
            t.color.card.into()
        };
        Some(
            div()
                .id(key)
                .debug_selector(move || key.into())
                .role(if first_run { Role::Dialog } else { Role::Main })
                .aria_label(title)
                .absolute()
                .inset_0()
                .occlude()
                .overflow_y_scroll()
                .bg(ground)
                .when(!first_run, |d| d.rounded(px(t.radius.card)))
                .flex()
                .flex_col()
                .items_center()
                .px(px(24.))
                .child(column)
                .into_any_element(),
        )
    }

    fn section(&self, label: &'static str) -> Div {
        div().flex().flex_col().gap(px(8.)).child(
            div()
                .text_size(px(self.theme.font.row))
                .font_weight(FontWeight::MEDIUM)
                .text_color(self.look().ink)
                .child(label),
        )
    }

    fn hint(&self, text: impl Into<SharedString>) -> Div {
        div()
            .text_size(px(self.theme.font.caption))
            .text_color(self.look().ink_3)
            .child(text.into())
    }

    /// A group of choices, one of them selected; the selected one is the group's focus stop.
    fn choices(
        &self,
        label: &'static str,
        stop: Stop,
        choices: Vec<Choice>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        let look = self.look();
        let handle = self.settings.as_ref().and_then(|s| s.handle(stop)).cloned();
        div()
            .id(label)
            .role(Role::RadioGroup)
            .aria_label(label)
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .children(choices.into_iter().map(|choice| {
                let Choice {
                    key,
                    label,
                    detail,
                    selected,
                    pick,
                } = choice;
                let selector = key.clone();
                let focus = handle.clone();
                div()
                    .id(ElementId::Name(key.into()))
                    .debug_selector(move || selector.clone())
                    .when_some(focus.clone().filter(|_| selected), |d, h| d.track_focus(&h))
                    .role(Role::RadioButton)
                    .aria_toggled(selected.into())
                    .aria_label(label.clone())
                    .when_some(detail, |d, detail| d.aria_description(detail))
                    .min_w_0()
                    .min_h(px(t.size.row_height))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .rounded(px(t.radius.row))
                    .map(|d| match detail {
                        // Cards of equal width.
                        Some(_) => d.flex_1().px(px(12.)).py(px(8.)),
                        // Names of different length share the row by their length.
                        None => d.flex_auto().flex_shrink_0().items_center().px(px(8.)),
                    })
                    .bg(if selected {
                        look.active
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(if selected { look.ink } else { look.ink_2 })
                    .when(!selected, |d| {
                        d.hover(move |s| s.bg(look.hover).text_color(look.ink))
                    })
                    .border(px(look.ring_width))
                    .border_color(if selected {
                        gpui::transparent_black()
                    } else {
                        look.line
                    })
                    .focus_visible(move |s| s.border_color(look.ring))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(handle) = &focus {
                            window.focus(handle, cx);
                        }
                        this.pick(pick.clone(), cx);
                    }))
                    .child(label)
                    .when_some(detail, |d, detail| d.child(self.hint(detail)))
            }))
    }

    /// The "Security updates" switch (#29) with what it sends and where.
    fn security_updates(&self, cx: &Context<Self>) -> impl IntoElement {
        const LABEL: &str = "Security updates";
        const TEXT: &str = "Fetches lists of revoked and trusted certificates from Google every \
                            five hours; Google sees your IP address, browser version, \
                            language and basic facts about your computer. Starts after a \
                            restart, stops at once.";
        let (stop, on) = (Stop::SecurityUpdates, self.state.security_updates);
        let toggle = Self::toggle_security_updates;
        self.switch("security-updates", LABEL, TEXT, stop, on, toggle, cx)
    }

    /// The "New versions" switch (#191) with what it sends and where.
    fn new_versions(&self, cx: &Context<Self>) -> impl IntoElement {
        const LABEL: &str = "New versions";
        const TEXT: &str = "Asks GitHub at once, at every start and once a day whether there is a newer \
                            Suvo, and tells you in the sidebar; GitHub sees your IP address and \
                            browser version. You install it yourself.";
        let (stop, on) = (Stop::NewVersions, self.state.new_versions);
        let toggle = Self::toggle_new_versions;
        self.switch("new-versions", LABEL, TEXT, stop, on, toggle, cx)
    }

    /// The switch for blocking everywhere, and the sites it is off for, each with "Block again".
    fn blocking(&self, cx: &Context<Self>) -> impl IntoElement {
        const LABEL: &str = "Block ads and trackers";
        const TEXT: &str = "The shield next to the address turns it off for a single site.";
        let (stop, on) = (Stop::Blocking, self.state.shield.enabled);
        let toggle = Self::toggle_blocking;
        let sites = self.state.shield.off_sites.iter().enumerate();
        let sites = sites.map(|(index, site)| {
            let name = plain(site, self.theme.size.title_max_chars);
            self.row(
                ("off-site", index),
                name,
                "Ads and trackers are not blocked".into(),
            )
            .child(self.action(
                format!("block-again-{index}"),
                "Block again",
                Stop::OffSite(index),
                move |this, cx| this.block_again(index, cx),
                cx,
            ))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.switch("blocking", LABEL, TEXT, stop, on, toggle, cx))
            .children(sites.collect::<Vec<_>>())
    }

    /// A setting that is on or off, with a text under its name.
    #[allow(clippy::too_many_arguments)]
    fn switch(
        &self,
        id: &'static str,
        label: &'static str,
        text: &'static str,
        stop: Stop,
        on: bool,
        toggle: fn(&mut Self, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = &self.theme;
        let look = self.look();
        let handle = self.settings.as_ref().and_then(|s| s.handle(stop));
        let (width, height) = (t.size.icon_button, t.size.icon);
        let knob = height - 4.0;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .when_some(handle, |d, h| d.track_focus(h))
            .role(Role::Switch)
            .aria_toggled(on.into())
            .aria_label(label)
            .aria_description(text)
            .flex()
            .items_center()
            .gap(px(16.))
            // The focus ring sits outside the text column.
            .px(px(8.))
            .py(px(6.))
            .mx(px(-8. - look.ring_width))
            .rounded(px(t.radius.row))
            .hover(move |s| s.bg(look.hover))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |this, _, _, cx| toggle(this, cx)))
            .child(
                self.section(label)
                    .gap(px(4.))
                    .flex_1()
                    .min_w_0()
                    .child(self.hint(text)),
            )
            .child(
                div()
                    .w(px(width))
                    .h(px(height))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(2.))
                    .rounded_full()
                    .when(on, |d| d.justify_end().bg(look.ring))
                    .when(!on, |d| d.bg(look.active))
                    .child(div().size(px(knob)).rounded_full().bg(if on {
                        t.color.card.into()
                    } else {
                        look.ink_2
                    })),
            )
    }

    /// "Import bookmarks and history" (#101): where to, and a row for each profile found.
    fn import_section(&self, first_run: bool, cx: &Context<Self>) -> impl IntoElement {
        let look = self.look();
        let sources = &self.import.sources;
        let rows = sources.iter().enumerate().map(|(index, source)| {
            let profile = plain(&source.profile, PROFILE_NAME_CHARS);
            div()
                .id(("import", index))
                .role(Role::ListItem)
                .aria_label(format!("{}. {profile}", source.browser))
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(self.theme.font.row))
                                .text_color(look.ink)
                                .child(source.browser.clone()),
                        )
                        .child(self.hint(profile)),
                )
                .child(self.action(
                    format!("import-{index}"),
                    "Import",
                    Stop::Import(index),
                    move |this, cx| this.import_from(index, cx),
                    cx,
                ))
        });
        let text = if sources.is_empty() {
            "No profile of Chrome, Chromium, Brave or Firefox was found on this computer."
        } else {
            "Copies the bookmarks and the last 90 days of history. Passwords and cookies are not \
             read, and nothing leaves this computer."
        };
        let pick_space = !first_run && !sources.is_empty() && self.state.spaces.len() > 1;
        self.section("Import bookmarks and history")
            .debug_selector(|| "import".into())
            .child(self.hint(text))
            .when(pick_space, |d| {
                d.child(self.hint("Into the space")).child(self.choices(
                    "Into the space",
                    Stop::ImportSpace,
                    self.import_spaces(),
                    cx,
                ))
            })
            .children(rows.collect::<Vec<_>>())
            .when(!self.import.status.is_empty(), |d| {
                d.child(
                    self.hint(self.import.status.clone())
                        .id("import-status")
                        .debug_selector(|| "import-status".into())
                        .role(Role::Status)
                        .aria_label(self.import.status.clone())
                        .text_color(look.ink_2),
                )
            })
    }

    /// The remembered answers about camera, microphone and notifications (#150), each with "Remove".
    fn sites(&self, cx: &Context<Self>) -> impl IntoElement {
        let rows = self.state.site_devices.iter().enumerate();
        let rows = rows.map(|(index, site)| {
            let mut answers = Vec::new();
            for (word, allow, devices) in [
                ("Allowed", true, site.allowed),
                ("Blocked", false, site.blocked),
            ] {
                let devices = devices.any().then(|| devices.label());
                let notifications = site.notifications == Some(allow);
                let list: Vec<_> = devices
                    .into_iter()
                    .chain(notifications.then_some("notifications"))
                    .collect();
                if !list.is_empty() {
                    answers.push(format!("{word}: {}", list.join(", ")));
                }
            }
            // Only spaces with their own logins need a name: the others share one storage.
            let own = site.storage.is_some() && site.storage != self.state.shared_storage;
            let space = own.then(|| {
                let spaces = self.state.spaces.iter();
                spaces.into_iter().find(|s| s.storage == site.storage)
            });
            if let Some(space) = space.flatten() {
                answers.push(format!("in {}", space.name));
            }
            let answers = answers.join(", ");
            self.row(("site", index), site.origin.clone(), answers)
                .child(self.action(
                    format!("forget-site-{index}"),
                    "Remove",
                    Stop::Site(index),
                    move |this, cx| this.forget_site(index, cx),
                    cx,
                ))
        });
        self.section("Site permissions")
            .debug_selector(|| "site-devices".into())
            .child(self.hint("Sites Suvo remembers your answer for. Removed, they ask again."))
            .children(rows.collect::<Vec<_>>())
    }

    /// The extensions (#94): what each can read, whether it runs, and "Remove".
    fn extensions(&self, cx: &Context<Self>) -> impl IntoElement {
        let rows = self.state.extensions.iter().enumerate();
        let rows = rows.map(|(index, extension)| {
            let (name, detail) = match &extension.info {
                Some(info) => {
                    let runs = match extension.loaded {
                        true => "On",
                        false if self.state.developer_mode => "On after a restart",
                        false => "Off",
                    };
                    (
                        format!("{} {}", info.name, info.version),
                        format!("{runs}. {}.", access_text(&info.access)),
                    )
                }
                None => (
                    plain(&extension.folder, 300),
                    "Off: it cannot be loaded. Remove it and add it again to see why.".into(),
                ),
            };
            self.row(("extension", index), name, detail)
                .debug_selector(move || format!("extension-{index}"))
                .child(self.action(
                    format!("remove-extension-{index}"),
                    "Remove",
                    Stop::Extension(index),
                    move |this, cx| this.remove_extension(index, cx),
                    cx,
                ))
        });
        let rows = rows.collect::<Vec<_>>();
        self.section("Extensions")
            .debug_selector(|| "extensions".into())
            .child(self.hint(
                "Adds panels such as React, Vue or Redux DevTools to DevTools, from an unpacked \
                 folder. An extension runs in every space.",
            ))
            .children(rows)
            .when(self.state.extensions_need_restart(), |d| {
                d.child(
                    self.hint("Restart Suvo to apply the changes.")
                        .debug_selector(|| "extensions-restart".into())
                        .text_color(self.look().ink),
                )
            })
            .child(div().flex().child(self.action(
                "add-extension",
                "Add extension\u{2026}",
                Stop::AddExtension,
                |this, cx| this.send(Command::ChooseExtension, cx),
                cx,
            )))
    }

    /// An entry of a list: its name over a line about it. The caller adds the button.
    fn row(&self, id: impl Into<ElementId>, name: String, detail: String) -> Stateful<Div> {
        div()
            .id(id)
            .role(Role::ListItem)
            .aria_label(format!("{name}. {detail}"))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(self.theme.font.row))
                            .text_color(self.look().ink)
                            .child(name),
                    )
                    .child(self.hint(detail)),
            )
    }

    fn action(
        &self,
        key: impl Into<SharedString>,
        label: &'static str,
        stop: Stop,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        let look = self.look();
        let handle = self.settings.as_ref().and_then(|s| s.handle(stop));
        let key = key.into();
        div()
            .id(ElementId::Name(key.clone()))
            .debug_selector(move || key.to_string())
            .when_some(handle, |d, h| d.track_focus(h))
            .role(Role::Button)
            .aria_label(label)
            .h(px(t.size.row_height))
            .px(px(14.))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(t.radius.small))
            .text_size(px(t.font.row))
            .text_color(look.ink)
            .bg(look.active)
            .hover(move |s| s.bg(look.hover))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |this, _, _, cx| run(this, cx)))
            .child(label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_list_of_hosts_is_cut() {
        let hosts = |n: usize| PageAccess::Only((0..n).map(|i| format!("h{i}")).collect());
        assert_eq!(access_text(&hosts(0)), "No access to pages");
        assert_eq!(
            access_text(&hosts(2)),
            "Can read and change pages on h0, h1"
        );
        assert!(access_text(&hosts(12)).ends_with("h9 and 2 more"));
    }
}
