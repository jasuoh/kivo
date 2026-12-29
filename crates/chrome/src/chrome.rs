//! The chrome view: window ground, sidebar, content card and command bar.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod find_bar;
mod page_menu;
mod prompt;
mod settings;
mod space_panel;
mod tab_menu;
mod vim;

use gpui::{
    Animation, AnimationExt, AnyView, AnyWindowHandle, App, Bounds, BoxShadow, ClickEvent, Context,
    CursorStyle, Div, DragMoveEvent, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    RenderImage, Role, SharedString, Stateful, Subscription, Transformation, Window,
    WindowAppearance, WindowBackgroundAppearance, canvas, div, ease_out_quint, img, percentage,
    point, prelude::*, px, relative, svg,
};
use suvo_model::downloads::{Download, DownloadState, can_open, status_text};
use suvo_model::{Appearance, Command, DeviceUse, History, Icon, Space, Split, State, Tab, Zoom};

use crate::confirm::{self, Question};
use crate::dialog::{DialogKind, DialogReply, DialogRequest, Dialogs, OpenDialog, origin, says};
use crate::favicon;
use crate::palette::{
    self, BarMode, Suggestion, SuggestionKind, new_space_command, plain, suggestions,
    without_userinfo,
};
use crate::text_input::{Changed, InputColors, TextInput};
use crate::theme::{Theme, mix};
use find_bar::Find;
pub use find_bar::{FindAction, FindKind};
use page_menu::{MenuKey, PageMenu, menu_key};
pub use page_menu::{PageMenuAction, PageMenuItem, PageMenuReply};
use prompt::Prompts;
pub use prompt::{DeviceReply, NotificationReply, PROMPT_INPUT_DELAY, ProtectedContentReply};
pub use settings::ListImportSources;
use settings::{ImportList, Settings, settings_stops, shows_a_page};
use space_panel::SpacePanel;
use tab_menu::TabMenu;
use vim::VimHelp;
pub use vim::{Hint, VimLabel};

/// The browser chrome. Render it as the window's root view, feed it every new
/// `suvo_model::State` with [`Chrome::set_state`], and subscribe to the `Command`s it
/// emits (`cx.subscribe(&chrome, |chrome, command: &Command, cx| ...)`). Subscribe inside the
/// window's build closure: the first frame already reports `ContentBounds`.
pub struct Chrome {
    state: State,
    theme: Theme,
    /// The desktop is set to dark colours; it counts for [`Appearance::Desktop`].
    desktop_dark: bool,
    focus: FocusHandle,
    /// Has the focus after a page ended a sign-in ([`Chrome::rest_focus`]).
    resting: FocusHandle,
    input: Entity<TextInput>,
    bar: Option<Bar>,
    /// Focus handles of the focusable controls, by a stable key ("tab:<id>", "new-tab", ...).
    handles: HashMap<String, FocusHandle>,
    content_bounds: Option<Bounds<Pixels>>,
    /// The pages (`crates/webview` views) by tab id; only the visible tabs' views are drawn.
    views: HashMap<String, AnyView>,
    /// The address of the page each tab really shows ([`Chrome::set_page_urls`]).
    page_urls: HashMap<String, String>,
    /// The width of the content card, or of both cards of a split view with their gap.
    card_width: f32,
    /// Tabs without a loaded page (discarded, or restored and not shown yet): drawn dimmed.
    discarded: HashSet<String>,
    /// The active page is fullscreen: Escape asks to leave it ([`ExitFullscreen`]).
    fullscreen: bool,
    /// The fullscreen notice and the generation of its timer.
    fullscreen_notice: Option<u64>,
    fade: Fade,
    toast: Option<(String, u64)>,
    /// The running build is outdated ([`Chrome::set_build_outdated`]).
    build_outdated: bool,
    /// A newer version and its page ([`Chrome::set_new_version`]).
    new_version: Option<(String, String)>,
    /// The user closed the notice about either; it stays away until the browser restarts.
    build_notice_dismissed: bool,
    toast_generation: u64,
    /// Space a keyboard switch (Ctrl+1..9) is heading to: shown without the cross-fade.
    /// Cleared by the next state update, whether or not the switch landed.
    instant_switch: Option<String>,
    /// Compact mode: the sidebar overlay that slides in from the left edge.
    peek: Peek,
    /// Whether the drag in progress (if any) is a tab, not the split view divider.
    tab_drag: bool,
    /// The `State::glass` the window's background was last set to.
    glass_shown: Option<bool>,
    /// JavaScript dialogs and sign-ins, tab-modal: drawn over their tab's slot only.
    dialogs: Dialogs,
    dialog_ui: HashMap<String, DialogUi>,
    /// A tab whose dialog takes keyboard focus at the next frame if the tab is on screen.
    focus_dialog: Option<String>,
    /// The command waiting for the user's answer ([`confirm::question`]).
    confirm: Option<Confirm>,
    /// The settings page or the first-run screen (#11).
    settings: Option<Settings>,
    /// Find in page, by tab id.
    finds: HashMap<String, Find>,
    /// Tabs whose page is in insert mode ([`Chrome::set_vim_label`]).
    vim_insert: HashSet<String>,
    /// Link hints over a page, by tab id ([`Chrome::set_hints`]).
    hints: HashMap<String, Vec<Hint>>,
    /// The list of Vim keys, while it is open.
    vim_help: Option<VimHelp>,
    /// The open context menu of a page.
    page_menu: Option<PageMenu>,
    /// The targets of links by the tab that shows them ([`Chrome::set_link_target`]), and whether
    /// the label is at the right, because it lay over the pointer.
    link_targets: HashMap<String, (String, bool)>,
    /// The tab rows, scrolled to the active one when it changes.
    tab_scroll: gpui::ScrollHandle,
    tab_menu: Option<TabMenu>,
    space_panel: Option<SpacePanel>,
    window: AnyWindowHandle,
    /// Decoded favicons by their `data:` URL (`None`: refused, the letter tile shows).
    favicons: HashMap<String, Option<Arc<RenderImage>>>,
    /// Origins of the pages that opened popups, by tab id, while the popup still shows the empty
    /// page its opener can write ([`Chrome::set_opener`]).
    openers: HashMap<String, String>,
    /// The local history the command bar searches ([`Chrome::set_history`]); the app owns and
    /// writes it.
    history: Rc<RefCell<History>>,
    /// What the command bar says about the filter lists ([`Chrome::set_filter_lists`]).
    filter_lists: String,
    /// What the settings offer to import ([`Chrome::set_import_sources`]).
    import: ImportList,
    /// This run's downloads, newest first ([`Chrome::set_downloads`]).
    downloads: Vec<Download>,
    /// The panel with them is folded away behind its button.
    downloads_folded: bool,
    /// The prompts of pages ([`prompt`]).
    prompts: Prompts,
    /// Tabs whose page uses the camera or the microphone ([`Chrome::set_devices_in_use`]).
    devices_in_use: Vec<(String, DeviceUse)>,
    _subscriptions: Vec<Subscription>,
}

/// A question of the chrome itself, modal to the whole window.
struct Confirm {
    command: Command,
    question: Question,
    accept: FocusHandle,
    cancel: FocusHandle,
    /// What had the focus before the question took it ([`Confirm::hold_focus`]).
    return_focus: Option<FocusHandle>,
}

impl Confirm {
    /// Every frame: puts the focus on Cancel unless a button has it, also when a page's popup
    /// took it meanwhile. The answer gives it back.
    fn hold_focus(&mut self, window: &mut Window, cx: &mut gpui::App) {
        if self.accept.is_focused(window) || self.cancel.is_focused(window) {
            return;
        }
        self.return_focus = window.focused(cx);
        window.focus(&self.cancel, cx);
    }
}

/// The controls of an open dialog.
struct DialogUi {
    /// The prompt's answer or the sign-in's user name.
    input: Entity<TextInput>,
    password: Entity<TextInput>,
    accept: FocusHandle,
    cancel: FocusHandle,
    block_box: FocusHandle,
    /// "Don't allow more dialogs from this site" is ticked.
    block: bool,
}

/// Gap between the two cards in split view.
const SPLIT_GAP: f32 = 8.0;

/// The hairline edge of a card; the page lies inside it.
const CARD_EDGE: f32 = 1.0;

/// The controls in the bar on top of a tab's page.
const PAGE_BAR_KEYS: [&str; 7] = [
    "back", "forward", "reload", "address", "bookmark", "split", "shield",
];

/// Ratio change per arrow key on the split view divider.
const SPLIT_STEP: f64 = 0.05;

/// The sidebar overlay of compact mode. `from` is how far it was slid in (0 hidden, 1 shown)
/// when the current slide started, so a slide reverses from where it is (interruptible).
struct Peek {
    open: bool,
    from: f32,
    started: Instant,
    generation: u64,
}

/// A tab being dragged: dropped on a tab row, the pinned grid or a space it becomes a
/// `MoveTab`. Chrome-internal: it is never dropped into a page (contract, Trust).
#[derive(Clone)]
struct DraggedTab {
    tab_id: String,
}

/// The split view divider being dragged.
struct DraggedDivider;

/// What follows the pointer while a tab is dragged.
struct TabPreview {
    label: SharedString,
    look: Look,
    theme: Theme,
}

impl Render for TabPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .h(px(t.size.row_height))
            .max_w(px(t.size.sidebar_width - 2.0 * t.size.sidebar_padding))
            .px(px(t.size.sidebar_padding + 4.0))
            .flex()
            .items_center()
            .rounded(px(t.radius.row))
            .bg(t.color.overlay)
            .border_1()
            .border_color(self.look.line)
            .font_family(t.font.family.clone())
            .text_size(px(t.font.row))
            .text_color(self.look.ink)
            .child(div().truncate().child(self.label.clone()))
    }
}

/// The name of a pinned tab or an icon button, shown while the pointer rests on it.
struct Tooltip {
    label: SharedString,
    theme: Theme,
}

