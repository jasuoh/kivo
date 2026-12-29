//! The panel that names a space and gives it a colour and an icon: a click on the space's name, or
//! a right click on it in the switcher. Every change is sent at once.

use super::*;

const ICONS: [(Icon, &str); 8] = [
    (Icon::Home, "Home"),
    (Icon::Work, "Work"),
    (Icon::Code, "Code"),
    (Icon::Star, "Star"),
    (Icon::Heart, "Heart"),
    (Icon::Book, "Book"),
    (Icon::Music, "Music"),
    (Icon::Globe, "Globe"),
];

pub(super) struct SpacePanel {
    space_id: String,
    /// Where it opens, in the window.
    at: gpui::Point<Pixels>,
    name: Entity<TextInput>,
    /// One focus stop per group: the arrow keys choose in it.
    colors: FocusHandle,
    icons: FocusHandle,
    pub(super) return_focus: Option<FocusHandle>,
    /// The active tab when it opened.
    over: Option<String>,
    _changed: Subscription,
}

impl SpacePanel {
    fn stops(&self, cx: &App) -> [FocusHandle; 3] {
        let name = self.name.read(cx).focus_handle(cx);
        [name, self.colors.clone(), self.icons.clone()]
    }
}

/// The choice `step` places after the selected one, around the ends; the first if none is selected.
fn step_from(selected: Option<usize>, step: isize, count: usize) -> usize {
    selected.map_or(0, |i| {
        (i as isize + step).rem_euclid(count as isize) as usize
    })
}

impl Chrome {
    pub(super) fn open_space_panel(
        &mut self,
        space_id: &str,
        at: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm.is_some() || self.bar.is_some() || self.space_panel.is_some() {
            return;
        }
        let Some(space) = self.state.spaces.iter().find(|s| s.id == space_id) else {
            return;
        };
        let colors = input_colors(&self.theme, &space.color);
        let text = space.name.clone();
        let name = cx.new(|cx| {
            let mut input = TextInput::new("Name", colors, cx).labelled("Name of the space");
            input.set_text(text, cx);
            input
        });
        let id = space_id.to_owned();
        let changed = cx.subscribe(&name, move |this: &mut Self, input, _: &Changed, cx| {
            let name = input.read(cx).text().trim().to_owned();
            let space = this.state.spaces.iter().find(|s| s.id == id);
            // A space always has a name: an empty field keeps the last one.
            if !name.is_empty() && space.is_some_and(|s| s.name != name) {
                this.update_space(&id, Some(name), None, None, cx);
            }
        });
        let return_focus = window.focused(cx);
        window.focus(&name.focus_handle(cx), cx);
        self.space_panel = Some(SpacePanel {
            space_id: space_id.to_owned(),
            at,
            name,
            colors: cx.focus_handle(),
            icons: cx.focus_handle(),
            return_focus,
            over: active_tab(&self.state).map(|t| t.id.clone()),
            _changed: changed,
        });
        cx.notify();
    }

    fn update_space(
        &mut self,
        space_id: &str,
        name: Option<String>,
        color: Option<String>,
        icon: Option<Icon>,
        cx: &mut Context<Self>,
    ) {
        let space_id = space_id.to_owned();
        self.send(
            Command::UpdateSpace {
                space_id,
                name,
                color,
                icon,
            },
            cx,
        );
    }

