//! The chrome view: window ground, sidebar, content card and command bar.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use browser_model::{Command, Icon, Space, State, Tab};
use gpui::{
    Animation, AnimationExt, App, Bounds, BoxShadow, Context, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, KeyDownEvent, Pixels, Role, SharedString, Stateful,
    Subscription, Transformation, Window, canvas, div, ease_out_quint, percentage, point,
    prelude::*, px, svg,
};

use crate::palette::{BarMode, Suggestion, SuggestionKind, new_space_command, plain, suggestions};
use crate::text_input::{Changed, InputColors, TextInput};
use crate::theme::{Theme, mix};

/// The browser chrome. Render it as the window's root view, feed it every new
/// `browser_model::State` with [`Chrome::set_state`], and subscribe to the `Command`s it
/// emits (`cx.subscribe(&chrome, |chrome, command: &Command, cx| ...)`). Subscribe inside the
/// window's build closure: the first frame already reports `ContentBounds`.
pub struct Chrome {
    state: State,
    theme: Theme,
    focus: FocusHandle,
    input: Entity<TextInput>,
    bar: Option<Bar>,
    /// Focus handles of the focusable controls, by a stable key ("tab:<id>", "back", ...).
    handles: HashMap<String, FocusHandle>,
    content_bounds: Option<Bounds<Pixels>>,
    fade: Fade,
    toast: Option<(String, u64)>,
    toast_generation: u64,
    /// Space a keyboard switch (Ctrl+1..9) is heading to: shown without the cross-fade.
    /// Cleared by the next state update, whether or not the switch landed.
    instant_switch: Option<String>,
    _subscriptions: Vec<Subscription>,
}