/// What an element shows while the pointer rests on it. Not while the command bar, a menu or a
/// panel is open: a click that opened it leaves the pointer on the button.
fn tooltip<L: Into<SharedString>>(
    label: L,
    theme: &Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static + use<L> {
    let (label, theme) = (label.into(), theme.clone());
    move |_, cx| {
        let (label, theme) = (label.clone(), theme.clone());
        cx.new(|_| Tooltip { label, theme }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .debug_selector(|| "tooltip".into())
            .max_w(px(t.size.sidebar_width))
            .px(px(t.size.sidebar_padding))
            .py(px(4.))
            .rounded(px(t.radius.small))
            .bg(t.color.overlay)
            .border_1()
            .border_color(t.color.line)
            .font_family(t.font.family.clone())
            .text_size(px(t.font.caption))
            .text_color(t.color.ink)
            // The end counts too: a shortcut, or what a button does with a file.
            .child(
                div()
                    .line_clamp(4)
                    .text_ellipsis()
                    .child(self.label.clone()),
            )
    }
}

/// The divider follows the pointer itself; its drag shows nothing extra.
struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct Bar {
    mode: BarMode,
    /// The row Enter runs; none while nothing is typed and no row is chosen.
    selected: Option<usize>,
    suggestions: Vec<Suggestion>,
    return_focus: Option<FocusHandle>,
}

/// Cross-fade of the ground colour after a space switch.
struct Fade {
    from: Hsla,
    to: Hsla,
    started: Instant,
    generation: u64,
}

impl EventEmitter<Command> for Chrome {}

/// Escape was pressed while the active page is fullscreen ([`Chrome::set_fullscreen`]): the
/// app leaves fullscreen on the visible pages. Emitted whatever has keyboard focus (Trust:
/// "Escape always leaves fullscreen").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitFullscreen;

impl EventEmitter<ExitFullscreen> for Chrome {}

/// The user answered a page's JavaScript dialog ([`Chrome::show_dialog`]).
impl EventEmitter<DialogReply> for Chrome {}

/// The user acted on a download in the sidebar's downloads panel ([`Chrome::set_downloads`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadAction {
    Cancel(u32),
    /// Offered only when [`can_open`] allows it; the app checks again.
    Open(u32),
    ShowInFolder(u32),
}

impl EventEmitter<DownloadAction> for Chrome {}

/// Most downloads the sidebar panel shows (the newest).
const DOWNLOADS_SHOWN: usize = 4;

impl Focusable for Chrome {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The command of a shortcut that a focused page gets before the chrome.
fn page_command(k: &gpui::Keystroke, cx: &App) -> Option<Command> {
    let m = &k.modifiers;
    let ctrl = m.secondary(cx);
    let zoom = |zoom| Some(Command::Zoom { zoom });
    match (k.key.as_str(), ctrl, m.shift, m.alt) {
        ("left", false, false, true) => Some(Command::GoBack),
        ("right", false, false, true) => Some(Command::GoForward),
        ("r", true, false, false) | ("f5", false, false, false) => Some(Command::Reload),
        ("r", true, true, false) | ("f5", true, false, false) | ("f5", false, true, false) => {
            Some(Command::ReloadUncached)
        }
        ("+" | "=" | "add", true, _, false) => zoom(Zoom::In),
        ("-" | "_" | "subtract", true, _, false) => zoom(Zoom::Out),
        ("0", true, false, false) => zoom(Zoom::Reset),
        ("p", true, false, false) => Some(Command::Print),
        _ => None,
    }
}

impl Chrome {
    pub fn new(state: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let desktop_dark = is_dark(window.appearance());
        let theme = theme_for(state.appearance, desktop_dark);
        let colors = input_colors(&theme, &active_space(&state).color);
        let input = cx.new(|cx| {
            TextInput::new("Search or enter address", colors, cx)
                .labelled("Address and search")
                .key_shortcuts("Ctrl+L")
        });
        let subscription = cx.subscribe(&input, |this: &mut Self, _, _: &Changed, cx| {
            this.suggest(cx);
        });
        // Reserved shortcuts go through a keystroke interceptor: GPUI runs interceptors before
        // key bindings and before any element's key listeners, so nothing inside the window
        // (a webview included) can see or swallow them.
        let this = cx.entity().downgrade();
        let own_window = window.window_handle();
        let interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own_window {
                return;
            }
            let handled = this
                .update(cx, |chrome, cx| {
                    chrome.on_reserved_key(&event.keystroke, window, cx)
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (prompts, prompt_focus) = Prompts::new(window, cx);
        // Like Chromium's input protection: the prompt's input delay starts again whenever the
        // window comes back, so a page cannot time a click to a window switch.
        let activation = cx.observe_window_activation(window, |this, window, _| {
            if window.is_window_active() {
                this.prompts.wait_again();
            }
        });
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.set_desktop(window.appearance(), cx);
        });
        let ground = theme.ground(&active_space(&state).color);
        let tab_scroll = gpui::ScrollHandle::new();
        show_active_row(&state, &tab_scroll);
        let mut favicons = HashMap::new();
        decode_favicons(&state, &mut favicons);
        let settings = state
            .onboarding
            .then(|| Settings::new(true, settings_stops(&state, &[], true), cx));
        Self {
            state,
            theme,
            desktop_dark,
            focus,
            input,
            bar: None,
            handles: HashMap::new(),
            content_bounds: None,
            page_urls: HashMap::new(),
            card_width: 0.0,
            views: HashMap::new(),
            discarded: HashSet::new(),
            fullscreen: false,
            fullscreen_notice: None,
            fade: Fade {
                from: ground,
                to: ground,
                started: Instant::now(),
                generation: 0,
            },
            toast: None,
            build_outdated: false,
            new_version: None,
            build_notice_dismissed: false,
            toast_generation: 0,
            instant_switch: None,
            peek: Peek {
                open: false,
                from: 0.0,
                started: Instant::now(),
                generation: 0,
            },
            tab_drag: false,
            glass_shown: None,
            dialogs: Dialogs::default(),
            dialog_ui: HashMap::new(),
            resting: cx.focus_handle(),
            focus_dialog: None,
            confirm: None,
            settings,
            finds: HashMap::new(),
            vim_insert: HashSet::new(),
            hints: HashMap::new(),
            vim_help: None,
            page_menu: None,
            link_targets: HashMap::new(),
            tab_scroll,
            tab_menu: None,
            space_panel: None,
            window: own_window,
            favicons,
            openers: HashMap::new(),
            history: Rc::default(),
            filter_lists: String::new(),
            import: ImportList::default(),
            downloads: Vec::new(),
            downloads_folded: false,
            prompts,
            devices_in_use: Vec::new(),
            _subscriptions: [subscription, interceptor, activation, appearance]
                .into_iter()
                .chain(prompt_focus)
                .collect(),
        }
    }

    /// The history the command bar searches (the active space's visits). The app keeps
    /// writing to it; the chrome only reads it while the bar is open.
    pub fn set_history(&mut self, history: Rc<RefCell<History>>) {
        self.history = history;
    }

    /// What the command bar shows next to "Update filter lists": when they were last updated, or
    /// that an update is running.
    pub fn set_filter_lists(&mut self, status: impl Into<String>, cx: &mut Context<Self>) {
        self.filter_lists = status.into();
        self.refresh_suggestions(cx);
    }

    /// The pages to draw, by tab id. The active tab's view fills the content card; in split
    /// view each side shows its own tab's view. A visible tab without a view shows a
    /// placeholder; views of hidden tabs are not drawn. Chrome overlays (command bar, toast)
    /// stay above the views and occlude their mouse input.
    pub fn set_views(&mut self, views: HashMap<String, AnyView>, cx: &mut Context<Self>) {
        self.views = views;
        cx.notify();
    }

    /// The URL of the document in each tab with a page: what the bar above it shows. `Tab::url` is
    /// not that while a typed address loads or if it never commits (a download, "Stay").
    pub fn set_page_urls(&mut self, urls: HashMap<String, String>, cx: &mut Context<Self>) {
        if self.page_urls != urls {
            // A popup's own page is there. The state does not have to change with it: the tab had
            // the address it asked for from the start.
            let page_is_there = |id: &String| urls.get(id).is_some_and(|url| url != "about:blank");
            self.openers.retain(|id, _| !page_is_there(id));
            self.page_urls = urls;
            self.refresh_suggestions(cx);
            cx.notify();
        }
    }

    /// The tabs whose page is not loaded (discarded, or restored and not shown yet). Their
    /// rows and tiles are dimmed; showing one loads it again.
    pub fn set_discarded(&mut self, discarded: HashSet<String>, cx: &mut Context<Self>) {
        if self.discarded != discarded {
            self.discarded = discarded;
            cx.notify();
        }
    }

    /// A page on screen entered (`true`) or the last one left fullscreen: entering shows a
    /// notice for the toast duration (Trust: "Fullscreen shows a visible notice"); call it again
    /// when a fullscreen page comes back on screen to show the notice again. Leaving hides it.
    /// While it is on, Escape emits [`ExitFullscreen`].
    pub fn set_fullscreen(&mut self, on: bool, cx: &mut Context<Self>) {
        self.fullscreen = on;
        if !on {
            self.fullscreen_notice = None;
            cx.notify();
            return;
        }
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.fullscreen_notice = Some(generation);
        let after = Duration::from_millis(self.theme.motion.toast_ms);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                if this.fullscreen_notice == Some(generation) {
                    this.fullscreen_notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// `tab_id` is a popup that the page at `opener_url` opened (the URL CEF reports for the
    /// opener's frame): while it shows `about:blank`, whatever address it asked for, the chrome
    /// shows that page's origin, because the opener can write the popup's content
    /// (`docs/contracts/bridge.md`, Trust: Spoofing). Dropped once the tab commits another URL
    /// or closes. An opener that is itself such a popup (`opener_tab`, on
    /// `about:blank`) passes on the origin it shows.
    pub fn set_opener(
        &mut self,
        tab_id: &str,
        opener_tab: &str,
        opener_url: &str,
        cx: &mut Context<Self>,
    ) {
        let origin = match self.openers.get(opener_tab) {
            Some(inherited) if opener_url == "about:blank" => inherited.clone(),
            _ => origin(opener_url),
        };
        self.openers.insert(tab_id.to_owned(), origin);
        cx.notify();
    }

    /// The address a tab shows ([`palette::shown_url`]).
    fn shown_url(&self, tab: &Tab) -> String {
        palette::shown_url(tab, &self.openers)
    }

    /// A tab's label ([`palette::tab_label`]).
    fn tab_label(&self, tab: &Tab) -> String {
        palette::tab_label(tab, &self.openers)
    }

    /// The desktop has light or dark colours now.
    fn set_desktop(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        self.desktop_dark = is_dark(appearance);
        self.retheme(cx);
    }

    /// Takes the colours that the setting and the desktop ask for now, at once and everywhere.
    fn retheme(&mut self, cx: &mut Context<Self>) {
        let theme = theme_for(self.state.appearance, self.desktop_dark);
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        let color = active_space(&self.state).color.clone();
        let ground = self.theme.ground(&color);
        self.fade = Fade {
            from: ground,
            to: ground,
            started: Instant::now(),
            generation: self.fade.generation + 1,
        };
        let colors = input_colors(&self.theme, &color);
        let finds = self.finds.values().map(|find| &find.input);
        let dialogs = self.dialog_ui.values();
        let dialogs = dialogs.flat_map(|ui| [&ui.input, &ui.password]);
        for input in finds.chain(dialogs).chain([&self.input]) {
            input.update(cx, |input, _| input.colors = colors);
        }
        self.recolor_space_panel(cx);
        cx.notify();
    }

    /// Shows a new state (after every applied command or webview event).
    pub fn set_state(&mut self, state: State, cx: &mut Context<Self>) {
        let old_color = active_space(&self.state).color.clone();
        let new_color = active_space(&state).color.clone();
        if old_color != new_color || self.state.active_space_id != state.active_space_id {
            let to = self.theme.ground(&new_color);
            let from = if self.instant_switch.as_deref() == Some(state.active_space_id.as_str()) {
                to
            } else {
                self.current_ground()
            };
            self.fade = Fade {
                from,
                to,
                started: Instant::now(),
                generation: self.fade.generation + 1,
            };
            let colors = input_colors(&self.theme, &new_color);
            let finds = self.finds.values().map(|find| &find.input);
            for input in finds.chain([&self.input]) {
                input.update(cx, |input, _| input.colors = colors);
            }
        }
        // Used once: a switch that never lands must not make a later one instant.
        self.instant_switch = None;
        if !state.compact {
            self.peek.open = false;
            self.peek.from = 0.0;
        }
        let was_active = active_tab(&self.state).map(|t| t.id.clone());
        let was_a_row = active_row(&self.state).is_some();
        if state.active_space_id != self.state.active_space_id {
            // Another list starts at its top.
            self.tab_scroll.set_offset(gpui::Point::default());
        }
        let recolored = state.appearance != self.state.appearance;
        self.state = state;
        if recolored {
            self.retheme(cx);
        }
        self.recolor_space_panel(cx);
        let visible = visible_tab_ids(&self.state);
        self.link_targets.retain(|id, _| visible.contains(id));
        if was_active != active_tab(&self.state).map(|t| t.id.clone())
            || !was_a_row && active_row(&self.state).is_some()
        {
            show_active_row(&self.state, &self.tab_scroll);
        }
        if let Some(tab) = active_tab(&self.state)
            && was_active.as_deref() != Some(tab.id.as_str())
        {
            // Also drops a pending focus for the tab left behind: in split view its dialog is
            // still on screen and would get the keys meant for the new tab.
            self.focus_dialog = self.dialog_ui.contains_key(&tab.id).then(|| tab.id.clone());
            if self.is_settings_open() {
                self.close_settings(cx);
            }
        }
        if !self.state.onboarding && self.settings.as_ref().is_some_and(|s| s.first_run) {
            self.close_settings(cx);
        }
        self.update_settings_stops(cx);
        let tab_ids: std::collections::HashSet<String> = self
            .state
            .spaces
            .iter()
            .flat_map(|s| s.pinned.iter().chain(&s.tabs).map(|t| t.id.clone()))
            .collect();
        self.dialogs.retain_tabs(&tab_ids);
        self.dialog_ui.retain(|id, _| tab_ids.contains(id));
        self.finds.retain(|id, _| tab_ids.contains(id));
        self.vim_insert.retain(|id| tab_ids.contains(id));
        self.hints.retain(|id, _| tab_ids.contains(id));
        decode_favicons(&self.state, &mut self.favicons);
        // Closed, or without a page that shows the empty one (see also `set_page_urls`).
        let state = &self.state;
        self.openers.retain(|id, _| {
            find_tab(state, id)
                .is_some_and(|t| self.page_urls.get(id).unwrap_or(&t.url) == "about:blank")
        });
        let live: std::collections::HashSet<String> = self
            .state
            .spaces
            .iter()
            .flat_map(|s| {
                std::iter::once(format!("space:{}", s.id)).chain(
                    s.pinned.iter().chain(&s.tabs).flat_map(|t| {
                        let keys = PAGE_BAR_KEYS.iter().chain(&["tab"]);
                        keys.map(|key| format!("{key}:{}", t.id))
                    }),
                )
            })
            .chain(
                self.devices_in_use
                    .iter()
                    .map(|(id, _)| format!("in-use:{id}")),
            )
            .collect();
        self.handles
            .retain(|key, _| live.contains(key) || !key.contains(':'));
        self.refresh_suggestions(cx);
        cx.notify();
    }

    /// Shows an error (the `Display` text of a `suvo_model::ModelError`) as a toast.
    pub fn show_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.toast = Some((plain(&message.into(), 300), generation));
        let after = Duration::from_millis(self.theme.motion.toast_ms);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(_, g)| *g == generation) {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A page in `tab_id` asks for a JavaScript dialog, or its server for a sign-in. It is
    /// drawn over that tab's content slot only (tab-modal: other tabs and the chrome stay usable) with the origin of
    /// `request.url`, and answered with a [`DialogReply`] event. Returns the answer to give the
    /// page right away instead when the user blocked this page's dialogs in this tab, or while a
    /// sign-in is open there.
    ///
    /// The dialog takes keyboard focus only if focus already is in that tab: in its page
    /// (`page_focused`, which the app knows) or in its previous dialog. Otherwise a page could
    /// pull keys away from the user (typing into another half's prompt, Enter answering OK);
    /// it gets focus once the user activates its tab or clicks it.
    pub fn show_dialog(
        &mut self,
        tab_id: &str,
        request: DialogRequest,
        page_focused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let request_kind = request.kind;
        if let Some(answer) = self.dialogs.request(tab_id, request) {
            return Some(answer);
        }
        let take_focus = page_focused || self.is_dialog_focused(tab_id, window, cx);
        let sign_in = matches!(request_kind, DialogKind::SignIn { .. });
        let (default, label) = self
            .dialogs
            .get(tab_id)
            .map(|d| {
                // The field is named by the page's (plain, capped) question, else the title.
                let label = if sign_in {
                    "User name".to_owned()
                } else if d.message.is_empty() {
                    says(&d.origin)
                } else {
                    d.message.clone()
                };
                (d.default_prompt.clone(), label)
            })
            .unwrap_or_default();
        let colors = input_colors(&self.theme, &active_space(&self.state).color);
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", colors, cx).labelled(label);
            if sign_in {
                input = input.tab_stop();
            }
            input.set_text(default, cx);
            input
        });
        let password = cx.new(|cx| {
            TextInput::new("", colors, cx)
                .labelled("Password")
                .masked()
                .tab_stop()
        });
        let ui = DialogUi {
            input,
            password,
            accept: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            block_box: cx.focus_handle().tab_stop(true),
            block: false,
        };
        self.dialog_ui.insert(tab_id.to_owned(), ui);
        if take_focus {
            self.focus_dialog = Some(tab_id.to_owned());
        }
        cx.notify();
        None
    }

    /// Whether the running build is outdated (#29): the sidebar then shows a quiet notice until
    /// the user dismisses it, for this run.
    pub fn set_build_outdated(&mut self, outdated: bool, cx: &mut Context<Self>) {
        if self.build_outdated != outdated {
            // A warning of its own, also after a dismissed notice about a new version.
            self.build_notice_dismissed &= !outdated;
            self.build_outdated = outdated;
            cx.notify();
        }
    }

    /// A published version newer than this one and the address of its page (#191), for the same
    /// notice. One the user has not been told about yet shows it again.
    pub fn set_new_version(&mut self, new: Option<(String, String)>, cx: &mut Context<Self>) {
        if self.new_version != new {
            self.build_notice_dismissed &= new.is_none();
            self.new_version = new;
            cx.notify();
        }
    }

    /// The downloads panel's entries, newest first (#100); the panel shows the newest few and
    /// hides while the list is empty. A new download unfolds it, and one that
    /// failed. Actions come back as [`DownloadAction`]s.
    pub fn set_downloads(&mut self, downloads: Vec<Download>, cx: &mut Context<Self>) {
        if self.downloads != downloads {
            let newest = downloads.first().map(|d| d.id);
            // Only those the panel shows.
            let failed = |all: &[Download]| {
                let shown = all.iter().take(DOWNLOADS_SHOWN);
                shown.filter(|d| d.state == DownloadState::Failed).count()
            };
            let started = newest.is_some() && newest != self.downloads.first().map(|d| d.id);
            if started || failed(&downloads) > failed(&self.downloads) {
                self.downloads_folded = false;
            }
            self.downloads = downloads;
            cx.notify();
        }
    }

    /// The page dropped its dialog (it navigated, or CEF reset it): hide it without an answer.
    pub fn close_dialog(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.dialogs.close(tab_id);
        if self.dialog_ui.remove(tab_id).is_some() {
            cx.notify();
        }
    }

    /// Whether one of the controls of `tab_id`'s dialog has the focus ([`Chrome::has_focus`]).
    pub fn is_dialog_focused(&self, tab_id: &str, window: &Window, cx: &App) -> bool {
        self.dialog_ui.get(tab_id).is_some_and(|ui| {
            [
                &ui.accept,
                &ui.cancel,
                &ui.block_box,
                &ui.input.focus_handle(cx),
                &ui.password.focus_handle(cx),
            ]
            .iter()
            .any(|h| self.has_focus(h, window))
        })
    }

    /// Whether a dialog is open for `tab_id`.
    pub fn has_dialog(&self, tab_id: &str) -> bool {
        self.dialogs.get(tab_id).is_some()
    }

    /// The control of `tab_id`'s open dialog that takes the keyboard focus first.
    pub fn dialog_focus(&self, tab_id: &str, cx: &App) -> Option<FocusHandle> {
        let ui = self.dialog_ui.get(tab_id)?;
        Some(match self.dialogs.get(tab_id)?.kind {
            DialogKind::Prompt | DialogKind::SignIn { .. } => ui.input.focus_handle(cx),
            _ => ui.accept.clone(),
        })
    }

    fn lacks_password(&self, tab_id: &str, cx: &App) -> bool {
        self.dialog_ui
            .get(tab_id)
            .is_some_and(|ui| ui.password.read(cx).text().is_empty())
    }

    fn answer_dialog(&mut self, tab_id: &str, accept: bool, cx: &mut Context<Self>) {
        let Some(ui) = self.dialog_ui.remove(tab_id) else {
            return;
        };
        let input = ui.input.read(cx).text().to_owned();
        let password = ui.password.read(cx).text();
        if let Some(reply) = self
            .dialogs
            .answer(tab_id, accept, &input, password, ui.block)
        {
            cx.emit(reply);
        }
        cx.notify();
    }

    pub fn is_command_bar_open(&self) -> bool {
        self.bar.is_some()
    }

    /// Compact mode: whether the sidebar is shown as an overlay (pointer at the left edge).
    pub fn is_sidebar_overlay_open(&self) -> bool {
        self.state.compact && self.peek.open
    }

    /// How far the overlay is slid in right now: 0 hidden, 1 shown.
    fn peek_shown(&self) -> f32 {
        let total = self.theme.motion.sidebar_slide_ms.max(1) as f32;
        let t = (self.peek.started.elapsed().as_millis() as f32 / total).min(1.0);
        let to = if self.peek.open { 1.0 } else { 0.0 };
        self.peek.from + (to - self.peek.from) * ease_out_quint()(t)
    }

    fn set_peek(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.peek.open == open {
            return;
        }
        let from = if cx.reduce_motion() {
            if open { 1.0 } else { 0.0 }
        } else {
            self.peek_shown()
        };
        self.peek = Peek {
            open,
            from,
            started: Instant::now(),
            generation: self.peek.generation + 1,
        };
        cx.notify();
    }

    /// Compact mode: the pointer at the left edge slides the sidebar in; moving away from it
    /// (not while a tab is dragged out of it) slides it out.
    ///
    /// Moves over the overlay never get here (it occludes the root), so any move outside the
    /// edge strip and the overlay's rectangle (its margins included) closes it.
    fn on_pointer_move(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        if !self.state.compact {
            return;
        }
        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
        let size = &self.theme.size;
        let height = f32::from(window.viewport_size().height);
        let margin = size.card_margin;
        let over_overlay = x <= size.sidebar_width + margin && y >= margin && y <= height - margin;
        if x <= size.compact_edge {
            self.set_peek(true, cx);
        } else if !over_overlay && !self.holds_sidebar(cx) {
            self.set_peek(false, cx);
        }
    }

    /// The compact sidebar stays while something of it is in use.
    fn holds_sidebar(&self, cx: &App) -> bool {
        cx.has_active_drag() || self.tab_menu.is_some() || self.space_panel.is_some()
    }

    /// The pointer left the window: the overlay slides out.
    fn on_pointer_exit(&mut self, cx: &mut Context<Self>) {
        if !self.holds_sidebar(cx) {
            self.set_peek(false, cx);
        }
    }

    /// Sends the split view with a new ratio (clamped to 0.2–0.8, 3 decimals) if it changed.
    fn set_split_ratio(&mut self, ratio: f64, cx: &mut Context<Self>) {
        let Some(split) = active_space(&self.state).split.clone() else {
            return;
        };
        let ratio = (ratio.clamp(0.2, 0.8) * 1000.0).round() / 1000.0;
        if (ratio - split.ratio).abs() < 1e-9 {
            return;
        }
        self.send(
            Command::Split {
                split: Some(Split { ratio, ..split }),
            },
            cx,
        );
    }

    /// The divider follows the pointer: its ratio is the pointer's share of the width of both
    /// cards ([`Chrome::split_view`]).
    fn on_divider_drag(&mut self, event: &DragMoveEvent<DraggedDivider>, cx: &mut Context<Self>) {
        let Some(bounds) = self.content_bounds else {
            return;
        };
        let width = f32::from(bounds.size.width) + 2.0 * CARD_EDGE - SPLIT_GAP;
        if width <= 0.0 {
            return;
        }
        let x = f32::from(event.event.position.x - bounds.origin.x) + CARD_EDGE - SPLIT_GAP / 2.0;
        self.set_split_ratio(f64::from(x / width), cx);
    }

    fn drop_tab(
        &mut self,
        dragged: &DraggedTab,
        to_space_id: String,
        index: usize,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        self.send(
            Command::MoveTab {
                tab_id: dragged.tab_id.clone(),
                to_space_id,
                index,
                pinned,
            },
            cx,
        );
    }

    /// Makes an element a drag source for `tab`.
    fn draggable(&self, el: Stateful<Div>, tab: &Tab, cx: &mut Context<Self>) -> Stateful<Div> {
        let label: SharedString =
            plain(&self.tab_label(tab), self.theme.size.title_max_chars).into();
        let (look, theme) = (self.look(), self.theme.clone());
        let this = cx.entity().downgrade();
        el.on_drag(
            DraggedTab {
                tab_id: tab.id.clone(),
            },
            move |_, _, _, cx| {
                this.update(cx, |this, _| this.tab_drag = true).ok();
                let (label, theme) = (label.clone(), theme.clone());
                cx.new(|_| TabPreview { label, look, theme })
            },
        )
    }

    /// Opens the menu of `tab` on a right click, the menu key or Shift+F10.
    fn with_tab_menu(&self, el: Stateful<Div>, tab: &Tab, cx: &Context<Self>) -> Stateful<Div> {
        let (clicked, focused) = (tab.id.clone(), tab.id.clone());
        let corner = Rc::new(Cell::new(gpui::Point::default()));
        let bottom_left = corner.clone();
        el.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                // The tab does not take the focus: the menu gives it back to where it was.
                window.prevent_default();
                cx.stop_propagation();
                this.open_tab_menu(&clicked, e.position, window, cx);
            }),
        )
        .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if k.key == "menu" || (k.key == "f10" && k.modifiers.shift) {
                cx.stop_propagation();
                this.open_tab_menu(&focused, corner.get(), window, cx);
            }
        }))
        .child(
            canvas(
                move |bounds, _, _| bottom_left.set(bounds.bottom_left()),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }

    /// Opens the command bar. In `Navigate` mode it starts with the active tab's address.
    pub fn open_command_bar(&mut self, mode: BarMode, window: &mut Window, cx: &mut Context<Self>) {
        let return_focus = match &self.bar {
            Some(bar) => bar.return_focus.clone(),
            None => window.focused(cx),
        };
        let text = match mode {
            BarMode::Navigate => active_tab(&self.state)
                .filter(|t| t.url != "about:blank" && !self.openers.contains_key(&t.id))
                .map(|t| without_userinfo(&t.url))
                .unwrap_or_default(),
            BarMode::NewTab => String::new(),
        };
        self.bar = Some(Bar {
            mode,
            selected: None,
            suggestions: Vec::new(),
            return_focus,
        });
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        self.suggest(cx);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn close_command_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = self.bar.take() {
            let target = bar.return_focus.unwrap_or_else(|| self.focus.clone());
            window.focus(&target, cx);
            // Focus goes back to the tab: if the active tab's page waits on a dialog that
            // never got focus, the dialog takes it (Escape, Enter must reach it). Not after a
            // page ended a sign-in.
            if target != self.resting
                && let Some(tab) = active_tab(&self.state).map(|t| t.id.clone())
            {
                self.focus_dialog_of(&tab, cx);
            }
            cx.notify();
        }
    }

    /// Whether an overlay of the chrome has the keyboard: no page may take it, also not a new one.
    pub fn overlay_has_keys(&self) -> bool {
        self.bar.is_some() || self.tab_menu.is_some() || self.space_panel.is_some()
    }

    /// Gives `target` (a page's view, or the chrome if no page is shown) the keyboard focus, or
    /// leaves it for when the open command bar, tab menu or space panel closes.
    pub fn give_focus(
        &mut self,
        target: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.overlay_has_keys() {
            window.focus(target, cx);
            return;
        }
        // Not after a page ended a sign-in: only the user ends that rest.
        let bar = self.bar.as_mut().map(|bar| &mut bar.return_focus);
        let menu = self.tab_menu.as_mut().map(|menu| &mut menu.return_focus);
        let panel = self.space_panel.as_mut().map(|p| &mut p.return_focus);
        for return_focus in bar.into_iter().chain(menu).chain(panel) {
            if return_focus.as_ref() != Some(&self.resting) {
                *return_focus = Some(target.clone());
            }
        }
    }

    /// Whether `handle` has the keyboard focus, or gets it when the command bar, tab menu or
    /// space panel closes.
    pub fn has_focus(&self, handle: &FocusHandle, window: &Window) -> bool {
        let bar = self.bar.as_ref().map(|bar| &bar.return_focus);
        let menu = self.tab_menu.as_ref().map(|menu| &menu.return_focus);
        let panel = self.space_panel.as_ref().map(|p| &p.return_focus);
        let mut later = bar.into_iter().chain(menu).chain(panel).flatten();
        handle.is_focused(window) || later.any(|return_focus| return_focus == handle)
    }

    /// Focus is going to `tab_id`'s page (the app calls this when it focuses a page): if the
    /// tab has an open dialog, the dialog gets keyboard focus instead, at the next frame.
    /// Returns whether it did.
    pub fn focus_dialog_of(&mut self, tab_id: &str, cx: &mut Context<Self>) -> bool {
        if !self.dialog_ui.contains_key(tab_id) {
            return false;
        }
        self.focus_dialog = Some(tab_id.to_owned());
        cx.notify();
        true
    }

    /// No dialog takes the focus at the next frame: a page, not the user, changed the tab shown.
    pub fn keep_focus_from_dialogs(&mut self) {
        self.focus_dialog = None;
    }

    /// Takes the focus from a sign-in that a page ended. The user may go on typing the password:
    /// Tab leads nowhere from here (it could reach that page) until Escape, a click or a shortcut.
    pub fn rest_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_focus_from_dialogs();
        self.give_focus(&self.resting.clone(), window, cx);
    }

    /// Whether the focus is where [`Chrome::rest_focus`] put it ([`Chrome::has_focus`]).
    pub fn is_focus_resting(&self, window: &Window) -> bool {
        self.has_focus(&self.resting, window)
    }

    /// The query changed: new rows, and the first one is what Enter runs, if anything is typed.
    fn suggest(&mut self, cx: &mut Context<Self>) {
        self.refresh_suggestions(cx);
        let typed = !self.input.read(cx).text().trim().is_empty();
        if let Some(bar) = &mut self.bar {
            bar.selected = typed.then_some(0);
        }
    }

    /// New rows for the same query. The chosen one stays chosen wherever it is now: a page that
    /// changes its title must not change what Enter does.
    fn refresh_suggestions(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.bar else { return };
        let chosen = bar.selected.and_then(|i| bar.suggestions.get(i)).cloned();
        let query = self.input.read(cx).text().to_owned();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // More than fit: pages already listed as tabs or bookmarks are skipped.
        let history = self.history.borrow().search(
            &self.state.active_space_id,
            &query,
            now,
            self.theme.size.command_bar_rows,
        );
        bar.suggestions = suggestions(
            &query,
            bar.mode,
            &self.state,
            &self.openers,
            &history,
            &self.filter_lists,
            &self.theme.color.space_palette,
            self.theme.size.title_max_chars,
            self.theme.size.command_bar_rows,
        );
        bar.selected =
            chosen.and_then(|c| bar.suggestions.iter().position(|s| s.command == c.command));
        cx.notify();
    }

    fn execute(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let command = self
            .bar
            .as_ref()
            .and_then(|bar| bar.suggestions.get(index))
            .map(|s| s.command.clone());
        self.close_command_bar(window, cx);
        match command {
            Some(Command::OpenSettings) if self.is_settings_open() => {}
            Some(Command::OpenSettings) => self.toggle_settings(window, cx),
            Some(command) => self.send(command, cx),
            None => {}
        }
    }

    /// Hands a command to the app, after the user's yes if it loses something
    /// ([`confirm::question`]).
    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some(question) = confirm::question(&self.state, &command) else {
            if self.is_settings_open() && shows_a_page(&command) {
                self.close_settings(cx);
            }
            self.forget_after(&command, cx);
            cx.emit(command);
            return;
        };
        self.confirm = Some(Confirm {
            command,
            question,
            accept: cx.focus_handle().tab_stop(true),
            cancel: cx.focus_handle().tab_stop(true),
            return_focus: None,
        });
        cx.notify();
    }

    fn answer_confirm(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        window.focus(confirm.return_focus.as_ref().unwrap_or(&self.focus), cx);
        if accept {
            self.forget_after(&confirm.command, cx);
            cx.emit(confirm.command);
        }
        cx.notify();
    }

    /// Every key while the question is open: it is modal, also for the shortcuts.
    fn on_confirm_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = &self.confirm else { return };
        let on_accept = confirm.accept.is_focused(window);
        match key {
            "escape" => self.answer_confirm(false, window, cx),
            "enter" | "space" => self.answer_confirm(on_accept, window, cx),
            "tab" => {
                let next = if on_accept {
                    &confirm.cancel
                } else {
                    &confirm.accept
                };
                window.focus(next, cx);
            }
            _ => {}
        }
    }

    fn current_ground(&self) -> Hsla {
        let total = self.theme.motion.space_fade_ms.max(1) as f32;
        let t = (self.fade.started.elapsed().as_millis() as f32 / total).min(1.0);
        mix(
            self.fade.from.into(),
            self.fade.to.into(),
            ease_out_quint()(t),
        )
        .into()
    }

    fn handle(&mut self, key: impl Into<String>, cx: &mut Context<Self>) -> FocusHandle {
        self.handles
            .entry(key.into())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Reserved shortcuts (contract, Trust: "the chrome sees input first"), called from the
    /// keystroke interceptor installed in [`Chrome::new`]. Returns whether the key was used.
    fn on_reserved_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &k.modifiers;
        let cmd = m.secondary(cx) && !m.alt && !m.shift;
        let key = k.key.as_str();
        // Trust: Escape always leaves fullscreen, also while the chrome has keyboard focus (the
        // webview only sees keys while it is focused). An open command bar closes too.
        if key == "escape" && self.fullscreen {
            self.answer_confirm(false, window, cx);
            self.close_command_bar(window, cx);
            self.finish_page_menu(None, cx);
            self.finish_tab_menu(None, window, cx);
            self.close_space_panel(window, cx);
            cx.emit(ExitFullscreen);
            return true;
        }
        if self.confirm.is_some() {
            self.on_confirm_key(key, window, cx);
            return true;
        }
        if self.on_page_menu_key(k, cx)
            || self.on_tab_menu_key(k, window, cx)
            || self.on_space_panel_key(k, window, cx)
        {
            return true;
        }
        if self.bar.is_none() && self.on_vim_help_key(k, window, cx) {
            return true;
        }
        if self.bar.is_none() && self.on_settings_key(k, window, cx) {
            return true;
        }
        if self.bar.is_none() && self.on_find_key(k, window, cx) {
            return true;
        }
        // Ctrl+Tab / Ctrl+PgDn: next tab; Ctrl+Shift+Tab / Ctrl+PgUp: previous (Ctrl on every
        // platform, like other browsers).
        if m.control && !m.alt && !m.platform {
            let step = match (key, m.shift) {
                ("tab", false) | ("pagedown", false) => Some(1),
                ("tab", true) | ("pageup", false) => Some(-1),
                _ => None,
            };
            if let Some(step) = step {
                self.close_command_bar(window, cx);
                self.step_tab(step, cx);
                return true;
            }
        }
        // DevTools: F12 (any modifiers) or Ctrl+Shift+I.
        let ctrl_shift = m.secondary(cx) && m.shift && !m.alt;
        if key == "f12" || (ctrl_shift && key == "i") {
            self.close_command_bar(window, cx);
            self.send(Command::OpenDevTools, cx);
            return true;
        }
        if ctrl_shift && key == "t" {
            self.close_command_bar(window, cx);
            self.send(Command::ReopenTab, cx);
            return true;
        }
        match (cmd, key) {
            (true, "l") => self.open_command_bar(BarMode::Navigate, window, cx),
            (true, "t") => self.open_command_bar(BarMode::NewTab, window, cx),
            (true, "w") => {
                self.close_command_bar(window, cx);
                if let Some(tab) = active_tab(&self.state) {
                    let tab_id = tab.id.clone();
                    self.send(Command::CloseTab { tab_id }, cx);
                }
            }
            (true, "d") => {
                self.close_command_bar(window, cx);
                if active_tab(&self.state).is_some() {
                    self.send(Command::ToggleBookmark, cx);
                }
            }
            (true, ",") => self.toggle_settings(window, cx),
            (true, "s") => {
                let compact = !self.state.compact;
                self.send(Command::SetCompact { compact }, cx);
            }
            (true, d) if d.len() == 1 && ('1'..='9').contains(&d.chars().next().unwrap_or('0')) => {
                let index = d.parse::<usize>().unwrap_or(1) - 1;
                if let Some(space) = self.state.spaces.get(index) {
                    let space_id = space.id.clone();
                    if space_id != self.state.active_space_id {
                        self.instant_switch = Some(space_id.clone());
                    }
                    self.send(Command::ActivateSpace { space_id }, cx);
                }
            }
            (false, _) if self.bar.is_some() && !m.control && !m.alt => {
                return self.on_bar_key(key, m.shift, window, cx);
            }
            _ => return false,
        }
        true
    }

    /// Activates the tab `step` places after the active one.
    pub fn step_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(tab_id) = neighbour_tab(&self.state, step) {
            self.send(Command::ActivateTab { tab_id }, cx);
        }
    }

    /// Focus traversal (bubble phase, so a focused page gets Tab first once webviews exist).
    ///
    /// Ctrl+F, reload, zoom and back/forward too: a focused page gets them first and may use them
    /// (web editors have their own search). If it does not, the app carries them out.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &event.keystroke.modifiers;
        if event.keystroke.key == "f" && m.secondary(cx) && !m.alt && !m.shift {
            self.open_find(window, cx);
            cx.stop_propagation();
        }
        if self.bar.is_none()
            && self.settings.is_none()
            && active_tab(&self.state).is_some()
            && let Some(command) = page_command(&event.keystroke, cx)
        {
            // In split view the find bar, dialog or page bar with the focus can be the other tab's.
            let owner = visible_tab_ids(&self.state).into_iter().find(|id| {
                self.find_focused(window, cx) == Some(id)
                    || self.is_dialog_focused(id, window, cx)
                    || self.is_page_bar_focused(id, window)
            });
            if let Some(tab_id) = owner
                && active_tab(&self.state).is_some_and(|active| active.id != tab_id)
            {
                self.send(Command::ActivateTab { tab_id }, cx);
            }
            self.send(command, cx);
            cx.stop_propagation();
            return;
        }
        if !self.overlay_has_keys()
            && self.is_focus_resting(window)
            && matches!(event.keystroke.key.as_str(), "tab" | "escape")
        {
            if event.keystroke.key == "escape" {
                window.focus(&self.focus, cx);
            }
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "tab" && !m.control && !m.alt && !m.platform {
            if m.shift {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            cx.stop_propagation();
        }
    }

    fn on_bar_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bar) = &mut self.bar else {
            return false;
        };
        let count = bar.suggestions.len();
        let next = bar.selected.map_or(0, |row| (row + 1) % count.max(1));
        let previous = bar
            .selected
            .filter(|row| *row > 0)
            .unwrap_or(count)
            .saturating_sub(1);
        match key {
            "escape" => self.close_command_bar(window, cx),
            "enter" => {
                if let Some(selected) = bar.selected {
                    self.execute(selected, window, cx);
                }
            }
            "down" if count > 0 => bar.selected = Some(next),
            "up" if count > 0 => bar.selected = Some(previous),
            // Tab never leaves the bar, even without rows: focus must not move behind it.
            "tab" if count == 0 => {}
            "tab" => bar.selected = Some(if shift { previous } else { next }),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn report_bounds(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.content_bounds == Some(bounds) {
            return;
        }
        self.content_bounds = Some(bounds);
        // The card moved or resized, and the prompt with it: its input delay starts again.
        self.prompts.wait_again();
        cx.emit(Command::ContentBounds {
            x: f64::from(f32::from(bounds.origin.x)),
            y: f64::from(f32::from(bounds.origin.y)),
            width: f64::from(f32::from(bounds.size.width)),
            height: f64::from(f32::from(bounds.size.height)),
        });
    }
}

