//! Prompts a page causes at the top of the content card: camera and microphone, notifications
//! (#150), protected content (#89). They are not modal; the origin shown comes from CEF, never from page text. The
//! page chooses when one appears, so its buttons wait ([`PROMPT_INPUT_DELAY`]).

use super::*;

/// How long a page-triggered prompt must be on screen, unmoved, before its buttons take a
/// click, Enter or Space: the page chooses when the prompt appears, so it could time it under
/// a click the user aimed at the page (as Chromium's `InputEventActivationProtector`).
pub const PROMPT_INPUT_DELAY: Duration = Duration::from_millis(750);

/// How the user activated a control of a prompt ([`PROMPT_INPUT_DELAY`]).
#[derive(Clone, Copy)]
enum Activation {
    Click,
    /// Enter or Space on a focused button.
    Key,
    Escape,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Prompt {
    Devices(DeviceUse),
    /// The origin.
    Notifications(String),
    /// The origin.
    ProtectedContent(String),
}

/// The user answered "Play protected content on <origin>?" for `tab_id`
/// ([`Chrome::set_protected_content_prompts`]): `allow` is Allow, otherwise Not now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectedContentReply {
    pub tab_id: String,
    pub allow: bool,
}

impl EventEmitter<ProtectedContentReply> for Chrome {}

/// The user answered whether the page of `tab_id` may use the camera or the microphone
/// ([`Chrome::set_device_prompts`]). `remember`: also for the next visits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceReply {
    pub tab_id: String,
    pub allow: bool,
    pub remember: bool,
}

impl EventEmitter<DeviceReply> for Chrome {}

/// The user answered whether the page of `tab_id` may show notifications
/// ([`Chrome::set_notification_prompts`]). `allow` is `None` if they only closed the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotificationReply {
    pub tab_id: String,
    pub allow: Option<bool>,
}

impl EventEmitter<NotificationReply> for Chrome {}

pub(super) struct Prompts {
    /// By tab id.
    devices: HashMap<String, DeviceUse>,
    /// By tab id: the origin.
    notifications: HashMap<String, String>,
    /// By tab id: the origin.
    protected_content: HashMap<String, String>,
    allow: FocusHandle,
    refuse: FocusHandle,
    remember_box: FocusHandle,
    /// "Remember for this site" is ticked.
    remember: bool,
    /// The prompt on screen with its tab, and since when it is there unmoved.
    shown: Option<(String, Prompt, Instant)>,
    /// Where the prompt is drawn.
    bounds: Option<Bounds<Pixels>>,
    /// When one of the controls last took keyboard focus. Enter/Space count only if that
    /// happened after the prompt settled: GPUI focuses a button on mouse down, so an ignored
    /// early click would otherwise leave Allow focused for a later Space or Enter.
    focused: Option<Instant>,
}

impl Activation {
    /// GPUI also presses the focused button with Enter or Space, when the key comes up.
    fn of(click: &ClickEvent) -> Self {
        match click {
            ClickEvent::Keyboard(_) => Self::Key,
            _ => Self::Click,
        }
    }
}

