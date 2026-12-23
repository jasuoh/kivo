//! `WebView`: a GPUI view that draws one [`Page`]'s frames and forwards input to it.
//!
//! Input order (Trust): the chrome's keystroke interceptor sees every key first and stops the
//! reserved ones; the webview refuses them again ([`keys::is_reserved`]). Its key listeners sit
//! on its own node inside the content card, never on the window's outermost node with key
//! listeners (gpui 0.3 still calls that one after an interceptor stopped a key). Mouse and
//! wheel events reach the page only while its hitbox is hovered, so a chrome overlay that
//! occludes it (command bar, toast) keeps every event.

use std::ops::Range;
use std::sync::Arc;

use futures::StreamExt as _;
use gpui::{
    App, Bounds, Context, Corners, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hitbox, HitboxBehavior, IntoElement, KeyDownEvent, KeyUpEvent, LayoutId,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, Style, Subscription, Task, UTF16Selection, Window, div,
    prelude::*, px, relative, size,
};

use crate::keys;
use crate::page::{Event, Msg, Page, PaintedFrame};

/// Pixels per wheel "line" (GTK's tick size in cefclient).
const PIXELS_PER_LINE: f32 = 40.0;

/// One web page drawn into the window. Emits [`Event`]s; drop it (or call [`Page::close`]) to
/// destroy the CEF browser.
pub struct WebView {
    page: Page,
    focus: FocusHandle,
    image: Option<Arc<RenderImage>>,
    cursor: CursorStyle,
    /// UTF-16 length of the IME composition in progress.
    composing: Option<usize>,
    /// A button went down on the page: moves and the release follow it outside the view.
    captured: bool,
    hovered: bool,
    bounds: Bounds<Pixels>,
    _pump: Task<()>,
    _focus: [Subscription; 2],
}

impl EventEmitter<Event> for WebView {}

impl Focusable for WebView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        self.page.close();
    }
}

impl WebView {
    /// Creates a CEF browser for `url` (`http:`, `https:` or `about:blank`; anything else loads
    /// `about:blank`) that keeps cookies and site data in `storage` (`None`: the shared one,
    /// else a space's own; a UUID, it names a folder). It takes the view's size on the first
    /// paint.
    pub fn new(
        url: &str,
        storage: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let page = Page::create(url, storage, 800, 600, window.scale_factor());
        Self::from_page(page, window, cx)
    }

    /// Wraps an existing page, e.g. one adopted from an [`Event::Popup`] ([`crate::Popup::adopt`]).
    pub fn from_page(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pump = match page.take_receiver() {
            Some(mut rx) => cx.spawn_in(window, async move |this, cx| {
                while let Some(msg) = rx.next().await {
                    let alive = this.update_in(cx, |this, window, cx| this.on_msg(msg, window, cx));
                    if alive.is_err() {
                        break;
                    }
                }
            }),
            None => Task::ready(()),
        };
        let focus = cx.focus_handle().tab_stop(true);
        let subscriptions = [
            cx.on_focus(&focus, window, |this, _, _| this.page.set_focus(true)),
            cx.on_blur(&focus, window, |this, _, _| this.page.set_focus(false)),
        ];
        Self {
            page,
            focus,
            image: None,
            cursor: CursorStyle::Arrow,
            composing: None,
            captured: false,
            hovered: false,
            bounds: Bounds::default(),
            _pump: pump,
            _focus: subscriptions,
        }
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    fn on_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::Frame => {
                if let Some(frame) = self.page.take_frame() {
                    self.show(frame, window, cx);
                }
            }
            Msg::Cursor(style) => {
                self.cursor = style;
                cx.notify();
            }
            Msg::Event(event) => cx.emit(event),
        }
    }

    fn show(&mut self, frame: PaintedFrame, window: &mut Window, cx: &mut Context<Self>) {
        // CEF paints BGRA and GPUI's `RenderImage` is BGRA: no conversion.
        let Some(buffer) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra) else {
            return;
        };
        let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
            buffer
        )]));
        if let Some(old) = self.image.replace(new) {
            // Free the old atlas entry, otherwise every frame leaks GPU memory.
            cx.drop_image(old, Some(window));
        }
        cx.notify();
    }

    fn local(&self, position: Point<Pixels>) -> (i32, i32) {
        let p = position - self.bounds.origin;
        (f32::from(p.x) as i32, f32::from(p.y) as i32)
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if keys::is_reserved(k) {
            return;
        }
        if k.key == "escape" && self.page.is_fullscreen() {
            // Trust: Escape always leaves fullscreen, whatever the page does with keys.
            self.page.exit_fullscreen();
            cx.stop_propagation();
            return;
        }
        let modifiers = keys::cef_modifiers(&k.modifiers);
        if let Some(code) = keys::windows_key_code(&k.key) {
            self.page.key(code, true, modifiers);
        }
        if let Some(c) = keys::control_char(&k.key) {
            self.page.chars(&String::from_utf16_lossy(&[c]), modifiers);
        }
        // Printable text arrives through the input handler (`replace_text_in_range`), which GPUI
        // calls only while the key event keeps propagating; everything else stops here so the
        // chrome's Tab traversal does not take keys the page uses.
        let text_follows = k.key_char.is_some() && k.modifiers.is_subset_of(&Modifiers::shift());
        if !text_follows {
            cx.stop_propagation();
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if keys::is_reserved(k) {
            return;
        }
        if let Some(code) = keys::windows_key_code(&k.key) {
            self.page
                .key(code, false, keys::cef_modifiers(&k.modifiers));
        }
        cx.stop_propagation();
    }

    fn mouse_flags(modifiers: &Modifiers, button: Option<MouseButton>) -> u32 {
        keys::cef_modifiers(modifiers)
            | match button {
                Some(MouseButton::Left) => keys::LEFT_MOUSE,
                Some(MouseButton::Middle) => keys::MIDDLE_MOUSE,
                Some(MouseButton::Right) => keys::RIGHT_MOUSE,
                _ => 0,
            }
    }
}