fn active_space(state: &State) -> &Space {
    state
        .spaces
        .iter()
        .find(|s| s.id == state.active_space_id)
        .unwrap_or(&state.spaces[0])
}

/// The active tab's place among the rows; a pinned tab has none.
fn active_row(state: &State) -> Option<usize> {
    let space = active_space(state);
    let active = space.active_tab_id.as_ref();
    space.tabs.iter().position(|t| Some(&t.id) == active)
}

/// Scrolls the tab rows until the active tab's is in view.
fn show_active_row(state: &State, rows: &gpui::ScrollHandle) {
    if let Some(index) = active_row(state) {
        rows.scroll_to_item(index);
    }
}

/// The accessible name of a tab in the sidebar.
fn tab_name(title: &str, in_split: bool) -> String {
    let split = if in_split { ", in split view" } else { "" };
    format!("{title}{split}")
}

fn active_tab(state: &State) -> Option<&Tab> {
    let space = active_space(state);
    let id = space.active_tab_id.as_deref()?;
    space.pinned.iter().chain(&space.tabs).find(|t| t.id == id)
}

/// The tabs whose pages are on screen: the active tab, or both tabs of its split while the
/// split is visible (`docs/contracts/bridge.md`, State).
fn visible_tab_ids(state: &State) -> Vec<String> {
    let space = active_space(state);
    let Some(active) = space.active_tab_id.clone() else {
        return Vec::new();
    };
    match &space.split {
        Some(s) if s.left == active || s.right == active => vec![s.left.clone(), s.right.clone()],
        _ => vec![active],
    }
}