    pub(super) fn close_space_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.space_panel.take() else {
            return;
        };
        // A prompt may have appeared beneath the panel.
        self.prompts.wait_again();
        if panel.stops(cx).iter().any(|h| h.is_focused(window)) {
            window.focus(panel.return_focus.as_ref().unwrap_or(&self.focus), cx);
        }
        cx.notify();
    }

    /// Closes the panel if its space is gone in `state`, or the page that had the focus may be.
    /// Returns whether it did: the app then rests the focus ([`Chrome::rest_focus`]).
    pub fn close_stale_space_panel(&mut self, state: &State, cx: &mut Context<Self>) -> bool {
        let over = active_tab(state).map(|t| &t.id);
        let stale = |panel: &mut SpacePanel| {
            panel.over.as_ref() != over || !state.spaces.iter().any(|s| s.id == panel.space_id)
        };
        let closed = self.space_panel.take_if(stale).is_some();
        if closed {
            self.prompts.wait_again();
            cx.notify();
        }
        closed
    }

    /// The caret and the selection of the name follow the space's colour.
    pub(super) fn recolor_space_panel(&self, cx: &mut Context<Self>) {
        let Some(panel) = &self.space_panel else {
            return;
        };
        let mut spaces = self.state.spaces.iter();
        if let Some(space) = spaces.find(|s| s.id == panel.space_id) {
            let colors = input_colors(&self.theme, &space.color);
            panel.name.update(cx, |name, _| name.colors = colors);
        }
    }

    /// Every frame: what else took the keyboard keeps it.
    pub(super) fn close_covered_space_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.space_panel else {
            return;
        };
        let focused = panel.stops(cx).iter().any(|h| h.is_focused(window));
        if self.confirm.is_some() || self.bar.is_some() || !focused {
            self.close_space_panel(window, cx);
        }
    }

    /// Keys while the panel is open. Returns whether the key was used: a shortcut closes the panel
    /// and goes on, text and editing keys go to the name.
    pub(super) fn on_space_panel_key(
        &mut self,
        k: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.space_panel else {
            return false;
        };
        let m = &k.modifiers;
        let stops = panel.stops(cx);
        let current = stops.iter().position(|h| h.is_focused(window));
        let in_name = current == Some(0);
        if m.control || m.alt || m.platform || k.key == "f12" {
            let edits = matches!(k.key.as_str(), "a" | "c" | "v" | "x");
            // AltGr types characters, and so does Option on macOS.
            let types = m.alt && (m.control || cfg!(target_os = "macos"));
            if !(in_name && (edits && m.secondary(cx) || types)) {
                self.close_space_panel(window, cx);
            }
            return false;
        }
        match k.key.as_str() {
            "escape" | "enter" => self.close_space_panel(window, cx),
            "tab" => {
                let step = if m.shift { -1 } else { 1 };
                window.focus(&stops[step_from(current, step, stops.len())], cx);
                cx.notify();
            }
            _ if in_name => return false,
            "right" | "down" => self.step_space_choice(current == Some(1), 1, cx),
            "left" | "up" => self.step_space_choice(current == Some(1), -1, cx),
            _ => {}
        }
        true
    }

    fn step_space_choice(&mut self, color: bool, step: isize, cx: &mut Context<Self>) {
        let Some(id) = self.space_panel.as_ref().map(|p| p.space_id.clone()) else {
            return;
        };
        let Some(space) = self.state.spaces.iter().find(|s| s.id == id) else {
            return;
        };
        if color {
            let palette = &self.theme.color.space_palette;
            let selected = palette.iter().position(|c| *c == space.color);
            let next = palette[step_from(selected, step, palette.len())].clone();
            self.update_space(&id, None, Some(next), None, cx);
        } else {
            let selected = ICONS.iter().position(|(icon, _)| *icon == space.icon);
            let next = ICONS[step_from(selected, step, ICONS.len())].0;
            self.update_space(&id, None, None, Some(next), cx);
        }
    }

    pub(super) fn space_panel_view(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let panel = self.space_panel.as_ref()?;
        let space = self.state.spaces.iter().find(|s| s.id == panel.space_id)?;
        let t = &self.theme;
        let look = self.look();
        let group = |label: &'static str, handle: &FocusHandle| {
            div()
                .id(label)
                .track_focus(handle)
                .role(Role::RadioGroup)
                .aria_label(label)
                .flex()
                .gap(px(2.))
                .rounded(px(t.radius.small))
                .border(px(look.ring_width))
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(look.ring))
        };
        let choice = |key: String, label: String, selected: bool| {
            let selector = key.clone();
            div()
                .id(ElementId::Name(key.into()))
                .debug_selector(move || selector)
                .role(Role::RadioButton)
                .aria_toggled(selected.into())
                .aria_label(label)
                .size(px(t.size.icon_button))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(t.radius.small))
                .when(selected, |d| d.bg(look.active))
                .when(!selected, |d| d.hover(move |s| s.bg(look.hover)))
        };
        let mut colors = group("Colour", &panel.colors);
        for (i, color) in t.color.space_palette.iter().enumerate() {
            let label = format!("Colour {}", i + 1);
            let (id, value) = (space.id.clone(), color.clone());
            colors = colors.child(
                choice(format!("space-color-{i}"), label, *color == space.color)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_space(&id, None, Some(value.clone()), None, cx)
                    }))
                    .child(
                        div()
                            .size(px(t.size.icon))
                            .rounded_full()
                            .bg(crate::theme::parse_hex(color).unwrap_or(t.color.ink_3)),
                    ),
            );
        }
        let mut icons = group("Icon", &panel.icons);
        for (i, (icon, label)) in ICONS.into_iter().enumerate() {
            let selected = icon == space.icon;
            let id = space.id.clone();
            icons = icons.child(
                choice(format!("space-icon-{i}"), label.into(), selected)
                    .tooltip(tooltip(label, t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update_space(&id, None, None, Some(icon), cx)
                    }))
                    .child(
                        svg()
                            .path(icon_path(icon))
                            .size(px(t.size.icon))
                            .text_color(if selected {
                                t.focus(&space.color)
                            } else {
                                look.ink_2
                            }),
                    ),
            );
        }
        let body = div()
            .id("space-panel")
            .debug_selector(|| "space-panel".into())
            .role(Role::Dialog)
            .aria_label("Name, colour and icon of the space")
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(8.))
            .rounded(px(t.radius.overlay))
            .bg(t.color.overlay)
            .border_1()
            .border_color(look.line)
            .shadow(vec![BoxShadow {
                color: t.color.shadow.into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(px(t.font.row))
            // The scrim beneath does not close it, and the focus stays on a control.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(
                div()
                    .h(px(t.size.row_height))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(t.radius.small))
                    .border_1()
                    .border_color(look.line)
                    .text_color(look.ink)
                    .child(panel.name.clone()),
            )
            .child(colors)
            .child(icons);
        Some(
            div()
                .id("space-panel-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.close_space_panel(window, cx);
                }))
                .child(gpui::anchored().position(panel.at).child(body))
                .into_any_element(),
        )
    }
}