struct Bar {
    mode: BarMode,
    selected: usize,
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

impl Focusable for Chrome {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Chrome {
    pub fn new(state: State, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let colors = input_colors(&theme, &active_space(&state).color);
        let input = cx.new(|cx| TextInput::new("Search or enter address", colors, cx));
        let subscription = cx.subscribe(&input, |this: &mut Self, _, _: &Changed, cx| {
            this.refresh_suggestions(cx);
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
        let ground = theme.ground(&active_space(&state).color);
        Self {
            state,
            theme,
            focus,
            input,
            bar: None,
            handles: HashMap::new(),
            content_bounds: None,
            fade: Fade {
                from: ground,
                to: ground,
                started: Instant::now(),
                generation: 0,
            },
            toast: None,
            toast_generation: 0,
            instant_switch: None,
            _subscriptions: vec![subscription, interceptor],
        }
    }

    pub fn state(&self) -> &State {
        &self.state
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
            self.input.update(cx, |input, _| input.colors = colors);
        }
        // Used once: a switch that never lands must not make a later one instant.
        self.instant_switch = None;
        self.state = state;
        let live: std::collections::HashSet<String> = self
            .state
            .spaces
            .iter()
            .flat_map(|s| {
                std::iter::once(format!("space:{}", s.id)).chain(
                    s.pinned
                        .iter()
                        .chain(&s.tabs)
                        .map(|t| format!("tab:{}", t.id)),
                )
            })
            .collect();
        self.handles
            .retain(|key, _| live.contains(key) || !key.contains(':'));
        self.refresh_suggestions(cx);
        cx.notify();
    }

    /// Shows an error (the `Display` text of a `browser_model::ModelError`) as a toast.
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

    pub fn is_command_bar_open(&self) -> bool {
        self.bar.is_some()
    }

    /// Opens the command bar. In `Navigate` mode it starts with the active tab's address.
    pub fn open_command_bar(&mut self, mode: BarMode, window: &mut Window, cx: &mut Context<Self>) {
        let return_focus = match &self.bar {
            Some(bar) => bar.return_focus.clone(),
            None => window.focused(cx),
        };
        let text = match mode {
            BarMode::Navigate => active_tab(&self.state)
                .map(|t| t.url.clone())
                .filter(|u| u != "about:blank")
                .unwrap_or_default(),
            BarMode::NewTab => String::new(),
        };
        self.bar = Some(Bar {
            mode,
            selected: 0,
            suggestions: Vec::new(),
            return_focus,
        });
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        self.refresh_suggestions(cx);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    pub fn close_command_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = self.bar.take() {
            let target = bar.return_focus.unwrap_or_else(|| self.focus.clone());
            window.focus(&target, cx);
            cx.notify();
        }
    }

    fn refresh_suggestions(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.bar else { return };
        let query = self.input.read(cx).text().to_owned();
        bar.suggestions = suggestions(
            &query,
            bar.mode,
            &self.state,
            &self.theme.color.space_palette,
            self.theme.size.title_max_chars,
            self.theme.size.command_bar_rows,
        );
        bar.selected = 0;
        cx.notify();
    }

    fn execute(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let command = self
            .bar
            .as_ref()
            .and_then(|bar| bar.suggestions.get(index))
            .map(|s| s.command.clone());
        self.close_command_bar(window, cx);
        if let Some(command) = command {
            cx.emit(command);
        }
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        cx.emit(command);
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
                if let Some(tab_id) = neighbour_tab(&self.state, step) {
                    self.send(Command::ActivateTab { tab_id }, cx);
                }
                return true;
            }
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

    /// Focus traversal (bubble phase, so a focused page gets Tab first once webviews exist).
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = &event.keystroke.modifiers;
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
        match key {
            "escape" => self.close_command_bar(window, cx),
            "enter" => {
                let selected = bar.selected;
                self.execute(selected, window, cx);
            }
            "down" if count > 0 => bar.selected = (bar.selected + 1) % count,
            "up" if count > 0 => bar.selected = (bar.selected + count - 1) % count,
            // Tab never leaves the bar, even without rows: focus must not move behind it.
            "tab" if count == 0 => {}
            "tab" => {
                bar.selected = if shift {
                    (bar.selected + count - 1) % count
                } else {
                    (bar.selected + 1) % count
                }
            }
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

fn active_tab(state: &State) -> Option<&Tab> {
    let space = active_space(state);
    let id = space.active_tab_id.as_deref()?;
    space.pinned.iter().chain(&space.tabs).find(|t| t.id == id)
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

/// The host of a URL, for the letter tile and the placeholder.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let end = rest.find(['/', '?', '#', ':']).unwrap_or(rest.len());
    rest[..end].trim_start_matches("www.")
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
    fn look(&self) -> Look {
        let c = &self.theme.color;
        Look {
            ink: c.ink.into(),
            ink_2: c.ink_2.into(),
            ink_3: c.ink_3.into(),
            hover: c.fill_hover.into(),
            active: c.fill_active.into(),
            line: c.line.into(),
            ring: self.theme.focus(&active_space(&self.state).color),
            ring_width: self.theme.size.focus_ring,
        }
    }

    /// A square icon-only button with a focus ring, accessible name and hover fill.
    fn icon_button(
        &mut self,
        key: &'static str,
        icon: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let look = self.look();
        let (size, icon_size, radius) = (t.size.icon_button, t.size.icon, t.radius.small);
        let handle = self.handle(key, cx);
        div()
            .id(key)
            .track_focus(&handle)
            .role(Role::Button)
            .aria_label(label)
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

    fn favicon(&self, tab: &Tab, id: ElementId, cx: &App) -> gpui::AnyElement {
        let t = &self.theme;
        let look = self.look();
        let size = px(t.size.favicon);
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
        // Favicons arrive as `data:` URLs from the app; decoding them is a follow-up, so every
        // tab shows its host's first letter.
        let letter = host(&tab.url)
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "\u{00b7}".into());
        div()
            .size(size)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(t.radius.small - 2.0))
            .bg(look.active)
            .text_size(px(t.font.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(look.ink)
            .child(letter)
            .into_any_element()
    }

    fn tab_row(&mut self, tab: &Tab, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.look();
        let title = plain(
            if tab.title.is_empty() {
                &tab.url
            } else {
                &tab.title
            },
            t.size.title_max_chars,
        );
        let title = if title.is_empty() {
            "New tab".to_owned()
        } else {
            title
        };
        let group: SharedString = format!("tab-row-{}", tab.id).into();
        let (row_height, radius, gap) = (t.size.row_height, t.radius.row, t.size.sidebar_padding);
        let close_size = t.size.icon_button - 6.0;
        let icon = t.size.icon - 2.0;
        let handle = self.handle(format!("tab:{}", tab.id), cx);
        let favicon = self.favicon(tab, ElementId::Name(format!("spin-{}", tab.id).into()), cx);
        let (activate_id, close_id, key_id) = (tab.id.clone(), tab.id.clone(), tab.id.clone());
        div()
            .id(ElementId::Name(format!("tab-{}", tab.id).into()))
            .group(group.clone())
            .track_focus(&handle)
            .role(Role::Tab)
            .aria_selected(active)
            .aria_label(title.clone())
            .h(px(row_height))
            .w_full()
            .px(px(gap))
            .flex()
            .items_center()
            .gap(px(gap))
            .rounded(px(radius))
            .text_color(if active { look.ink } else { look.ink_2 })
            .when(active, |d| {
                d.bg(look.active).font_weight(FontWeight::MEDIUM)
            })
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
        let look = self.look();
        let cols = t.size.pinned_columns as f32;
        let inner = t.size.sidebar_width - 2.0 * t.size.sidebar_padding;
        let tile_w = (inner - (cols - 1.0) * t.size.pinned_gap) / cols;
        let mut grid = div().flex().flex_wrap().gap(px(t.size.pinned_gap));
        for tab in &space.pinned {
            let active = space.active_tab_id.as_deref() == Some(tab.id.as_str());
            let handle = self.handle(format!("tab:{}", tab.id), cx);
            let tab_id = tab.id.clone();
            let label = plain(
                if tab.title.is_empty() {
                    &tab.url
                } else {
                    &tab.title
                },
                t.size.title_max_chars,
            );
            let favicon = self.favicon(tab, ElementId::Name(format!("spin-{}", tab.id).into()), cx);
            grid = grid.child(
                div()
                    .id(ElementId::Name(format!("pinned-{}", tab.id).into()))
                    .track_focus(&handle)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_label(label)
                    .w(px(tile_w))
                    .h(px(t.size.pinned_tile_height))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radius.card))
                    .bg(if active { look.active } else { look.hover })
                    .hover(move |s| s.bg(look.active))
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
                    .child(favicon),
            );
        }
        grid
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.look();
        let space = active_space(&self.state).clone();
        let shield = self.state.shield.clone();

        let back = self
            .icon_button("back", "icons/back.svg", "Back", cx)
            .on_click(cx.listener(|this, _, _, cx| this.send(Command::GoBack, cx)));
        let forward = self
            .icon_button("forward", "icons/forward.svg", "Forward", cx)
            .on_click(cx.listener(|this, _, _, cx| this.send(Command::GoForward, cx)));
        let reload = self
            .icon_button("reload", "icons/reload.svg", "Reload", cx)
            .on_click(cx.listener(|this, _, _, cx| this.send(Command::Reload, cx)));
        let shield_icon = if shield.enabled {
            "icons/shield.svg"
        } else {
            "icons/shield-off.svg"
        };
        let shield_label = if shield.enabled {
            "Blocking ads and trackers: on"
        } else {
            "Blocking ads and trackers: off"
        };
        let enabled = shield.enabled;
        let shield_button = self
            .icon_button("shield", shield_icon, shield_label, cx)
            .w_auto()
            .px(px(t.radius.small))
            .gap(px(4.))
            .when(enabled && shield.blocked_on_active_tab > 0, |d| {
                d.child(
                    div()
                        .text_size(px(t.font.small))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(look.ink_2)
                        .child(shield.blocked_on_active_tab.to_string()),
                )
            })
            .when(!enabled, |d| d.opacity(0.6))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.send(Command::SetShield { enabled: !enabled }, cx)
            }));
        let nav = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(back)
            .child(forward)
            .child(reload)
            .child(div().flex_1())
            .child(shield_button);