/// The tab `step` places after (or before, if negative) the active one in the active space,
/// wrapping around; the first tab if none is active.
fn neighbour_tab(state: &State, step: isize) -> Option<String> {
    let space = active_space(state);
    let order: Vec<&Tab> = space.pinned.iter().chain(&space.tabs).collect();
    let len = order.len() as isize;
    if len == 0 {
        return None;
    }
    let next = match space
        .active_tab_id
        .as_deref()
        .and_then(|id| order.iter().position(|t| t.id == id))
    {
        Some(i) => (i as isize + step).rem_euclid(len),
        None => 0,
    };
    Some(order[next as usize].id.clone())
}

/// The scheme, the host and the rest of a shown address. The scheme is empty where it says
/// nothing: https, and http on this computer. Without a host the whole address is the rest.
fn address_parts(url: &str) -> (&str, &str, &str) {
    let Some((scheme, after)) = url.split_once("://").filter(|(scheme, _)| {
        scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    }) else {
        return ("", "", url);
    };
    let (host, rest) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    let name = match host.split_once(']') {
        Some((address, _)) => address,
        None => host.split(':').next().unwrap_or(host),
    };
    let own = name == "localhost"
        || name.ends_with(".localhost")
        || name == "[::1"
        || name.starts_with("127.") && name.parse::<std::net::Ipv4Addr>().is_ok();
    if host.is_empty() {
        return ("", "", url);
    }
    let silent = scheme == "https" || scheme == "http" && own;
    let scheme = if silent {
        ""
    } else {
        &url[..scheme.len() + "://".len()]
    };
    (scheme, host, if rest == "/" { "" } else { rest })
}

fn is_dark(desktop: WindowAppearance) -> bool {
    use WindowAppearance::*;
    matches!(desktop, Dark | VibrantDark)
}

fn theme_for(appearance: Appearance, desktop_dark: bool) -> Theme {
    match appearance {
        Appearance::Light => Theme::default(),
        Appearance::Desktop if !desktop_dark => Theme::default(),
        Appearance::Dark | Appearance::Desktop => Theme::dark(),
    }
}

fn input_colors(theme: &Theme, space_color: &str) -> InputColors {
    let mut selection = theme.focus(space_color);
    selection.a = 0.35;
    InputColors {
        text: theme.color.ink.into(),
        placeholder: theme.color.ink_3.into(),
        cursor: theme.focus(space_color),
        selection,
    }
}

fn icon_path(icon: Icon) -> &'static str {
    match icon {
        Icon::Home => "icons/home.svg",
        Icon::Work => "icons/work.svg",
        Icon::Code => "icons/code.svg",
        Icon::Star => "icons/star.svg",
        Icon::Heart => "icons/heart.svg",
        Icon::Book => "icons/book.svg",
        Icon::Music => "icons/music.svg",
        Icon::Globe => "icons/globe.svg",
    }
}

/// The tab with `id` in any space.
fn find_tab<'a>(state: &'a State, id: &str) -> Option<&'a Tab> {
    state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .find(|t| t.id == id)
}

/// Decodes the favicons of `state`'s tabs that are not in `cache` yet and drops the ones no
/// tab uses any more, so each favicon is decoded once, not on every frame.
fn decode_favicons(state: &State, cache: &mut HashMap<String, Option<Arc<RenderImage>>>) {
    let used: std::collections::HashSet<&str> = state
        .spaces
        .iter()
        .flat_map(|s| s.pinned.iter().chain(&s.tabs))
        .filter_map(|t| t.favicon.as_deref())
        .collect();
    cache.retain(|url, _| used.contains(url.as_str()));
    for url in used {
        if !cache.contains_key(url) {
            cache.insert(url.to_owned(), favicon::decode(url));
        }
    }
}

/// Everything a component needs to draw itself, derived from the theme and the active space.
#[derive(Clone, Copy)]
struct Look {
    ink: Hsla,
    ink_2: Hsla,
    ink_3: Hsla,
    hover: Hsla,
    active: Hsla,
    line: Hsla,
    ring: Hsla,
    ring_width: f32,
}

impl Chrome {
    /// The look of opaque surfaces: card, page bar, command bar, dialogs, toast.
    fn look(&self) -> Look {
        let c = &self.theme.color;
        Look {
            ink: c.ink.into(),
            ink_2: c.ink_2.into(),
            ink_3: c.ink_3.into(),
            hover: c.surface_hover.into(),
            active: c.surface_active.into(),
            line: c.line.into(),
            ring: self.theme.focus(&active_space(&self.state).color),
            ring_width: self.theme.size.focus_ring,
        }
    }

    /// Whether the desktop shows through the sidebar: the compact overlay has a solid ground.
    fn sidebar_on_glass(&self) -> bool {
        self.state.glass && !self.state.compact
    }

    /// The look of what sits on the window ground (the sidebar): its own fills, and stronger
    /// inks on glass.
    fn ground_look(&self) -> Look {
        let mut look = self.look();
        look.hover = self.theme.color.fill_hover.into();
        look.active = self.theme.color.fill_active.into();
        if self.sidebar_on_glass() {
            look.ink_2 = self.theme.color.glass_ink_2.into();
            look.ink_3 = self.theme.color.glass_ink_3.into();
        }
        look
    }

    /// The opacity of the window ground.
    fn ground_opacity(&self) -> f32 {
        if self.state.glass {
            self.theme.color.glass_opacity
        } else {
            1.0
        }
    }

    /// An icon button on the window ground ([`Chrome::icon_button_on`]).
    fn icon_button(
        &mut self,
        key: &'static str,
        icon: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.handle(key, cx);
        self.icon_button_on(self.ground_look(), handle, key, icon, label)
    }

    /// A square icon-only button with a focus ring, accessible name and hover fill.
    fn icon_button_on(
        &self,
        look: Look,
        handle: FocusHandle,
        key: &'static str,
        icon: &'static str,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        let label = label.into();
        let t = &self.theme;
        let (size, icon_size, radius) = (t.size.icon_button, t.size.icon, t.radius.small);
        div()
            .id(key)
            .track_focus(&handle)
            .role(Role::Button)
            .aria_label(label.clone())
            .when(!self.overlay_has_keys(), |d| d.tooltip(tooltip(label, t)))
            .size(px(size))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .text_color(look.ink_2)
            .hover(move |s| s.bg(look.hover).text_color(look.ink))
            .active(move |s| s.bg(look.active))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .child(svg().path(icon).size(px(icon_size)).text_color(look.ink_2))
    }

    /// A tab's decoded favicon, drawn only as an image. A popup its opener can write has none:
    /// it shows its opener's tile instead of a favicon the opener could have chosen.
    fn favicon_image(&self, tab: &Tab) -> Option<Arc<RenderImage>> {
        if self.openers.contains_key(&tab.id) {
            return None;
        }
        let url = tab.favicon.as_ref()?;
        self.favicons.get(url).cloned().flatten()
    }