fn cef_button(button: MouseButton) -> Option<cef::MouseButtonType> {
    match button {
        MouseButton::Left => Some(cef::MouseButtonType::LEFT),
        MouseButton::Middle => Some(cef::MouseButtonType::MIDDLE),
        MouseButton::Right => Some(cef::MouseButtonType::RIGHT),
        MouseButton::Navigate(_) => None,
    }
}

impl Render for WebView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("webview")
            .key_context("WebView")
            .track_focus(&self.focus)
            .size_full()
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .child(PageElement { view: cx.entity() })
    }
}

impl EntityInputHandler for WebView {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composing.unwrap_or(0);
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composing.map(|len| 0..len)
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        if self.composing.take().is_some() {
            self.page.ime_finish();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if self.composing.take().is_some() {
            self.page.ime_commit(text);
            return;
        }
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.page.chars(&text, 0);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let len = text.encode_utf16().count();
        if len == 0 {
            if self.composing.take().is_some() {
                self.page.ime_cancel();
            }
            return;
        }
        self.page
            .ime_set_composition(text, selected.unwrap_or(len..len));
        self.composing = Some(len);
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // The IME window opens at the view's top-left until CEF's composition bounds are wired.
        Some(Bounds::new(element_bounds.origin, size(px(1.), px(20.))))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// Paints the frame, tells CEF the view size and forwards mouse and wheel events.
struct PageElement {
    view: Entity<WebView>,
}

impl Element for PageElement {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let scale = window.scale_factor();
        self.view.update(cx, |view, _| {
            view.bounds = bounds;
            view.page.resize(
                f32::from(bounds.size.width).round() as i32,
                f32::from(bounds.size.height).round() as i32,
                scale,
            );
        });
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = self.view.read(cx);
        let (image, cursor, focus) = (view.image.clone(), view.cursor, view.focus.clone());
        if let Some(image) = image {
            let device = image.size(0);
            let scale = window.scale_factor();
            let image_bounds = Bounds::new(
                bounds.origin,
                size(
                    px(device.width.0 as f32 / scale),
                    px(device.height.0 as f32 / scale),
                ),
            );
            // The frame never paints outside the view, even mid-resize.
            let _ = window.paint_image(bounds, image_bounds, Corners::default(), image, 0, false);
        }
        window.set_cursor_style(cursor, hitbox);
        if focus.is_focused(window) {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.view.clone()),
                cx,
            );
        }

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let over = hb.is_hovered(window);
            entity.update(cx, |this, _| {
                if !(over || this.captured || this.hovered) {
                    return;
                }
                let (x, y) = this.local(e.position);
                let flags = WebView::mouse_flags(&e.modifiers, e.pressed_button);
                let leave = !over && !this.captured;
                this.page.mouse_move(x, y, flags, leave);
                this.hovered = over;
            });
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hb.is_hovered(window) {
                return;
            }
            let Some(button) = cef_button(e.button) else {
                return;
            };
            let focus = entity.read(cx).focus.clone();
            window.focus(&focus, cx);
            entity.update(cx, |this, _| {
                // Focus CEF before the click arrives (the focus subscription runs later): a page
                // that is not focused yet refuses what the click asks for (e.g. fullscreen).
                this.page.set_focus(true);
                let (x, y) = this.local(e.position);
                this.captured = true;
                let flags = WebView::mouse_flags(&e.modifiers, Some(e.button));
                this.page
                    .mouse_click(x, y, button, false, e.click_count as i32, flags);
            });
            cx.stop_propagation();
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let over = hb.is_hovered(window);
            let Some(button) = cef_button(e.button) else {
                return;
            };
            entity.update(cx, |this, _| {
                if !(over || this.captured) {
                    return;
                }
                this.captured = false;
                let (x, y) = this.local(e.position);
                let flags = keys::cef_modifiers(&e.modifiers);
                this.page
                    .mouse_click(x, y, button, true, e.click_count as i32, flags);
            });
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hb.is_hovered(window) {
                return;
            }
            let (dx, dy) = match e.delta {
                ScrollDelta::Lines(p) => (p.x * PIXELS_PER_LINE, p.y * PIXELS_PER_LINE),
                ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            };
            entity.update(cx, |this, _| {
                let (x, y) = this.local(e.position);
                let flags = keys::cef_modifiers(&e.modifiers);
                this.page.wheel(x, y, dx as i32, dy as i32, flags);
            });
            cx.stop_propagation();
        });
    }
}