impl Prompts {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Chrome>) -> (Self, [Subscription; 3]) {
        let [allow, refuse, remember_box] = [(); 3].map(|()| cx.focus_handle().tab_stop(true));
        let subscriptions = [&allow, &refuse, &remember_box].map(|handle| {
            cx.on_focus(handle, window, |this, _, _| {
                this.prompts.focused = Some(Instant::now());
            })
        });
        let prompts = Self {
            devices: HashMap::new(),
            notifications: HashMap::new(),
            protected_content: HashMap::new(),
            allow,
            refuse,
            remember_box,
            remember: false,
            shown: None,
            bounds: None,
            focused: None,
        };
        (prompts, subscriptions)
    }

    /// The tab's prompt, one at a time.
    fn of(&self, tab_id: &str) -> Option<Prompt> {
        let origin = |prompts: &HashMap<String, String>| prompts.get(tab_id).cloned();
        let devices = self.devices.get(tab_id).cloned().map(Prompt::Devices);
        devices
            .or_else(|| origin(&self.notifications).map(Prompt::Notifications))
            .or_else(|| origin(&self.protected_content).map(Prompt::ProtectedContent))
    }

    /// Every frame: the tab whose prompt can be seen. The input delay starts whenever another
    /// prompt comes on screen.
    pub(super) fn on_screen(&mut self, tab_id: Option<&str>) {
        let now = tab_id.and_then(|id| Some((id.to_owned(), self.of(id)?)));
        let before = self.shown.as_ref().map(|(tab, prompt, _)| (tab, prompt));
        if now.as_ref().map(|(tab, prompt)| (tab, prompt)) == before {
            return;
        }
        self.remember = false;
        self.shown = now.map(|(tab, prompt)| (tab, prompt, Instant::now()));
    }

    /// The input delay starts again: the prompt moved, or the user was elsewhere.
    pub(super) fn wait_again(&mut self) {
        if let Some((_, _, since)) = &mut self.shown {
            *since = Instant::now();
        }
    }

    /// The prompt was drawn here. Moved or resized, by a page that closed its half of a split view
    /// too, it could come under a pointer about to click: the input delay starts again.
    fn drawn_at(&mut self, bounds: Bounds<Pixels>) {
        if self.bounds.replace(bounds) != Some(bounds) {
            self.wait_again();
        }
    }

    /// Whether a control of the tab's prompt takes this: only once the prompt was on screen,
    /// unmoved, for [`PROMPT_INPUT_DELAY`]; for Enter/Space the control must also have taken
    /// focus after that. Escape counts at once.
    fn counts(&self, tab_id: &str, activation: Activation) -> bool {
        let settled_at = self
            .shown
            .as_ref()
            .filter(|(tab, prompt, _)| tab == tab_id && self.of(tab).as_ref() == Some(prompt))
            .map(|(_, _, since)| *since + PROMPT_INPUT_DELAY)
            .filter(|at| *at <= Instant::now());
        match activation {
            Activation::Escape => true,
            Activation::Click => settled_at.is_some(),
            Activation::Key => settled_at
                .zip(self.focused)
                .is_some_and(|(settled, focused)| focused >= settled),
        }
    }
}

impl Chrome {
    /// The open "Play protected content on <origin>?" prompts: tab id to the origin shown (#89).
    /// The active tab's prompt is drawn at the top of the content card; it does not block the
    /// page. Answered with a [`ProtectedContentReply`].
    pub fn set_protected_content_prompts(
        &mut self,
        prompts: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        if self.prompts.protected_content != prompts {
            self.prompts.protected_content = prompts;
            cx.notify();
        }
    }

    /// The pages that ask for the camera or the microphone, by tab id (#150), drawn like the
    /// prompt above. Answered with a [`DeviceReply`].
    pub fn set_device_prompts(
        &mut self,
        prompts: HashMap<String, DeviceUse>,
        cx: &mut Context<Self>,
    ) {
        if self.prompts.devices != prompts {
            self.prompts.devices = prompts;
            cx.notify();
        }
    }

    /// The pages that ask to show notifications (#150): tab id to the origin shown, drawn like the
    /// prompt above. Answered with a [`NotificationReply`].
    pub fn set_notification_prompts(
        &mut self,
        prompts: HashMap<String, String>,
        cx: &mut Context<Self>,
    ) {
        if self.prompts.notifications != prompts {
            self.prompts.notifications = prompts;
            cx.notify();
        }
    }

    /// The tabs whose page uses the camera or the microphone right now, in every space. Always
    /// visible: in the sidebar, or over the page in compact mode.
    pub fn set_devices_in_use(&mut self, tabs: Vec<(String, DeviceUse)>, cx: &mut Context<Self>) {
        if self.devices_in_use != tabs {
            self.devices_in_use = tabs;
            cx.notify();
        }
    }