    fn favicon(&self, tab: &Tab, size: f32, id: ElementId, cx: &App) -> gpui::AnyElement {
        let t = &self.theme;
        let look = self.ground_look();
        let size = px(size);
        if tab.loading {
            let color = if cx.reduce_motion() {
                look.ink_3
            } else {
                look.ink_2
            };
            return svg()
                .path("icons/spinner.svg")
                .size(size)
                .flex_none()
                .text_color(color)
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(t.motion.spinner_ms)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                )
                .into_any_element();
        }
        // A discarded tab's icon recedes like the shield when it is off.
        let dim = self.discarded.contains(&tab.id);
        if let Some(image) = self.favicon_image(tab) {
            return img(image)
                .size(size)
                .flex_none()
                .when(dim, |d| d.opacity(0.6))
                .into_any_element();
        }
        let letter = favicon::tile_letter(&self.shown_url(tab));
        div()
            .when(dim, |d| d.opacity(0.6))
            .size(size)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.radius.small - 2.0))
            // Not the fill of the ground: that is the active row the tile lies on.
            .bg(self.look().active)
            .text_size(px(t.font.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(look.ink)
            .child(letter)
            .into_any_element()
    }

    fn tab_row(
        &mut self,
        tab: &Tab,
        index: usize,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.ground_look();
        let title = plain(&self.tab_label(tab), t.size.title_max_chars);
        let title = if title.is_empty() {
            "New tab".to_owned()
        } else {
            title
        };
        let in_split = palette::in_split(active_space(&self.state), &tab.id);
        let on_screen = visible_tab_ids(&self.state).contains(&tab.id);
        let group: SharedString = format!("tab-row-{}", tab.id).into();
        let (row_height, radius, gap) = (t.size.row_height, t.radius.row, t.size.sidebar_padding);
        let close_size = t.size.icon_button - 6.0;
        let icon = t.size.icon - 2.0;
        let handle = self.handle(format!("tab:{}", tab.id), cx);
        let favicon = self.favicon(
            tab,
            t.size.favicon,
            ElementId::Name(format!("spin-{}", tab.id).into()),
            cx,
        );
        let (activate_id, close_id, key_id) = (tab.id.clone(), tab.id.clone(), tab.id.clone());
        let (own_id, space_id) = (tab.id.clone(), self.state.active_space_id.clone());
        let row = div().id(ElementId::Name(format!("tab-{}", tab.id).into()));
        let row = self.draggable(row, tab, cx);
        self.with_tab_menu(row, tab, cx)
            .debug_selector(|| format!("tab-row-{index}"))
            // Dropped on a row, a tab takes that row's place.
            .drag_over::<DraggedTab>(move |s, _, _, _| s.bg(look.active))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                if dragged.tab_id != own_id {
                    this.drop_tab(dragged, space_id.clone(), index, false, cx);
                }
            }))
            .group(group.clone())
            .track_focus(&handle)
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(tab_name(&title, in_split))
            .h(px(row_height))
            .flex_none()
            .w_full()
            .px(px(gap))
            .flex()
            .items_center()
            .gap(px(gap))
            .rounded(px(radius))
            .text_color(if active {
                look.ink
            } else if self.discarded.contains(&tab.id) {
                look.ink_3
            } else {
                look.ink_2
            })
            .when(active, |d| {
                d.bg(look.active).font_weight(FontWeight::MEDIUM)
            })
            // The other half of the split view on screen.
            .when(!active && on_screen, |d| d.bg(look.hover))
            .when(!active, |d| d.hover(move |s| s.bg(look.hover)))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(
                    Command::ActivateTab {
                        tab_id: activate_id.clone(),
                    },
                    cx,
                );
            }))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "delete" => this.send(
                        Command::CloseTab {
                            tab_id: key_id.clone(),
                        },
                        cx,
                    ),
                    "down" => window.focus_next(cx),
                    "up" => window.focus_prev(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(favicon)
            .child(div().flex_1().min_w_0().truncate().child(title))
            .when(in_split, |d| {
                d.child(
                    div()
                        .debug_selector(|| format!("tab-split-{index}"))
                        .flex_none()
                        .child(
                            svg()
                                .path("icons/split.svg")
                                .size(px(icon))
                                .text_color(look.ink_3),
                        ),
                )
            })
            .child(
                div()
                    .id(ElementId::Name(format!("close-{}", tab.id).into()))
                    .role(Role::Button)
                    .aria_label("Close tab")
                    .size(px(close_size))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radius.small))
                    .when(!active, |d| {
                        d.opacity(0.).group_hover(group, |s| s.opacity(1.))
                    })
                    .hover(move |s| s.bg(look.hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.send(
                            Command::CloseTab {
                                tab_id: close_id.clone(),
                            },
                            cx,
                        );
                    }))
                    .child(
                        svg()
                            .path("icons/close.svg")
                            .size(px(icon))
                            .text_color(look.ink_2),
                    ),
            )
    }

    fn pinned_grid(&mut self, space: &Space, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.ground_look();
        let cols = t.size.pinned_columns as f32;
        let inner = t.size.sidebar_width - 2.0 * t.size.sidebar_padding;
        let tile_w = (inner - (cols - 1.0) * t.size.pinned_gap) / cols;
        let end = space.pinned.len();
        let grid_space = space.id.clone();
        let mut grid = div()
            .id("pinned")
            .flex()
            .flex_wrap()
            .gap(px(t.size.pinned_gap))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                this.drop_tab(dragged, grid_space.clone(), end, true, cx)
            }));
        for (index, tab) in space.pinned.iter().enumerate() {
            let active = space.active_tab_id.as_deref() == Some(tab.id.as_str());
            let handle = self.handle(format!("tab:{}", tab.id), cx);
            let tab_id = tab.id.clone();
            let (own_id, space_id) = (tab.id.clone(), space.id.clone());
            let label = match plain(&self.tab_label(tab), t.size.title_max_chars) {
                title if title.is_empty() => SharedString::from("New tab"),
                title => title.into(),
            };
            let favicon = self.favicon(
                tab,
                t.size.pinned_icon,
                ElementId::Name(format!("spin-{}", tab.id).into()),
                cx,
            );
            let in_split = palette::in_split(space, &tab.id);
            let tile = div().id(ElementId::Name(format!("pinned-{}", tab.id).into()));
            let tile = self.draggable(tile, tab, cx);
            grid = grid.child(
                self.with_tab_menu(tile, tab, cx)
                    .debug_selector(|| format!("pinned-{index}"))
                    .drag_over::<DraggedTab>(move |s, _, _, _| s.border_color(look.ring))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        if dragged.tab_id != own_id {
                            this.drop_tab(dragged, space_id.clone(), index, true, cx);
                        }
                    }))
                    .track_focus(&handle)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_label(tab_name(&label, in_split))
                    .w(px(tile_w))
                    .h(px(t.size.pinned_tile_height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radius.card))
                    .bg(if active {
                        t.color.pinned_active.into()
                    } else {
                        look.hover
                    })
                    .when(!active, |d| d.hover(move |s| s.bg(look.active)))
                    .when(active, |d| {
                        d.shadow(vec![BoxShadow {
                            color: t.color.pinned_edge.into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: true,
                        }])
                    })
                    .when(!self.overlay_has_keys(), |d| {
                        d.tooltip(tooltip(label.clone(), &t))
                    })
                    .border(px(look.ring_width))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(look.ring))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(
                            Command::ActivateTab {
                                tab_id: tab_id.clone(),
                            },
                            cx,
                        );
                    }))
                    .relative()
                    .child(favicon)
                    .when(in_split, |d| {
                        d.child(
                            div()
                                .debug_selector(|| format!("pinned-split-{index}"))
                                .absolute()
                                .top(px(4.))
                                .right(px(4.))
                                .child(
                                    svg()
                                        .path("icons/split.svg")
                                        .size(px(t.size.icon - 4.0))
                                        .text_color(look.ink_3),
                                ),
                        )
                    }),
            );
        }
        grid
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.ground_look();
        let space = active_space(&self.state).clone();
        // With nothing pinned, a tab drag shows a pin drop zone over the space's name (which is
        // no drop target), so nothing below it moves under the pointer.
        let pin_zone =
            (space.pinned.is_empty() && self.tab_drag && cx.has_active_drag()).then(|| {
                let space_id = space.id.clone();
                div()
                    .id("pin-zone")
                    .debug_selector(|| "pin-zone".into())
                    .absolute()
                    .top(px(t.size.sidebar_padding))
                    .left(px(t.size.sidebar_padding))
                    .right(px(t.size.sidebar_padding))
                    .h(px(t.size.icon_button))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radius.small))
                    .bg(t.color.overlay)
                    .border_1()
                    .border_color(look.line)
                    .text_size(px(t.font.caption))
                    .text_color(look.ink_3)
                    .drag_over::<DraggedTab>(move |s, _, _, _| {
                        s.border_color(look.ring).text_color(look.ink)
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.drop_tab(dragged, space_id.clone(), 0, true, cx)
                    }))
                    .child("Drop here to pin")
            });
        let mut tabs = div()
            .id("tabs")
            // "New tab" stays in view below them.
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.tab_scroll)
            .flex()
            .flex_col()
            .gap(px(t.size.row_gap))
            .role(Role::TabList)
            .aria_label("Tabs");
        for (index, tab) in space.tabs.iter().enumerate() {
            let active = space.active_tab_id.as_deref() == Some(tab.id.as_str());
            tabs = tabs.child(self.tab_row(tab, index, active, cx));
        }
        let new_tab_handle = self.handle("new-tab", cx);
        let new_tab =
            div()
                .id("new-tab")
                .debug_selector(|| "new-tab".into())
                .track_focus(&new_tab_handle)
                .role(Role::Button)
                .h(px(t.size.row_height))
                .flex_none()
                .px(px(t.size.sidebar_padding))
                .flex()
                .items_center()
                .gap(px(t.size.sidebar_padding))
                .rounded(px(t.radius.row))
                .text_color(look.ink_3)
                .hover(move |s| s.bg(look.hover).text_color(look.ink_2))
                .border(px(look.ring_width))
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(look.ring))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_command_bar(BarMode::NewTab, window, cx)
                }))
                .child(
                    svg()
                        .path("icons/plus.svg")
                        .size(px(t.size.favicon))
                        .text_color(look.ink_3),
                )
                .child("New tab");

        let (edit_id, at) = (space.id.clone(), Rc::new(Cell::new(gpui::Point::default())));
        let bottom_left = at.clone();
        let title_handle = self.handle("space-title", cx);
        let space_title = div()
            .id("space-title")
            .debug_selector(|| "space-title".into())
            .track_focus(&title_handle)
            .role(Role::Button)
            .aria_label(format!("Edit space {}", plain(&space.name, 60)))
            .h(px(t.size.icon_button))
            .rounded(px(t.radius.small))
            .hover(move |s| s.bg(look.hover).text_color(look.ink_2))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            // The click does not take the focus: the panel gives it back to the page.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_space_panel(&edit_id, at.get(), window, cx)
            }))
            .flex()
            .items_center()
            .gap(px(t.size.sidebar_padding))
            .px(px(t.size.sidebar_padding))
            .text_size(px(t.font.caption))
            .font_weight(FontWeight::MEDIUM)
            .text_color(look.ink_3)
            .child(
                svg()
                    .path(icon_path(space.icon))
                    .size(px(t.size.icon - 2.0))
                    .text_color(t.focus(&space.color)),
            )
            .child(div().truncate().child(plain(&space.name, 60)))
            .child(
                canvas(
                    move |bounds, _, _| bottom_left.set(bounds.bottom_left()),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );

        let mut switcher = div()
            .id("spaces")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .role(Role::TabList)
            .aria_label("Spaces");
        for (i, s) in self.state.spaces.clone().iter().enumerate() {
            let active = s.id == self.state.active_space_id;
            let handle = self.handle(format!("space:{}", s.id), cx);
            let space_id = s.id.clone();
            let mut label = plain(&s.name, 60);
            // Ctrl+1 to Ctrl+9: a tenth space has none.
            if i < 9 {
                label += &format!(" (Ctrl+{})", i + 1);
            }
            let (drop_space, end) = (s.id.clone(), s.tabs.len());
            let edit_id = s.id.clone();
            switcher = switcher.child(
                div()
                    .id(ElementId::Name(format!("space-{}", s.id).into()))
                    .debug_selector(|| format!("space-{i}"))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            this.open_space_panel(&edit_id, e.position, window, cx);
                        }),
                    )
                    // A tab dropped on a space moves to the end of its tabs.
                    .drag_over::<DraggedTab>(move |s, _, _, _| s.bg(look.active))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.drop_tab(dragged, drop_space.clone(), end, false, cx)
                    }))
                    .track_focus(&handle)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_label(label.clone())
                    .when(!self.overlay_has_keys(), |d| d.tooltip(tooltip(label, &t)))
                    .size(px(t.size.icon_button))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radius.small))
                    .when(active, |d| d.bg(look.active))
                    .hover(move |s| s.bg(look.hover))
                    .border(px(look.ring_width))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(look.ring))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(
                            Command::ActivateSpace {
                                space_id: space_id.clone(),
                            },
                            cx,
                        )
                    }))
                    .child(
                        svg()
                            .path(icon_path(s.icon))
                            .size(px(t.size.icon))
                            .text_color(if active {
                                t.focus(&s.color)
                            } else {
                                look.ink_3
                            }),
                    ),
            );
        }
        let new_space = self
            .icon_button("new-space", "icons/plus.svg", "New space", cx)
            .on_click(cx.listener(|this, _, _, cx| {
                let command = new_space_command(&this.state, &this.theme.color.space_palette, true);
                this.send(command, cx)
            }));
        let settings = self
            .icon_button(
                "open-settings",
                "icons/settings.svg",
                "Settings (Ctrl+,)",
                cx,
            )
            .debug_selector(|| "open-settings".into())
            .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx)));
        let downloads = (!self.downloads.is_empty()).then(|| self.downloads_toggle(cx));
        let foot = div()
            .flex()
            .items_end()
            .gap(px(2.))
            .child(switcher.child(new_space))
            .children(downloads)
            .child(settings);

        div()
            .id("sidebar")
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_command_bar(window, cx)),
            )
            .relative()
            .w(px(t.size.sidebar_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(t.size.sidebar_padding))
            .p(px(t.size.sidebar_padding))
            .when(!space.pinned.is_empty(), |d| {
                d.child(self.pinned_grid(&space, cx))
            })
            .child(space_title)
            .child(
                div()
                    .id("tab-scroll")
                    // Dropped below the rows (or on "New tab"): at the end of the list.
                    .on_drop(cx.listener({
                        let (space_id, end) = (space.id.clone(), space.tabs.len());
                        move |this, dragged: &DraggedTab, _, cx| {
                            this.drop_tab(dragged, space_id.clone(), end, false, cx)
                        }
                    }))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(t.size.row_gap))
                    .child(tabs)
                    .child(new_tab),
            )
            .when(!self.downloads.is_empty() && !self.downloads_folded, |d| {
                d.child(div().h(px(1.)).bg(look.line))
                    .child(self.downloads_panel(cx))
            })
            .when(
                !self.devices_in_use.is_empty() && !self.state.compact,
                |d| {
                    d.child(div().h(px(1.)).bg(look.line))
                        .child(self.devices_in_use_list(cx))
                },
            )
            .when(
                (self.build_outdated || self.new_version.is_some()) && !self.build_notice_dismissed,
                |d| {
                    d.child(div().h(px(1.)).bg(look.line))
                        .child(self.build_notice(cx))
                },
            )
            .child(div().h(px(1.)).bg(look.line))
            .child(foot)
            .children(pin_zone)
    }

    /// Sends a command about the page of `tab_id`: those commands mean the active tab, so in
    /// split view a key on the other half's bar activates it first.
    fn send_to_page(&mut self, tab_id: &str, command: Command, cx: &mut Context<Self>) {
        self.activate_page(tab_id, cx);
        self.send(command, cx);
    }

    fn activate_page(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if active_tab(&self.state).is_none_or(|t| t.id != tab_id) {
            let tab_id = tab_id.to_owned();
            self.send(Command::ActivateTab { tab_id }, cx);
        }
    }

    /// A button of a page's bar, for the page of `tab`.
    fn page_button(
        &mut self,
        tab: &Tab,
        key: &'static str,
        icon: &'static str,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.handle(format!("{key}:{}", tab.id), cx);
        let active = active_tab(&self.state).is_some_and(|a| a.id == tab.id);
        self.icon_button_on(self.look(), handle, key, icon, label)
            .debug_selector(move || format!("{key}{}", if active { "" } else { "-other" }))
    }

    /// Whether a button of the bar on top of `tab_id`'s page has the focus.
    fn is_page_bar_focused(&self, tab_id: &str, window: &Window) -> bool {
        PAGE_BAR_KEYS.iter().any(|key| {
            self.handles
                .get(&format!("{key}:{tab_id}"))
                .is_some_and(|handle| handle.is_focused(window))
        })
    }

    /// An address in a row, the host set off. The path gives way first, then the start of the host:
    /// its end tells sites apart.
    fn address_text(
        &self,
        address: &str,
        host_selector: impl FnOnce() -> String,
    ) -> [gpui::AnyElement; 3] {
        let look = self.look();
        let max = self.theme.size.title_max_chars;
        let (scheme, host, rest) = address_parts(address);
        [
            div()
                .flex_none()
                .text_color(look.ink_3)
                // A link can have any scheme: a long one must not push the host out.
                .child(plain(scheme, 24))
                .into_any_element(),
            div()
                .debug_selector(host_selector)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .font_weight(FontWeight::MEDIUM)
                .text_color(look.ink)
                .child(plain(host, usize::MAX))
                .into_any_element(),
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(look.ink_3)
                .child(plain(rest, max))
                .into_any_element(),
        ]
    }

    /// Where the link under the pointer in `tab_id`'s page leads; empty: no link.
    pub fn set_link_target(&mut self, tab_id: &str, url: &str, cx: &mut Context<Self>) {
        if url.is_empty() {
            if self.link_targets.remove(tab_id).is_some() {
                cx.notify();
            }
        } else if visible_tab_ids(&self.state).iter().any(|id| id == tab_id) {
            let target = (without_userinfo(url), false);
            if self.link_targets.get(tab_id).map(|(url, _)| url) != Some(&target.0) {
                self.link_targets.insert(tab_id.to_owned(), target);
                cx.notify();
            }
        }
    }

    /// The target of a link, at the bottom left of the page, or at the right if it would cover the
    /// link. The pointer passes through it.
    fn link_target_view(&self, tab_id: &str, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let (url, right) = self.link_targets.get(tab_id)?;
        let id = tab_id.to_owned();
        let t = &self.theme;
        let label = div()
            .id("link-target")
            .debug_selector(|| "link-target".into())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if let Some((_, right)) = this.link_targets.get_mut(&id).filter(|_| *over) {
                    *right = !*right;
                    cx.notify();
                }
            }))
            .absolute()
            .bottom(px(8.))
            .map(|d| match right {
                true => d.right(px(8.)),
                false => d.left(px(8.)),
            })
            // The two places never overlap.
            .max_w(gpui::relative(0.48))
            .overflow_hidden()
            .px(px(8.))
            .py(px(2.))
            .flex()
            .rounded(px(t.radius.small))
            .bg(t.color.overlay)
            .border_1()
            .border_color(self.look().line)
            .text_size(px(t.font.small))
            .children(self.address_text(url, || "link-target-host".into()));
        Some(label.into_any_element())
    }

    /// The bar on top of a page: back, forward and reload, the address, the bookmark star (web
    /// pages only), split view (with another tab in the space) and blocking. A bar narrower than
    /// `page_bar_narrow` leaves out back, forward, the star and split view, one narrower than half
    /// of that all but the address: it needs their room.
    fn page_bar(&mut self, tab: &Tab, width: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        let mut tab = tab.clone();
        if let Some(url) = self.page_urls.get(&tab.id) {
            tab.url.clone_from(url);
        }
        let tab = &tab;
        let narrow = width < t.size.page_bar_narrow;
        // Less than half of that: the address alone.
        let tiny = width < t.size.page_bar_narrow / 2.0;
        let look = self.look();
        let active = active_tab(&self.state).is_some_and(|a| a.id == tab.id);
        let mut nav = div().flex().flex_none().gap(px(2.));
        for (key, icon, label, command) in [
            ("back", "icons/back.svg", "Back (Alt+Left)", Command::GoBack),
            (
                "forward",
                "icons/forward.svg",
                "Forward (Alt+Right)",
                Command::GoForward,
            ),
            (
                "reload",
                "icons/reload.svg",
                "Reload (Ctrl+R)",
                Command::Reload,
            ),
        ] {
            if tiny || narrow && key != "reload" {
                continue;
            }
            let id = tab.id.clone();
            nav = nav.child(self.page_button(tab, key, icon, label, cx).on_click(
                cx.listener(move |this, _, _, cx| this.send_to_page(&id, command.clone(), cx)),
            ));
        }
        // Bookmark indicator: only for web pages; filled while the page is bookmarked.
        let web = tab.url.starts_with("https://") || tab.url.starts_with("http://");
        let bookmark = (web && !narrow).then(|| {
            let space_id = &self.state.active_space_id;
            let (icon, label) = if self.state.is_bookmarked(space_id, &tab.url) {
                ("icons/star-filled.svg", "Remove bookmark (Ctrl+D)")
            } else {
                ("icons/star.svg", "Bookmark this tab (Ctrl+D)")
            };
            let id = tab.id.clone();
            self.page_button(tab, "bookmark", icon, label, cx)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.send_to_page(&id, Command::ToggleBookmark, cx)
                }))
        });
        // Two pages on screen: back to this one. Otherwise the command bar asks for the other tab.
        let space = active_space(&self.state);
        let is_split = visible_tab_ids(&self.state).len() > 1;
        let can_split = space.pinned.len() + space.tabs.len() > 1;
        let split = (can_split && !narrow).then(|| {
            let label = if is_split {
                "Leave split view"
            } else {
                "Split view with another tab"
            };
            let id = tab.id.clone();
            self.page_button(tab, "split", "icons/split.svg", label, cx)
                // The focus stays where it is: closing the command bar gives it back to the page.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if is_split {
                        this.send_to_page(&id, Command::Split { split: None }, cx);
                    } else {
                        this.open_command_bar(BarMode::Navigate, window, cx);
                        this.input.update(cx, |input, cx| {
                            input.set_text(palette::SPLIT_WITH, cx);
                            input.go_to_end(cx);
                        });
                        this.suggest(cx);
                    }
                }))
        });
        let site = suvo_model::shield_site(&tab.url);
        let everywhere = self.state.shield.enabled;
        let off_sites = &self.state.shield.off_sites;
        let enabled = everywhere && site.as_ref().is_none_or(|s| !off_sites.contains(s));
        let max = t.size.title_max_chars;
        let name = site.as_ref().map(|s| plain(s, max));
        let (icon, label) = match (enabled, name.filter(|_| everywhere)) {
            (true, Some(site)) => (
                "icons/shield.svg",
                format!("Ads and trackers are blocked. Click to reload {site} without blocking"),
            ),
            (true, None) => (
                "icons/shield.svg",
                "Ads and trackers are blocked. Click to turn this off everywhere".into(),
            ),
            (false, Some(site)) => (
                "icons/shield-off.svg",
                format!(
                    "Ads and trackers are not blocked on {site}. Click to reload with blocking"
                ),
            ),
            (false, None) => (
                "icons/shield-off.svg",
                "Ads and trackers are not blocked anywhere. Click to block them".into(),
            ),
        };
        let id = tab.id.clone();
        // The count is the active tab's.
        let blocked = Some(self.state.shield.blocked_on_active_tab)
            .filter(|count| enabled && active && *count > 0);
        let shield = self
            .page_button(tab, "shield", icon, label, cx)
            .w_auto()
            .min_w(px(t.size.icon_button))
            .px(px(t.radius.small - look.ring_width))
            .gap(px(4.))
            .children(blocked.map(|count| {
                div()
                    .text_size(px(t.font.small))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.ink_2)
                    .child(count.to_string())
            }))
            .when(!enabled, |d| d.opacity(0.6))
            .on_click(cx.listener(move |this, _, _, cx| {
                let command = match site.clone().filter(|_| everywhere) {
                    Some(site) => Command::SetSiteShield {
                        site,
                        enabled: !enabled,
                    },
                    None => Command::SetShield { enabled: !enabled },
                };
                this.send_to_page(&id, command, cx)
            }));
        let address = self.shown_url(tab);
        let handle = self.handle(format!("address:{}", tab.id), cx);
        let id = tab.id.clone();
        let address = div()
            .id("address")
            .debug_selector(move || format!("address{}", if active { "" } else { "-other" }))
            .track_focus(&handle)
            .role(Role::Button)
            .aria_label(format!("Address: {}", plain(&address, usize::MAX)))
            .aria_keyshortcuts("Ctrl+L")
            // The focus stays where it is: closing the command bar gives it back to the page.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .flex_1()
            .min_w_0()
            .h(px(t.size.icon_button))
            .px(px(t.size.sidebar_padding))
            .flex()
            .items_center()
            .rounded(px(t.radius.small))
            .hover(move |s| s.bg(look.hover))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate_page(&id, cx);
                // After the tab is the active one: the command bar starts with its address.
                cx.defer_in(window, |this, window, cx| {
                    this.open_command_bar(BarMode::Navigate, window, cx)
                });
            }))
            .children(self.address_text(&address, move || {
                format!("address-host{}", if active { "" } else { "-other" })
            }));
        div()
            .flex_none()
            .w_full()
            .h(px(t.size.page_bar_height))
            .px(px(t.size.sidebar_padding))
            .flex()
            .items_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(look.line)
            .child(nav)
            .child(address)
            .children(bookmark)
            .children(split)
            .children((!tiny).then_some(shield))
    }

    /// "This version is more than 60 days old" (#29) or "Suvo 0.2.0 is out" (#191) at the bottom of
    /// the sidebar.
    fn build_notice(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let title: SharedString = match &self.new_version {
            Some((version, _)) => format!("Suvo {version} is out").into(),
            None => "Suvo needs an update".into(),
        };
        let text = if self.build_outdated {
            "This version is more than 60 days old and is missing security fixes."
        } else {
            "Updates bring security fixes."
        };
        let page = self.new_version.as_ref().map(|(_, page)| page.clone());
        let page = page.map(|page| (page, self.handle("new-version-page", cx)));
        let t = self.theme.clone();
        let look = self.ground_look();
        let dismiss = self
            .icon_button("build-outdated-dismiss", "icons/close.svg", "Dismiss", cx)
            .debug_selector(|| "build-outdated-dismiss".into())
            .on_click(cx.listener(|this, _, _, cx| {
                this.build_notice_dismissed = true;
                cx.notify();
            }));
        div()
            .id("build-outdated")
            .debug_selector(|| "build-outdated".into())
            .role(Role::Status)
            .aria_label(format!("{title}. {text}"))
            .pl(px(t.size.sidebar_padding))
            .flex()
            .items_start()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(t.font.caption))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(look.ink)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(t.font.small))
                            .text_color(look.ink_2)
                            .child(text),
                    )
                    .when_some(page, |d, (page, handle)| {
                        d.child(
                            div()
                                .id("new-version-page")
                                .debug_selector(|| "new-version-page".into())
                                .track_focus(&handle)
                                .role(Role::Link)
                                .aria_label("Get the new version")
                                .text_size(px(t.font.small))
                                .text_color(look.ink)
                                .underline()
                                .cursor_pointer()
                                .rounded(px(t.radius.small))
                                // The ring sits outside the text column.
                                .mx(px(-look.ring_width))
                                .border(px(look.ring_width))
                                .border_color(gpui::transparent_black())
                                .focus_visible(move |s| s.border_color(look.ring))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let input = Some(page.clone());
                                    this.send(Command::NewTab { input }, cx);
                                }))
                                .child("Get the new version"),
                        )
                    }),
            )
            .child(dismiss)
    }

    /// A small icon button for one download's action.
    fn download_button(
        &mut self,
        key: String,
        icon: &'static str,
        label: String,
        action: DownloadAction,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let handle = self.handle(key.clone(), cx);
        let t = &self.theme;
        let look = self.ground_look();
        let (size, icon_size, radius) = (t.size.icon_button, t.size.icon, t.radius.small);
        div()
            .id(ElementId::Name(key.clone().into()))
            .debug_selector(move || key.clone())
            .track_focus(&handle)
            .role(Role::Button)
            .aria_label(label.clone())
            .when(!self.overlay_has_keys(), |d| d.tooltip(tooltip(label, t)))
            .size(px(size))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(radius))
            .hover(move |s| s.bg(look.hover))
            .active(move |s| s.bg(look.active))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(action)))
            .child(svg().path(icon).size(px(icon_size)).text_color(look.ink_2))
    }

    /// Folds the downloads panel away and back. While folded, a line shows how far they are.
    fn downloads_toggle(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let folded = self.downloads_folded;
        let mut running = 0;
        // Of those whose size is known. The sizes are what servers claim: no integer sum.
        let (mut done, mut all) = (0., 0.);
        for d in &self.downloads {
            if let DownloadState::InProgress { received, total } = d.state {
                running += 1;
                if let Some(total) = total.filter(|t| *t > 0) {
                    done += received.min(total) as f64;
                    all += total as f64;
                }
            }
        }
        let fraction = (folded && all > 0.).then(|| (done / all) as f32);
        let label = if folded {
            "Show downloads"
        } else {
            "Hide downloads"
        };
        let name = match running {
            0 => "Downloads".to_owned(),
            n => format!("Downloads, {n} running"),
        };
        let look = self.ground_look();
        let icon_size = self.theme.size.icon;
        self.icon_button("toggle-downloads", "icons/download.svg", label, cx)
            .debug_selector(|| "toggle-downloads".into())
            .aria_label(name)
            .aria_expanded(!folded)
            // A click leaves the keys with the page.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .relative()
            .on_click(cx.listener(|this, _, _, cx| {
                this.downloads_folded = !this.downloads_folded;
                cx.notify();
            }))
            .when_some(fraction, |d, fraction| {
                d.child(
                    div()
                        .debug_selector(|| "downloads-progress".into())
                        .absolute()
                        .bottom_0()
                        .w(px(icon_size))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(look.line)
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded(px(1.))
                                .bg(look.ink_2),
                        ),
                )
            })
    }

    /// The sidebar's downloads panel: file name, status and origin, a progress line while
    /// running; cancel while running, open (harmless types only) and show in folder when done.
    fn downloads_panel(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.ground_look();
        let mut list = div()
            .id("downloads")
            .debug_selector(|| "downloads".into())
            .flex()
            .flex_col()
            .gap(px(t.size.row_gap))
            .role(Role::List)
            .aria_label("Downloads")
            .child(
                div()
                    .px(px(t.size.sidebar_padding))
                    .text_size(px(t.font.caption))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.ink_3)
                    .child("Downloads"),
            );
        for d in self.downloads.clone().into_iter().take(DOWNLOADS_SHOWN) {
            let name = plain(&d.file_name, 120);
            let origin = plain(&d.origin, 80);
            let status = status_text(&d.state);
            let mut buttons = div().flex().flex_none().items_center();
            if let DownloadState::InProgress { .. } = d.state {
                buttons = buttons.child(self.download_button(
                    format!("download-cancel-{}", d.id),
                    "icons/close.svg",
                    format!("Cancel download of {name}"),
                    DownloadAction::Cancel(d.id),
                    cx,
                ));
            } else if d.state == DownloadState::Complete {
                if can_open(&d) {
                    buttons = buttons.child(self.download_button(
                        format!("download-open-{}", d.id),
                        "icons/open.svg",
                        format!("Open {name}"),
                        DownloadAction::Open(d.id),
                        cx,
                    ));
                }
                buttons = buttons.child(self.download_button(
                    format!("download-folder-{}", d.id),
                    "icons/folder.svg",
                    format!("Show {name} in folder"),
                    DownloadAction::ShowInFolder(d.id),
                    cx,
                ));
            }
            let fraction = match d.state {
                DownloadState::InProgress {
                    received,
                    total: Some(total),
                } if total > 0 => Some(received.min(total) as f32 / total as f32),
                _ => None,
            };
            let failed = matches!(d.state, DownloadState::Failed | DownloadState::Cancelled);
            list = list.child(
                div()
                    .id(ElementId::Name(format!("download-{}", d.id).into()))
                    .role(Role::ListItem)
                    .aria_label(format!("{name}, {status}, from {origin}"))
                    .px(px(t.size.sidebar_padding))
                    .py(px(4.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .rounded(px(t.radius.row))
                    .hover(move |s| s.bg(look.hover))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(t.font.row))
                                            .text_color(if failed {
                                                look.ink_3
                                            } else {
                                                look.ink_2
                                            })
                                            .child(name.clone()),
                                    )
                                    // The origin on its own line, so it is not cut off.
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(t.font.small))
                                            .text_color(look.ink_3)
                                            .child(origin),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(t.font.small))
                                            .text_color(look.ink_3)
                                            .child(status),
                                    ),
                            )
                            .child(buttons),
                    )
                    .when_some(fraction, |row, f| {
                        row.child(
                            div()
                                .h(px(2.))
                                .w_full()
                                .rounded(px(1.))
                                .bg(look.line)
                                .child(
                                    div().h_full().w(relative(f)).rounded(px(1.)).bg(look.ink_3),
                                ),
                        )
                    }),
            );
        }
        list
    }

    /// What a content slot shows until `crates/webview` draws the page there.
    fn placeholder(&self, tab: Option<&Tab>) -> Div {
        let t = &self.theme;
        let look = self.look();
        match tab {
            Some(tab) => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .max_w(px(t.size.command_bar_width))
                .child(
                    div()
                        .text_size(px(t.font.input))
                        .text_color(look.ink_2)
                        .truncate()
                        .child(plain(&tab.title, t.size.title_max_chars)),
                )
                .child(
                    div()
                        .text_size(px(t.font.caption))
                        .text_color(look.ink_3)
                        .truncate()
                        .child(plain(&self.shown_url(tab), t.size.title_max_chars)),
                ),
            None => div()
                .text_size(px(t.font.caption))
                .text_color(look.ink_3)
                .child("No tab open. Press Ctrl+T to open one."),
        }
    }

    /// Two cards side by side, each with its page's bar: the left one gets `ratio` of the width
    /// minus the gap. The active one has a ring in the space colour.
    /// The `prompt` of the active tab's page lies over that page.
    fn split_view(
        &mut self,
        split: &Split,
        mut prompt: Option<gpui::AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.look();
        let both = self.card_width - SPLIT_GAP;
        let width = both * split.ratio as f32;
        let mut bar = |id: &str, width: f32| {
            let tab = find_tab(&self.state, id).cloned()?;
            Some(self.page_bar(&tab, width, cx))
        };
        let (left_bar, right_bar) = (bar(&split.left, width), bar(&split.right, both - width));
        let space = active_space(&self.state);
        let find = |id: &str| space.pinned.iter().chain(&space.tabs).find(|t| t.id == id);
        let active = space.active_tab_id.clone();
        let ratio = split.ratio as f32;
        let mut slot = |side: &'static str, tab_id: &str, grow: f32, bar: Option<Div>| {
            let tab = find(tab_id).cloned();
            let id = tab_id.to_owned();
            let is_active = active.as_deref() == Some(tab_id);
            let page = div()
                .debug_selector(move || side.into())
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .relative()
                .map(|d| match self.views.get(tab_id) {
                    Some(view) => d.child(div().absolute().inset_0().child(view.clone())),
                    None => d
                        .px(px(16.))
                        .when(!is_active, |d| d.opacity(0.7))
                        .child(self.placeholder(tab.as_ref())),
                })
                .children(self.hints_view(tab_id))
                .children(self.vim_label_view(tab_id))
                .children(self.link_target_view(tab_id, cx))
                .children(self.find_overlay(tab_id, cx))
                .children(self.dialog_overlay(tab_id, cx))
                .children(prompt.take_if(|_| is_active));
            // Settings cover both cards; a ring would stick out around them.
            self.card_box(is_active && self.settings.is_none())
                .id(side)
                .flex_grow(grow)
                .flex_shrink_0()
                .flex_basis(px(0.))
                .min_w_0()
                .h_full()
                // Capture phase: the page in the slot takes the click itself (it stops the
                // bubble phase), and a click on the inactive side also activates its tab.
                .capture_any_mouse_down(cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if !is_active && e.button == MouseButton::Left {
                        this.send(Command::ActivateTab { tab_id: id.clone() }, cx)
                    }
                }))
                .children(bar)
                .child(page)
        };
        let left = slot("split-left", &split.left, ratio, left_bar);
        let right = slot("split-right", &split.right, 1.0 - ratio, right_bar);
        let handle = self.handle("divider", cx);
        let ratio = split.ratio;
        // The hit area is `icon_button` wide (MASTER.md: hit areas >= 28 px), centred on the
        // 8 px gap and drawn above both slots; the gap's left edge is at (W - gap) * ratio.
        let hit = t.size.icon_button.max(SPLIT_GAP);
        let r = split.ratio as f32;
        let offset = SPLIT_GAP / 2.0 - SPLIT_GAP * r - hit / 2.0;
        let divider = div()
            .id("split-divider")
            .debug_selector(|| "split-divider".into())
            .group("split-divider")
            .track_focus(&handle)
            .role(Role::Splitter)
            // Clicks on the divider never reach the pages beneath it.
            .occlude()
            .aria_label("Resize split view")
            .aria_numeric_value((ratio * 100.0).round())
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(offset))
            .w(px(hit))
            .flex()
            .justify_center()
            .cursor(CursorStyle::ResizeLeftRight)
            .rounded(px(t.radius.small))
            .border(px(look.ring_width))
            .border_color(gpui::transparent_black())
            .focus_visible(move |s| s.border_color(look.ring))
            .on_drag(DraggedDivider, |_, _, _, cx| cx.new(|_| NoPreview))
            // The hit area overlaps both slots: their mouse-down (ActivateTab) must not fire.
            // Stopping it also skips GPUI's focus-on-click, so focus here.
            .on_mouse_down(MouseButton::Left, {
                let handle = handle.clone();
                move |_, window, cx| {
                    window.focus(&handle, cx);
                    cx.stop_propagation();
                }
            })
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                let step = match e.keystroke.key.as_str() {
                    "left" => -SPLIT_STEP,
                    "right" => SPLIT_STEP,
                    _ => return,
                };
                this.set_split_ratio(ratio + step, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .w(px(SPLIT_GAP))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover("split-divider", move |s| s.bg(look.active))
                    .child(
                        div()
                            .w(px(2.))
                            .h(px(t.size.row_height))
                            .rounded_full()
                            .bg(look.ink_3),
                    ),
            );
        // A zero-width anchor at `ratio` of the width; the divider hangs from it.
        let anchor = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(r))
            .w(px(0.))
            .child(divider);
        div()
            .id("split")
            .absolute()
            .inset_0()
            .flex()
            .on_drag_move(
                cx.listener(|this, e: &DragMoveEvent<DraggedDivider>, _, cx| {
                    this.on_divider_drag(e, cx)
                }),
            )
            .child(left)
            .child(div().w(px(SPLIT_GAP)).flex_none())
            .child(right)
            .child(anchor)
    }

    /// A card on the window ground: a column with its page's bar on top. `ring` marks the active
    /// half of a split view.
    fn card_box(&self, ring: bool) -> Div {
        let t = &self.theme;
        let look = self.look();
        let shadow = BoxShadow {
            color: t.color.shadow.into(),
            offset: point(px(0.), px(8.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        };
        let ring = ring.then(|| BoxShadow {
            color: look.ring,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(look.ring_width),
            inset: false,
        });
        div()
            .flex()
            .flex_col()
            .rounded(px(t.radius.card))
            .bg(t.color.card)
            .border(px(CARD_EDGE))
            .border_color(look.line)
            .shadow([shadow].into_iter().chain(ring).collect())
    }

    /// The radius of what fills a card up to its edge, such as the page.
    pub fn inner_radius(&self) -> f32 {
        (self.theme.radius.card - CARD_EDGE).max(0.0)
    }

    fn card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let margin = t.size.card_margin;
        let entity = cx.entity();
        // The split shows while one of its tabs is active; any other tab shows alone (the
        // split stays stored, so going back to one of its tabs shows it again).
        let active = active_space(&self.state).active_tab_id.as_deref();
        let split = active_space(&self.state)
            .split
            .clone()
            .filter(|s| active.is_some_and(|id| id == s.left || id == s.right));
        let tab = active_tab(&self.state).cloned();
        let tab = tab.as_ref();
        // Settings cover the prompt: it is not on screen.
        let asking = tab
            .filter(|_| self.settings.is_none())
            .map(|tab| tab.id.clone());
        self.prompts.on_screen(asking.as_deref());
        let prompt = asking.and_then(|tab_id| self.prompt_view(&tab_id, cx));
        let settings = self
            .is_settings_open()
            .then(|| self.settings_view(cx))
            .flatten();
        // In split view each slot draws its own tab's Vim label, find bar and dialog.
        let hints = tab
            .filter(|_| split.is_none())
            .and_then(|tab| self.hints_view(&tab.id));
        let (vim, link, find, dialog) = match (&split, tab) {
            (None, Some(tab)) => (
                self.vim_label_view(&tab.id),
                self.link_target_view(&tab.id, cx),
                self.find_overlay(&tab.id, cx),
                self.dialog_overlay(&tab.id, cx),
            ),
            _ => (None, None, None, None),
        };
        // The pages' area below the bars (`set_views`); its bounds go out as `ContentBounds`.
        let bounds = canvas(
            move |bounds, _, cx| entity.update(cx, |this, cx| this.report_bounds(bounds, cx)),
            |_, _, _, _| {},
        )
        .absolute();
        let bar_height = tab.map_or(0.0, |_| t.size.page_bar_height);
        let content = match &split {
            Some(split) => div()
                .child(
                    bounds
                        .top(px(CARD_EDGE + bar_height))
                        .bottom(px(CARD_EDGE))
                        .left(px(CARD_EDGE))
                        .right(px(CARD_EDGE)),
                )
                .child(self.split_view(split, prompt, cx)),
            None => {
                let page = div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(bounds.size_full())
                    .child(match tab.and_then(|t| self.views.get(&t.id)) {
                        Some(view) => div()
                            .absolute()
                            .inset_0()
                            .child(view.clone())
                            .into_any_element(),
                        None => self.placeholder(tab).into_any_element(),
                    })
                    .children(hints)
                    .children(vim)
                    .children(link)
                    .children(find)
                    .children(dialog)
                    .children(prompt);
                let bar = tab.map(|tab| self.page_bar(tab, self.card_width, cx));
                self.card_box(false).children(bar).child(page)
            }
        };
        div()
            .id("card")
            .flex_1()
            .min_w_0()
            .h_full()
            .pt(px(margin))
            .pr(px(margin))
            .pb(px(margin))
            .when(self.state.compact, |d| d.pl(px(margin)))
            .child(
                content
                    .id("content")
                    .relative()
                    .size_full()
                    .children(settings)
                    .when(self.state.compact, |d| {
                        d.children(self.devices_in_use_overlay(cx))
                    })
                    .children(self.vim_help_view(cx))
                    .when(self.fullscreen_notice.is_some(), |d| {
                        d.child(self.fullscreen_notice_view())
                    })
                    .when_some(self.toast.clone(), |d, (message, _)| {
                        d.child(self.toast_view(message))
                    })
                    .when(self.bar.is_some(), |d| d.child(self.command_bar(cx))),
            )
    }

    /// The box of a check box.
    fn check_mark(&self, checked: bool) -> Div {
        let look = self.look();
        div()
            .size(px(14.))
            .flex_none()
            .rounded(px(4.))
            .border_1()
            .border_color(look.ink_3)
            .when(checked, |d| d.bg(look.ring).border_color(look.ring))
    }

    /// The open question over the whole window; the page and the sidebar get no pointer input.
    fn confirm_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let confirm = self.confirm.as_ref()?;
        let t = &self.theme;
        let look = self.look();
        let button =
            |key: &'static str, label: &'static str, handle: &FocusHandle, accept: bool| {
                div()
                    .id(key)
                    .debug_selector(move || key.into())
                    .track_focus(handle)
                    .role(Role::Button)
                    .aria_label(label)
                    .h(px(t.size.row_height))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(t.radius.small))
                    .text_size(px(t.font.row))
                    .text_color(if accept { look.ink } else { look.ink_2 })
                    .when(accept, |d| d.bg(look.active))
                    .hover(move |s| s.bg(look.hover).text_color(look.ink))
                    .active(move |s| s.bg(look.active))
                    .border(px(look.ring_width))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(look.ring))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.answer_confirm(accept, window, cx)
                    }))
                    .child(label)
            };
        let panel = div()
            .id("confirm")
            .debug_selector(|| "confirm".into())
            .role(Role::AlertDialog)
            .aria_label(confirm.question.title.clone())
            .w(px(t.size.command_bar_width * 0.75))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .shadow(vec![BoxShadow {
                color: t.color.shadow.into(),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(
                div()
                    .text_size(px(t.font.input))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.ink)
                    .child(confirm.question.title.clone()),
            )
            .child(
                div()
                    .text_size(px(t.font.row))
                    .text_color(look.ink_2)
                    .child(confirm.question.message.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("confirm-cancel", "Cancel", &confirm.cancel, false))
                    .child(button(
                        "confirm-accept",
                        confirm.question.accept,
                        &confirm.accept,
                        true,
                    )),
            );
        Some(
            div()
                .id("confirm-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(t.color.scrim)
                .flex()
                .items_center()
                .justify_center()
                .px(px(16.))
                .child(panel)
                .into_any_element(),
        )
    }

    fn fullscreen_notice_view(&self) -> impl IntoElement {
        let t = &self.theme;
        let look = self.look();
        // Below the bar: it never covers the address of the page.
        div()
            .absolute()
            .top(px(t.size.page_bar_height + 16.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("fullscreen-notice")
                    .debug_selector(|| "fullscreen-notice".into())
                    .occlude()
                    .role(Role::Status)
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(t.radius.overlay))
                    .bg(t.color.overlay)
                    .border_1()
                    .border_color(look.line)
                    .text_size(px(t.font.caption))
                    .text_color(look.ink)
                    .child("The page is in full screen. Press Esc to exit."),
            )
    }

    fn toast_view(&self, message: String) -> impl IntoElement {
        let t = &self.theme;
        let look = self.look();
        div()
            .absolute()
            .bottom(px(16.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("toast")
                    .debug_selector(|| "toast".into())
                    .occlude()
                    .role(Role::Alert)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(t.radius.overlay))
                    .bg(t.color.overlay)
                    .border_1()
                    .border_color(look.line)
                    .text_size(px(t.font.caption))
                    .text_color(look.ink)
                    .child(div().size(px(6.)).rounded_full().bg(t.color.danger))
                    .child(message),
            )
    }

    fn command_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.look();
        let Some(bar) = &self.bar else {
            return div().into_any_element();
        };
        let card_h = self
            .content_bounds
            .map_or(600.0, |b| f32::from(b.size.height));
        let top = card_h * t.size.command_bar_top;
        let mut list = div()
            .id("suggestions")
            .role(Role::ListBox)
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(6.));
        for (i, s) in bar.suggestions.iter().enumerate() {
            let selected = bar.selected == Some(i);
            let icon = match s.kind {
                SuggestionKind::Open => "icons/globe.svg",
                SuggestionKind::Search => "icons/search.svg",
                SuggestionKind::Tab => "icons/forward.svg",
                SuggestionKind::Bookmark => "icons/star.svg",
                SuggestionKind::History => "icons/clock.svg",
                SuggestionKind::Action => "icons/command.svg",
            };
            // Tabs, bookmarks and history say what they are, in words (also read out).
            let kind = matches!(
                s.kind,
                SuggestionKind::Tab | SuggestionKind::Bookmark | SuggestionKind::History
            )
            .then(|| s.kind.label());
            let name = match kind {
                Some(kind) => format!("{kind}: {}", s.label),
                None => s.label.clone(),
            };
            list = list.child(
                div()
                    .id(("suggestion", i))
                    .role(Role::ListBoxOption)
                    .aria_selected(selected)
                    .aria_label(name)
                    .h(px(t.size.row_height + 4.0))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(t.radius.row))
                    .text_color(if selected { look.ink } else { look.ink_2 })
                    .when(selected, |d| d.bg(look.active))
                    .when(!selected, |d| d.hover(move |s| s.bg(look.hover)))
                    .on_click(cx.listener(move |this, _, window, cx| this.execute(i, window, cx)))
                    .child(
                        svg()
                            .path(icon)
                            .size(px(t.size.icon))
                            .flex_none()
                            .text_color(look.ink_3),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(s.label.clone()))
                    .when_some(kind, |d, kind| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(t.font.small))
                                .text_color(look.ink_3)
                                .child(kind),
                        )
                    })
                    .when(!s.detail.is_empty(), |d| {
                        d.child(
                            div()
                                .max_w(px(t.size.command_bar_width * 0.4))
                                .truncate()
                                .text_size(px(t.font.small))
                                .text_color(look.ink_3)
                                .child(s.detail.clone()),
                        )
                    }),
            );
        }
        let has_rows = !bar.suggestions.is_empty();
        div()
            .id("bar-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(top))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_command_bar(window, cx)),
            )
            .child(
                div()
                    .id("command-bar")
                    .role(Role::Dialog)
                    .aria_label("Command bar")
                    .w(px(t.size.command_bar_width))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(t.radius.overlay))
                    .bg(t.color.overlay)
                    .border_1()
                    .border_color(look.line)
                    .shadow(vec![BoxShadow {
                        color: t.color.shadow.into(),
                        offset: point(px(0.), px(12.)),
                        blur_radius: px(32.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(16.))
                            .py(px(12.))
                            .text_size(px(t.font.input))
                            .line_height(px(t.font.input + 7.0))
                            .child(
                                svg()
                                    .path("icons/search.svg")
                                    .size(px(t.size.icon))
                                    .flex_none()
                                    .text_color(look.ink_3),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(self.input.clone()),
                            ),
                    )
                    .when(has_rows, |d| {
                        d.child(div().h(px(1.)).bg(look.line)).child(list)
                    }),
            )
            .into_any_element()
    }
}