        let mut tabs = div()
            .id("tabs")
            .flex()
            .flex_col()
            .gap(px(t.size.row_gap))
            .role(Role::TabList)
            .aria_label("Tabs");
        for tab in &space.tabs {
            let active = space.active_tab_id.as_deref() == Some(tab.id.as_str());
            tabs = tabs.child(self.tab_row(tab, active, cx));
        }
        let new_tab_handle = self.handle("new-tab", cx);
        let new_tab =
            div()
                .id("new-tab")
                .track_focus(&new_tab_handle)
                .role(Role::Button)
                .h(px(t.size.row_height))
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

        let space_title = div()
            .flex()
            .items_center()
            .gap(px(t.size.sidebar_padding))
            .px(px(t.size.sidebar_padding))
            .pt(px(t.size.sidebar_padding))
            .text_size(px(t.font.caption))
            .font_weight(FontWeight::MEDIUM)
            .text_color(look.ink_3)
            .child(
                svg()
                    .path(icon_path(space.icon))
                    .size(px(t.size.icon - 2.0))
                    .text_color(t.space(&space.color)),
            )
            .child(div().truncate().child(plain(&space.name, 60)));

        let mut switcher = div()
            .id("spaces")
            .flex()
            .items_center()
            .gap(px(2.))
            .role(Role::TabList)
            .aria_label("Spaces");
        for (i, s) in self.state.spaces.clone().iter().enumerate() {
            let active = s.id == self.state.active_space_id;
            let handle = self.handle(format!("space:{}", s.id), cx);
            let space_id = s.id.clone();
            let label = format!("{} (Ctrl+{})", plain(&s.name, 60), i + 1);
            switcher = switcher.child(
                div()
                    .id(ElementId::Name(format!("space-{}", s.id).into()))
                    .track_focus(&handle)
                    .role(Role::Tab)
                    .aria_selected(active)
                    .aria_label(label)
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
                                t.space(&s.color)
                            } else {
                                look.ink_3
                            }),
                    ),
            );
        }
        let new_space = self
            .icon_button("new-space", "icons/plus.svg", "New space", cx)
            .on_click(cx.listener(|this, _, _, cx| {
                let command = new_space_command(&this.state, &this.theme.color.space_palette);
                this.send(command, cx)
            }));
        switcher = switcher.child(new_space);

        div()
            .id("sidebar")
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_command_bar(window, cx)),
            )
            .w(px(t.size.sidebar_width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(t.size.sidebar_padding))
            .p(px(t.size.sidebar_padding))
            .child(nav)
            .when(!space.pinned.is_empty(), |d| {
                d.child(self.pinned_grid(&space, cx))
            })
            .child(space_title)
            .child(
                div()
                    .id("tab-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(t.size.row_gap))
                    .child(tabs)
                    .child(new_tab),
            )
            .child(div().h(px(1.)).bg(look.line))
            .child(switcher)
    }

    fn card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme.clone();
        let look = self.look();
        let tab = active_tab(&self.state).cloned();
        let shadow_color: Hsla = t.color.shadow.into();
        let margin = t.size.card_margin;
        let entity = cx.entity();
        let placeholder = match &tab {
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
                        .child(plain(&tab.url, t.size.title_max_chars)),
                ),
            None => div()
                .text_size(px(t.font.caption))
                .text_color(look.ink_3)
                .child("No tab open. Press Ctrl+T to open one."),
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
                div()
                    .id("content")
                    .relative()
                    .size_full()
                    .rounded(px(t.radius.card))
                    .bg(t.color.card)
                    .border_1()
                    .border_color(look.line)
                    .shadow(vec![BoxShadow {
                        color: shadow_color,
                        offset: point(px(0.), px(8.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    // The slot `crates/webview` will fill; its bounds go out as `ContentBounds`.
                    .child(
                        canvas(
                            move |bounds, _, cx| {
                                entity.update(cx, |this, cx| this.report_bounds(bounds, cx))
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(placeholder)
                    .when_some(self.toast.clone(), |d, (message, _)| {
                        d.child(self.toast_view(message))
                    })
                    .when(self.bar.is_some(), |d| d.child(self.command_bar(cx))),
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
            let selected = i == bar.selected;
            let icon = match s.kind {
                SuggestionKind::Open => "icons/globe.svg",
                SuggestionKind::Search => "icons/search.svg",
                SuggestionKind::Tab => "icons/forward.svg",
                SuggestionKind::Action => "icons/command.svg",
            };
            list = list.child(
                div()
                    .id(("suggestion", i))
                    .role(Role::ListBoxOption)
                    .aria_selected(selected)
                    .aria_label(s.label.clone())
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

impl Render for Chrome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let (from, to) = (self.fade.from, self.fade.to);
        let fade = Animation::new(Duration::from_millis(t.motion.space_fade_ms))
            .with_easing(ease_out_quint());
        let root = div()
            .id("chrome")
            .key_context("Chrome")
            .track_focus(&self.focus)
            .role(Role::Application)
            .aria_label("Browser")
            .size_full()
            .flex()
            .font_family(t.font.family.clone())
            .text_size(px(t.font.row))
            .text_color(t.color.ink_2)
            .on_key_down(cx.listener(Self::on_key_down))
            .when(!self.state.compact, |d| d.child(self.sidebar(cx)))
            .child(self.card(cx));
        root.with_animation(("ground", self.fade.generation), fade, move |el, delta| {
            el.bg(Hsla::from(mix(from.into(), to.into(), delta)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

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
        let (chrome, cx) =
            cx.add_window_view(|window, cx| Chrome::new(state, Theme::default(), window, cx));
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

    #[gpui::test]
    fn a_lost_keyboard_switch_does_not_skip_the_next_fade(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut state = State::default();
        state
            .apply(Command::NewSpace {
                name: "Work".into(),
                color: "#5b8def".into(),
                icon: Icon::Work,
            })
            .unwrap();
        let (chrome, cx) = cx.add_window_view({
            let state = state.clone();
            |window, cx| Chrome::new(state, Theme::default(), window, cx)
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