    /// Whether the keyboard focus is on a control of a prompt that is not there any more (another
    /// tab, another page, an answer), or on such a row about a device in use: the page shown has to
    /// get it.
    pub fn is_focus_on_a_gone_prompt(&self, window: &Window) -> bool {
        let Prompts {
            allow,
            refuse,
            remember_box,
            shown,
            ..
        } = &self.prompts;
        let focused = [allow, refuse, remember_box]
            .iter()
            .any(|handle| handle.is_focused(window));
        let shown = shown.as_ref().map(|(tab, prompt, _)| (tab, prompt));
        let now = active_tab(&self.state).and_then(|t| Some((&t.id, self.prompts.of(&t.id)?)));
        let now = now.as_ref().map(|(tab, prompt)| (*tab, prompt));
        // `shown` is of the last frame; without one the settings covered the prompt.
        let gone_prompt = focused && (now.is_none() || (shown.is_some() && now != shown));
        let gone_row = self.handles.iter().any(|(key, handle)| {
            key.strip_prefix("in-use:")
                .is_some_and(|id| self.devices_in_use.iter().all(|(tab, _)| tab != id))
                && handle.is_focused(window)
        });
        gone_prompt || gone_row
    }

    fn answer_prompt(
        &mut self,
        tab_id: &str,
        allow: bool,
        activation: Activation,
        cx: &mut Context<Self>,
    ) {
        if !self.prompts.counts(tab_id, activation) {
            return;
        }
        let tab = tab_id.to_owned();
        let closed = matches!(activation, Activation::Escape);
        if self.prompts.devices.remove(tab_id).is_some() {
            cx.emit(DeviceReply {
                tab_id: tab,
                allow,
                // Escape closes the prompt: no decision for good.
                remember: self.prompts.remember && !closed,
            });
        } else if self.prompts.notifications.remove(tab_id).is_some() {
            cx.emit(NotificationReply {
                tab_id: tab,
                allow: (!closed).then_some(allow),
            });
        } else if self.prompts.protected_content.remove(tab_id).is_some() {
            cx.emit(ProtectedContentReply { tab_id: tab, allow });
        }
        cx.notify();
    }

    fn toggle_remember(&mut self, tab_id: &str, activation: Activation, cx: &mut Context<Self>) {
        if self.prompts.counts(tab_id, activation) {
            self.prompts.remember = !self.prompts.remember;
            cx.notify();
        }
    }