impl Chrome {
    /// The tab's dialog over its content slot: a scrim that keeps the pointer from
    /// the page, and a panel with the origin (from the URL the chrome was given, never from
    /// the page's text), the message as plain text and the buttons.
    fn dialog_overlay(&self, tab_id: &str, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let dialog: &OpenDialog = self.dialogs.get(tab_id)?;
        let ui = self.dialog_ui.get(tab_id)?;
        let t = &self.theme;
        let look = self.look();
        // "Leave site?" shows the origin under the title and our own text, never the page's.
        let (title, caption, message) = match dialog.kind {
            DialogKind::Leave { reload } => (
                if reload {
                    "Reload site?"
                } else {
                    "Leave site?"
                }
                .to_owned(),
                Some(dialog.origin.clone()),
                "Changes you made may not be saved.".to_owned(),
            ),
            DialogKind::SignIn { proxy: false } => (
                format!("Sign in to {}", dialog.origin),
                None,
                "This site asks for a user name and password.".to_owned(),
            ),
            DialogKind::SignIn { proxy: true } => (
                format!(
                    "Sign in to the proxy {}",
                    dialog.origin.trim_start_matches("http://")
                ),
                None,
                "Your network’s proxy asks for a user name and password.".to_owned(),
            ),
            _ => (says(&dialog.origin), None, dialog.message.clone()),
        };
        let (accept_label, cancel_label) = match dialog.kind {
            DialogKind::Alert => ("OK", None),
            DialogKind::Confirm | DialogKind::Prompt => ("OK", Some("Cancel")),
            DialogKind::Leave { reload: false } => ("Leave", Some("Stay")),
            DialogKind::Leave { reload: true } => ("Reload", Some("Stay")),
            DialogKind::SignIn { .. } => ("Sign in", Some("Cancel")),
        };
        let button = |key: &'static str,
                      label: &'static str,
                      handle: &FocusHandle,
                      primary: bool,
                      accept: bool| {
            let id = tab_id.to_owned();
            div()
                .id(key)
                .debug_selector(move || format!("{key}-{id}"))
                .track_focus(handle)
                .role(Role::Button)
                .aria_label(label)
                .h(px(t.size.row_height))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(t.radius.small))
                .text_size(px(t.font.row))
                .text_color(if primary { look.ink } else { look.ink_2 })
                .bg(if primary {
                    look.active
                } else {
                    gpui::transparent_black()
                })
                .hover(move |s| s.bg(look.hover).text_color(look.ink))
                .active(move |s| s.bg(look.active))
                .border(px(look.ring_width))
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(look.ring))
                .on_click({
                    let id = tab_id.to_owned();
                    cx.listener(move |this, _, _, cx| this.answer_dialog(&id, accept, cx))
                })
                .child(label)
        };
        let block = dialog.offer_block.then(|| {
            let id = tab_id.to_owned();
            let checked = ui.block;
            div()
                .id("dialog-block")
                .debug_selector({
                    let id = id.clone();
                    move || format!("dialog-block-{id}")
                })
                .track_focus(&ui.block_box)
                .role(Role::CheckBox)
                .aria_toggled(checked.into())
                .aria_label("Don’t allow more dialogs from this site")
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(t.size.row_height))
                .px(px(4.))
                .self_start()
                .mx(px(-4. - look.ring_width))
                .rounded(px(t.radius.small))
                .text_size(px(t.font.caption))
                .text_color(look.ink_2)
                .hover(move |s| s.bg(look.hover).text_color(look.ink))
                .border(px(look.ring_width))
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(look.ring))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(ui) = this.dialog_ui.get_mut(&id) {
                        ui.block = !ui.block;
                        cx.notify();
                    }
                }))
                .child(self.check_mark(checked))
                .child("Don’t allow more dialogs from this site")
        });
        let id = tab_id.to_owned();
        let sign_in = matches!(dialog.kind, DialogKind::SignIn { .. });
        let fields = match dialog.kind {
            DialogKind::Prompt => vec![(None, &ui.input)],
            // The names are drawn too: unlike a prompt, no message says what to type.
            DialogKind::SignIn { .. } => vec![
                (Some("User name"), &ui.input),
                (Some("Password"), &ui.password),
            ],
            _ => vec![],
        };
        let (accept, cancel, block_box) =
            (ui.accept.clone(), ui.cancel.clone(), ui.block_box.clone());
        let (user, password) = (ui.input.focus_handle(cx), ui.password.focus_handle(cx));
        // What Tab goes through, in the order drawn.
        let stops: Vec<FocusHandle> = fields
            .iter()
            .map(|(_, input)| input.focus_handle(cx))
            .chain(dialog.offer_block.then(|| block_box.clone()))
            .chain(cancel_label.map(|_| cancel.clone()))
            .chain([accept.clone()])
            .collect();
        let panel = div()
            .id("dialog")
            .debug_selector({
                let id = id.clone();
                move || format!("dialog-{id}")
            })
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .w(px(t.size.command_bar_width * 0.75))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .shadow(vec![BoxShadow {
                color: t.color.shadow.into(),
                offset: point(px(0.), px(12.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            // A click anywhere on the dialog gives it focus (a control takes it itself).
            .on_mouse_down(MouseButton::Left, {
                let id = tab_id.to_owned();
                cx.listener(move |this, _, window, cx| {
                    if !this.is_dialog_focused(&id, window, cx) {
                        this.focus_dialog = Some(id.clone());
                        cx.notify();
                    }
                })
            })
            // Escape answers Cancel / Stay. Enter or Space activates the focused button or
            // check box; Enter elsewhere (the prompt's field) answers OK, but from the user name
            // it goes on to an empty password.
            // Tab stays inside: the page beneath would get the next keys, and behind a sign-in it
            // still runs.
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let key = e.keystroke.key.as_str();
                let on_control = [&accept, &cancel, &block_box]
                    .iter()
                    .any(|h| h.is_focused(window));
                let m = &e.keystroke.modifiers;
                match key {
                    "tab" if !m.control && !m.alt && !m.platform => {
                        let step = if m.shift { stops.len() - 1 } else { 1 };
                        let next = stops
                            .iter()
                            .position(|h| h.is_focused(window))
                            .map_or(0, |at| (at + step) % stops.len());
                        window.focus(&stops[next], cx);
                    }
                    "escape" => this.answer_dialog(&id, false, cx),
                    // GPUI clicks the box when the key comes up.
                    "enter" | "space" if block_box.is_focused(window) => {}
                    "enter" | "space" if cancel.is_focused(window) => {
                        this.answer_dialog(&id, false, cx)
                    }
                    "enter"
                        if sign_in && user.is_focused(window) && this.lacks_password(&id, cx) =>
                    {
                        window.focus(&password, cx)
                    }
                    "enter" => this.answer_dialog(&id, true, cx),
                    "space" if on_control => this.answer_dialog(&id, true, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    // The origin wraps, never truncates: its end (the registrable domain) is
                    // what tells sites apart.
                    .child(
                        div()
                            .debug_selector({
                                let id = tab_id.to_owned();
                                move || format!("dialog-title-{id}")
                            })
                            .text_size(px(t.font.input))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(look.ink)
                            .child(title),
                    )
                    .when_some(caption, |d, caption| {
                        d.child(
                            div()
                                .text_size(px(t.font.caption))
                                .text_color(look.ink_3)
                                .child(caption),
                        )
                    }),
            )
            .when(!message.is_empty(), |d| {
                d.child(
                    div()
                        .id("dialog-message")
                        .debug_selector({
                            let id = tab_id.to_owned();
                            move || format!("dialog-message-{id}")
                        })
                        .max_h(px(t.size.row_height * 8.0))
                        .overflow_y_scroll()
                        .text_size(px(t.font.row))
                        .text_color(look.ink_2)
                        .child(message),
                )
            })
            .children(fields.into_iter().map(|(name, input)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .when_some(name, |d, name| {
                        d.child(
                            div()
                                .text_size(px(t.font.caption))
                                .text_color(look.ink_2)
                                .child(name),
                        )
                    })
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(t.radius.row))
                            .bg(look.hover)
                            .border_1()
                            .border_color(look.line)
                            .overflow_hidden()
                            .child(input.clone()),
                    )
            }))
            .children(block)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .when_some(cancel_label, |d, label| {
                        d.child(button("dialog-cancel", label, &ui.cancel, false, false))
                    })
                    .child(button("dialog-ok", accept_label, &ui.accept, true, true)),
            );
        let card_h = self
            .content_bounds
            .map_or(600.0, |b| f32::from(b.size.height));
        Some(
            div()
                .id("dialog-scrim")
                .absolute()
                .inset_0()
                // The page beneath gets no pointer input while its dialog is open.
                .occlude()
                .bg(t.color.scrim)
                .rounded_b(px(self.inner_radius()))
                .flex()
                .flex_col()
                .items_center()
                .px(px(16.))
                .pt(px(card_h * t.size.command_bar_top))
                .child(panel)
                .into_any_element(),
        )
    }

    /// Compact mode: the sidebar as a floating overlay over the card, sliding in from the
    /// left (`sidebar_slide_ms`, ease-out quint; instant with reduced motion).
    fn sidebar_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let shown = self.peek_shown();
        if !self.state.compact || (!self.peek.open && shown <= 0.0) {
            return None;
        }
        if !self.peek.open {
            // Sliding out: draw again until it is gone, so it leaves the tree.
            window.request_animation_frame();
        }
        let t = self.theme.clone();
        let look = self.look();
        let (from, to) = (self.peek.from, if self.peek.open { 1.0 } else { 0.0 });
        let (margin, width) = (t.size.card_margin, t.size.sidebar_width);
        let slide = Animation::new(Duration::from_millis(t.motion.sidebar_slide_ms))
            .with_easing(ease_out_quint());
        let overlay = div()
            .id("sidebar-overlay")
            .absolute()
            .top(px(margin))
            .bottom(px(margin))
            .w(px(width))
            // Pointer events over the overlay never reach the page beneath.
            .occlude()
            .on_mouse_exit(cx.listener(|this, _, _, cx| this.on_pointer_exit(cx)))
            .rounded(px(t.radius.card))
            .bg(self.current_ground())
            .border_1()
            .border_color(look.line)
            .shadow(vec![BoxShadow {
                color: t.color.shadow.into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(self.sidebar(cx));
        let hidden = -(width + margin);
        Some(
            overlay
                .with_animation(("peek", self.peek.generation), slide, move |el, delta| {
                    let shown = from + (to - from) * delta;
                    el.left(px(hidden + (margin - hidden) * shown))
                })
                .into_any_element(),
        )
    }
}

impl Render for Chrome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.tab_drag = false;
        }
        if self.glass_shown != Some(self.state.glass) {
            self.glass_shown = Some(self.state.glass);
            window.set_background_appearance(if self.state.glass {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            });
            #[cfg(target_os = "linux")]
            crate::blur::set(window, self.state.glass);
        }
        let size = &self.theme.size;
        let beside = if self.state.compact {
            size.card_margin
        } else {
            size.sidebar_width
        };
        self.card_width = f32::from(window.viewport_size().width) - beside - size.card_margin;
        let overlay = self.sidebar_overlay(window, cx);
        self.release_hidden_find(window, cx);
        self.close_stale_page_menu(cx);
        self.close_covered_tab_menu(window, cx);
        self.close_covered_space_panel(window, cx);
        if let Some(confirm) = &mut self.confirm {
            confirm.hold_focus(window, cx);
        } else if self.bar.is_none()
            && self.tab_menu.is_none()
            && self.space_panel.is_none()
            && let Some(settings) = &mut self.settings
        {
            settings.hold_focus(window, cx);
        }
        let onboarding = self
            .state
            .onboarding
            .then(|| self.settings_view(cx))
            .flatten();
        let confirm = self.confirm_view(cx);
        // A page's dialog waits until the question is answered or the command bar closed.
        if self.confirm.is_none()
            && self.settings.is_none()
            && !self.overlay_has_keys()
            && let Some(tab_id) = self.focus_dialog.take()
            && visible_tab_ids(&self.state).contains(&tab_id)
            && let Some(target) = self.dialog_focus(&tab_id, cx)
        {
            window.focus(&target, cx);
        }
        let t = &self.theme;
        let (from, to) = (self.fade.from, self.fade.to);
        let opacity = self.ground_opacity();
        let fade = Animation::new(Duration::from_millis(t.motion.space_fade_ms))
            .with_easing(ease_out_quint());
        let root = div()
            .id("chrome")
            .key_context("Chrome")
            .track_focus(&self.focus)
            .role(Role::Application)
            .aria_label("Suvo")
            .size_full()
            .flex()
            .font_family(t.font.family.clone())
            .text_size(px(t.font.row))
            .text_color(t.color.ink_2)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                this.on_pointer_move(e, window, cx)
            }))
            .on_mouse_exit(cx.listener(|this, _, _, cx| this.on_pointer_exit(cx)))
            .when(!self.state.compact, |d| d.child(self.sidebar(cx)))
            .child(self.card(cx))
            .child(div().absolute().track_focus(&self.resting))
            .children(overlay)
            .children(self.page_menu_view(cx))
            .children(self.tab_menu_view(cx))
            .children(self.space_panel_view(cx))
            .children(onboarding)
            .children(confirm);
        root.with_animation(("ground", self.fade.generation), fade, move |el, delta| {
            el.bg(Hsla::from(mix(from.into(), to.into(), delta)).opacity(opacity))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};

    #[gpui::test]
    fn a_long_address_scrolls_inside_the_bar(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = State::default();
        let url = format!("https://example.com/{}", "a".repeat(300));
        state
            .apply(Command::NewTab {
                input: Some(url.clone()),
            })
            .unwrap();
        let (chrome, cx) = cx.add_window_view(|window, cx| Chrome::new(state, window, cx));
        cx.simulate_keystrokes("ctrl-l");
        cx.run_until_parked();
        let input = chrome.read_with(cx, |chrome, _| chrome.input.clone());
        let bar_width = px(Theme::default().size.command_bar_width);
        input.read_with(cx, |input, _| {
            assert_eq!(input.text(), url);
            let bounds = input.last_bounds.expect("input painted");
            let line = input.last_layout.as_ref().expect("input painted");
            assert!(bounds.size.width < bar_width, "input box {bounds:?}");
            assert!(line.width > bounds.size.width, "line fits: {}", line.width);
            // The caret (end of the text) is inside the box.
            let caret = line.x_for_index(input.text().len()) - input.scroll_x;
            assert!(input.scroll_x > px(0.));
            assert!(
                caret >= px(0.) && caret <= bounds.size.width,
                "caret at {caret}"
            );
        });
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        input.read_with(cx, |input, _| assert_eq!(input.scroll_x, px(0.)));
    }

    #[test]
    fn user_info_is_never_shown() {
        assert_eq!(
            without_userinfo("https://bank.example.com:pw@evil.example/a"),
            "https://evil.example/a"
        );
        assert_eq!(
            without_userinfo("https://example.org/"),
            "https://example.org/"
        );
        assert_eq!(without_userinfo("about:blank"), "about:blank");
    }

    #[test]
    fn an_address_leaves_out_only_what_says_nothing() {
        for (url, scheme, host, rest) in [
            ("https://a.example/", "", "a.example", ""),
            (
                "https://a.example:8443/b?c#d",
                "",
                "a.example:8443",
                "/b?c#d",
            ),
            (
                "https://a.example/?q=http://b.example/",
                "",
                "a.example",
                "/?q=http://b.example/",
            ),
            // Not encrypted: said, unless it never leaves this computer.
            ("http://a.example/b", "http://", "a.example", "/b"),
            ("http://localhost:3000/b", "", "localhost:3000", "/b"),
            ("http://app.localhost/", "", "app.localhost", ""),
            ("http://127.0.0.1:80/", "", "127.0.0.1:80", ""),
            ("http://[::1]:3000/", "", "[::1]:3000", ""),
            ("http://[::1]/", "", "[::1]", ""),
            (
                "http://127.0.0.1.evil.example/",
                "http://",
                "127.0.0.1.evil.example",
                "",
            ),
            (
                "http://localhost.evil.example/",
                "http://",
                "localhost.evil.example",
                "",
            ),
            // An opener's origin.
            ("https://a.example", "", "a.example", ""),
            ("file:///home/a.html", "", "", "file:///home/a.html"),
            ("chrome://gpu/", "chrome://", "gpu", ""),
            ("about:blank", "", "", "about:blank"),
            (
                "data:text/html,https://a.example/",
                "",
                "",
                "data:text/html,https://a.example/",
            ),
            (
                "blob:https://a.example/1",
                "",
                "",
                "blob:https://a.example/1",
            ),
        ] {
            assert_eq!(address_parts(url), (scheme, host, rest), "{url}");
        }
    }

    #[gpui::test]
    fn glass_reaches_the_window_ground_only(cx: &mut TestAppContext) {
        let (chrome, cx) =
            cx.add_window_view(|window, cx| Chrome::new(State::default(), window, cx));
        chrome.update(cx, |chrome, cx| {
            let c = chrome.theme.color.clone();
            assert_eq!(chrome.ground_opacity(), c.glass_opacity);
            assert_eq!(chrome.ground_look().ink_3, c.glass_ink_3.into());
            // Opaque surfaces keep their inks, and the compact overlay its solid ground.
            assert_eq!(chrome.look().ink_3, c.ink_3.into());
            assert_eq!(chrome.current_ground().a, 1.0);
            assert_eq!(chrome.glass_shown, Some(true));

            let mut state = chrome.state.clone();
            state.compact = true;
            chrome.set_state(state.clone(), cx);
            assert_eq!(chrome.ground_look().ink_3, c.ink_3.into());

            state.compact = false;
            state.glass = false;
            chrome.set_state(state, cx);
            assert_eq!(chrome.ground_opacity(), 1.0);
            assert_eq!(chrome.ground_look().ink_3, c.ink_3.into());
        });
        cx.run_until_parked();
        chrome.read_with(cx, |chrome, _| assert_eq!(chrome.glass_shown, Some(false)));
    }

    #[gpui::test]
    fn the_window_is_light_dark_or_like_the_desktop(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (chrome, cx) =
            cx.add_window_view(|window, cx| Chrome::new(State::default(), window, cx));
        let desktop = |appearance, cx: &mut VisualTestContext| {
            chrome.update(cx, |chrome, cx| chrome.set_desktop(appearance, cx));
        };
        let set = |appearance, cx: &mut VisualTestContext| {
            chrome.update(cx, |chrome, cx| {
                let mut state = chrome.state.clone();
                state.appearance = appearance;
                chrome.set_state(state, cx);
            });
        };
        let assert_shows = |theme: Theme, cx: &mut VisualTestContext| {
            chrome.read_with(cx, |chrome, cx| {
                assert_eq!(chrome.theme.name, theme.name);
                let color = active_space(&chrome.state).color.clone();
                // At once, also what is typed in the command bar.
                assert_eq!(chrome.current_ground(), theme.ground(&color));
                let text = chrome.input.read(cx).colors.text;
                assert_eq!(text, theme.color.ink.into());
            });
        };
        // Light, whatever the desktop says, until the user wants something else.
        desktop(WindowAppearance::Dark, cx);
        assert_shows(Theme::default(), cx);
        set(Appearance::Desktop, cx);
        assert_shows(Theme::dark(), cx);
        desktop(WindowAppearance::Light, cx);
        assert_shows(Theme::default(), cx);
        set(Appearance::Dark, cx);
        assert_shows(Theme::dark(), cx);
        set(Appearance::Light, cx);
        assert_shows(Theme::default(), cx);
    }

    fn one_tab(url: &str) -> State {
        let mut state = State::default();
        state
            .apply(Command::NewTab {
                input: Some(url.into()),
            })
            .unwrap();
        state
    }

    #[gpui::test]
    fn a_finished_filter_update_keeps_the_selected_row(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (chrome, cx) =
            cx.add_window_view(|window, cx| Chrome::new(State::default(), window, cx));
        cx.simulate_keystrokes("ctrl-l");
        cx.simulate_input("update filter");
        cx.simulate_keystrokes("down");
        chrome.update(cx, |chrome, cx| {
            chrome.set_filter_lists("Last updated 2026-12-23", cx)
        });
        chrome.read_with(cx, |chrome, _| {
            let bar = chrome.bar.as_ref().expect("bar open");
            assert_eq!(bar.suggestions[1].detail, "Last updated 2026-12-23");
            assert_eq!(bar.selected, Some(1));
        });
    }

    #[gpui::test]
    fn favicons_are_decoded_once_and_dropped_with_their_tab(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = one_tab("https://example.org/");
        let icon = crate::favicon::tests::png_data_url(16, 16);
        state.spaces[0].tabs[0].favicon = Some(icon.clone());
        let (chrome, cx) = cx.add_window_view({
            let state = state.clone();
            |window, cx| Chrome::new(state, window, cx)
        });
        cx.run_until_parked();
        let decoded = chrome.read_with(cx, |chrome, _| chrome.favicons.get(&icon).cloned());
        assert!(matches!(decoded, Some(Some(_))), "decoded on start");

        let refused = "data:image/svg+xml;base64,PHN2Zy8+".to_owned();
        state.spaces[0].tabs[0].favicon = Some(refused.clone());
        chrome.update(cx, |chrome, cx| chrome.set_state(state.clone(), cx));
        cx.run_until_parked();
        chrome.read_with(cx, |chrome, _| {
            assert!(!chrome.favicons.contains_key(&icon), "dropped with its tab");
            assert!(matches!(chrome.favicons.get(&refused), Some(None)));
        });
    }

    #[gpui::test]
    fn an_about_blank_popup_shows_its_openers_origin(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = one_tab("https://opener.example/");
        let opener = state.spaces[0].tabs[0].id.clone();
        let popup = state.open_page_tab(&opener, "about:blank", true).unwrap();
        // The opener can give its popup a favicon too.
        state.tab_mut(&popup).unwrap().favicon = Some(crate::favicon::tests::png_data_url(16, 16));
        let (chrome, cx) = cx.add_window_view({
            let state = state.clone();
            |window, cx| Chrome::new(state, window, cx)
        });
        let shown = |chrome: &Entity<Chrome>, cx: &mut gpui::VisualTestContext| {
            chrome.read_with(cx, |chrome, _| {
                let tab = find_tab(&chrome.state, &popup).unwrap();
                (chrome.tab_label(tab), chrome.shown_url(tab))
            })
        };
        assert_eq!(shown(&chrome, cx).1, "about:blank", "without an opener");
        let has_icon = |chrome: &Entity<Chrome>, cx: &mut gpui::VisualTestContext| {
            chrome.read_with(cx, |chrome, _| {
                chrome
                    .favicon_image(find_tab(&chrome.state, &popup).unwrap())
                    .is_some()
            })
        };
        assert!(has_icon(&chrome, cx), "an ordinary tab draws its favicon");
        chrome.update(cx, |chrome, cx| {
            chrome.set_opener(
                &popup,
                &opener,
                "https://user:pw@login.opener.example:8443/a?b#c",
                cx,
            )
        });
        let origin = "https://login.opener.example:8443".to_owned();
        assert_eq!(shown(&chrome, cx), (origin.clone(), origin.clone()));
        assert!(!has_icon(&chrome, cx), "no favicon the opener chose");
        // The opener writes the popup's title too: the label stays the origin.
        state.tab_mut(&popup).unwrap().title = "Sign in to your bank".into();
        chrome.update(cx, |chrome, cx| chrome.set_state(state.clone(), cx));
        assert_eq!(shown(&chrome, cx), (origin.clone(), origin.clone()));
        chrome.read_with(cx, |chrome, _| {
            let tab = find_tab(&chrome.state, &popup).unwrap();
            assert_eq!(favicon::tile_letter(&chrome.shown_url(tab)), "L");
        });
        // The command bar would open the origin on Enter and leave the popup: it stays empty.
        cx.simulate_keystrokes("ctrl-l");
        chrome.read_with(cx, |chrome, cx| {
            assert!(chrome.bar.is_some());
            assert_eq!(chrome.input.read(cx).text(), "");
        });
        cx.simulate_keystrokes("escape");
        // A popup this popup opens shows the same origin, not "about:blank".
        let nested = state.open_page_tab(&popup, "about:blank", true).unwrap();
        chrome.update(cx, |chrome, cx| {
            chrome.set_state(state.clone(), cx);
            chrome.set_opener(&nested, &popup, "about:blank", cx);
        });
        chrome.read_with(cx, |chrome, _| {
            let tab = find_tab(&chrome.state, &nested).unwrap();
            assert_eq!(chrome.shown_url(tab), origin);
        });
        // It stays while a typed address loads: the opener's page is still on screen.
        let on_screen: HashMap<_, _> = [(popup.clone(), "about:blank".to_owned())].into();
        state.tab_mut(&popup).unwrap().url = "https://typed.example/".into();
        chrome.update(cx, |chrome, cx| {
            chrome.set_page_urls(on_screen, cx);
            chrome.set_state(state.clone(), cx);
        });
        assert_eq!(shown(&chrome, cx), (origin.clone(), origin.clone()));
        assert!(!has_icon(&chrome, cx), "no favicon the opener chose");
        cx.simulate_keystrokes("ctrl-l");
        chrome.read_with(cx, |chrome, cx| {
            assert_eq!(chrome.input.read(cx).text(), "");
        });
        cx.simulate_keystrokes("escape");
        chrome.update(cx, |chrome, cx| chrome.set_page_urls(HashMap::new(), cx));
        // ... and drops it once the popup commits another URL, for good.
        let tab = state.tab_mut(&popup).unwrap();
        tab.url = "https://elsewhere.example/".into();
        tab.title = tab.url.clone();
        chrome.update(cx, |chrome, cx| chrome.set_state(state.clone(), cx));
        assert_eq!(shown(&chrome, cx).1, "https://elsewhere.example/");
        state.tab_mut(&popup).unwrap().url = "about:blank".into();
        chrome.update(cx, |chrome, cx| chrome.set_state(state.clone(), cx));
        assert_eq!(shown(&chrome, cx).1, "about:blank");
    }

    #[gpui::test]
    fn a_popup_shows_its_own_address_as_soon_as_its_page_is_there(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = one_tab("https://opener.example/");
        let opener = state.spaces[0].tabs[0].id.clone();
        let (chrome, cx) = cx.add_window_view({
            let state = state.clone();
            |window, cx| Chrome::new(state, window, cx)
        });
        let asked = "https://asked.example/x";
        let popup = state.open_page_tab(&opener, asked, true).unwrap();
        let shown = |chrome: &Entity<Chrome>, cx: &mut gpui::VisualTestContext| {
            chrome.read_with(cx, |chrome, _| {
                let tab = find_tab(&chrome.state, &popup).unwrap();
                (chrome.tab_label(tab), chrome.shown_url(tab))
            })
        };
        let on_screen = |url: &str| HashMap::from([(popup.clone(), url.to_owned())]);
        // In the app's order: the tab comes to the chrome last.
        chrome.update(cx, |chrome, cx| {
            chrome.set_opener(&popup, &opener, "https://opener.example/", cx);
            chrome.set_page_urls(on_screen("about:blank"), cx);
            chrome.set_state(state.clone(), cx);
        });
        let origin = "https://opener.example".to_owned();
        assert_eq!(shown(&chrome, cx), (origin.clone(), origin));
        // Its page commits at the address it asked for: the state stays the same.
        chrome.update(cx, |chrome, cx| chrome.set_page_urls(on_screen(asked), cx));
        assert_eq!(shown(&chrome, cx), (asked.to_owned(), asked.to_owned()));
        cx.simulate_keystrokes("ctrl-l");
        chrome.read_with(cx, |chrome, cx| {
            assert_eq!(chrome.input.read(cx).text(), asked);
        });
    }

    #[gpui::test]
    fn a_lost_keyboard_switch_does_not_skip_the_next_fade(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = State::default();
        state
            .apply(Command::NewSpace {
                name: "Work".into(),
                color: "#5b8def".into(),
                icon: Icon::Work,
                isolated: false,
            })
            .unwrap();
        let (chrome, cx) = cx.add_window_view({
            let state = state.clone();
            |window, cx| Chrome::new(state, window, cx)
        });
        // Nobody applies the commands: the ActivateSpace from Ctrl+1 never lands.
        cx.simulate_keystrokes("ctrl-1");
        let pending = chrome.read_with(cx, |chrome, _| chrome.instant_switch.clone());
        assert_eq!(pending, Some(state.spaces[0].id.clone()));
        chrome.update(cx, |chrome, cx| chrome.set_state(state.clone(), cx));
        let pending = chrome.read_with(cx, |chrome, _| chrome.instant_switch.clone());
        assert_eq!(pending, None);
    }
}