    /// The tab's prompt at the top of the card. Not modal: the page stays usable.
    pub(super) fn prompt_view(&self, tab_id: &str, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let prompt = self.prompts.of(tab_id)?;
        let t = &self.theme;
        let look = self.look();
        // Names of the controls: `[panel, title, refuse, allow]`.
        let (keys, title, text, refuse_label) = match &prompt {
            Prompt::Devices(DeviceUse { origin, devices }) => (
                ["devices", "devices-title", "devices-block", "devices-allow"],
                format!("Let {origin} use your {}?", devices.label()),
                "Your answer counts until you leave or reload the page, unless Suvo remembers it.",
                "Block",
            ),
            Prompt::Notifications(origin) => (
                [
                    "notifications",
                    "notifications-title",
                    "notifications-block",
                    "notifications-allow",
                ],
                format!("Let {origin} show notifications?"),
                "Your desktop shows them, also while you use another program. Suvo remembers your \
                 answer; you can remove it in the settings.",
                "Block",
            ),
            Prompt::ProtectedContent(origin) => (
                [
                    "protected-content",
                    "protected-content-title",
                    "protected-content-not-now",
                    "protected-content-allow",
                ],
                format!("Play protected content on {origin}?"),
                "The page wants DRM-protected video or audio. Allow downloads \
                 Google\u{2019}s Widevine module and keeps it and the list of revoked \
                 certificates up to date from Google\u{2019}s servers. It works after a \
                 restart; turn it off again in the command bar.",
                "Not now",
            ),
        };
        let button = |key: &'static str, label: &'static str, handle: &FocusHandle, allow: bool| {
            let id = tab_id.to_owned();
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
                .text_color(if allow { look.ink } else { look.ink_2 })
                .bg(if allow {
                    look.active
                } else {
                    gpui::transparent_black()
                })
                .hover(move |s| s.bg(look.hover).text_color(look.ink))
                .active(move |s| s.bg(look.active))
                .border(px(look.ring_width))
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(look.ring))
                .on_click(cx.listener(move |this, click, _, cx| {
                    this.answer_prompt(&id, allow, Activation::of(click), cx)
                }))
                .child(label)
        };
        let remember = matches!(prompt, Prompt::Devices(_)).then(|| self.remember_box(tab_id, cx));
        let id = tab_id.to_owned();
        let entity = cx.entity();
        let Prompts { allow, refuse, .. } = &self.prompts;
        let panel = div()
            .id(keys[0])
            .debug_selector(move || keys[0].into())
            .occlude()
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(t.size.command_bar_width * 0.75))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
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
            // Escape refuses. Enter and Space press the focused control when they come up.
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => this.answer_prompt(&id, false, Activation::Escape, cx),
                    "enter" | "space" => {}
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                canvas(
                    move |bounds, _, cx| entity.update(cx, |this, _| this.prompts.drawn_at(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                div()
                    .debug_selector(move || keys[1].into())
                    .text_size(px(t.font.input))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.ink)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(t.font.row))
                    .text_color(look.ink_2)
                    .child(text),
            )
            .children(remember)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(button(keys[2], refuse_label, refuse, false))
                    .child(button(keys[3], "Allow", allow, true)),
            );
        Some(
            div()
                .absolute()
                .top(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .px(px(16.))
                .child(panel)
                .into_any_element(),
        )
    }

    fn remember_box(&self, tab_id: &str, cx: &Context<Self>) -> impl IntoElement {
        const LABEL: &str = "Remember for this site";
        let t = &self.theme;
        let look = self.look();
        let checked = self.prompts.remember;
        let id = tab_id.to_owned();
        div()
            .id("devices-remember")
            .debug_selector(|| "devices-remember".into())
            .track_focus(&self.prompts.remember_box)
            .role(Role::CheckBox)
            .aria_toggled(checked.into())
            .aria_label(LABEL)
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
            .on_click(cx.listener(move |this, click, _, cx| {
                this.toggle_remember(&id, Activation::of(click), cx)
            }))
            .child(self.check_mark(checked))
            .child(LABEL)
    }

    /// "<origin> uses your camera" for every such tab; a click shows the tab.
    pub(super) fn devices_in_use_list(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme.clone();
        // Compact mode: over the page, not on the window ground.
        let look = if self.state.compact {
            self.look()
        } else {
            self.ground_look()
        };
        let tabs = self.devices_in_use.clone();
        let rows: Vec<_> = tabs
            .into_iter()
            .map(|(id, DeviceUse { origin, devices })| {
                let title = format!("{} in use", capitalized(devices.label()));
                let selector = format!("in-use-{id}");
                let handle = self.handle(format!("in-use:{id}"), cx);
                div()
                    .id(ElementId::Name(selector.clone().into()))
                    .debug_selector(move || selector.clone())
                    .track_focus(&handle)
                    .role(Role::Button)
                    .aria_label(format!(
                        "{origin} uses your {}. Show the tab",
                        devices.label()
                    ))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(t.size.sidebar_padding))
                    .py(px(4.))
                    .rounded(px(t.radius.row))
                    .hover(move |s| s.bg(look.hover))
                    .active(move |s| s.bg(look.active))
                    .border(px(look.ring_width))
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |s| s.border_color(look.ring))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let tab_id = id.clone();
                        this.send(Command::ActivateTab { tab_id }, cx)
                    }))
                    .child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(t.color.danger),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(t.font.caption))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(look.ink)
                                    .child(title),
                            )
                            // Wraps, never truncated: the end of an origin tells sites apart.
                            .child(
                                div()
                                    .text_size(px(t.font.small))
                                    .text_color(look.ink_2)
                                    .child(origin),
                            ),
                    )
            })
            .collect();
        div().flex().flex_col().children(rows)
    }

    /// The same in compact mode, where there is no sidebar: at the bottom right of the card.
    pub(super) fn devices_in_use_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self.devices_in_use.is_empty() {
            return None;
        }
        let list = self.devices_in_use_list(cx);
        let t = &self.theme;
        Some(
            div()
                .absolute()
                .bottom(px(8.))
                .right(px(8.))
                .max_w(px(t.size.sidebar_width))
                .occlude()
                .p(px(4.))
                .rounded(px(t.radius.overlay))
                .bg(t.color.overlay)
                .border_1()
                .border_color(self.look().line)
                .child(list),
        )
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}
