//! `WebView`: a GPUI view that draws one [`Page`]'s frames and forwards input to it.
//!
//! Input order (Trust): the chrome's keystroke interceptor sees every key first and stops the
//! reserved ones; the webview refuses them again ([`keys::is_reserved`]). Its key listeners sit
//! on its own node inside the content card, never on the window's outermost node with key
//! listeners (gpui 0.3 still calls that one after an interceptor stopped a key). Mouse and
//! wheel events reach the page only while the mouse is over its hitbox, so a chrome overlay that
//! occludes it (command bar, toast) keeps every event.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui::{
    App, Bounds, Context, Corners, CursorStyle, DispatchPhase, DragMoveEvent, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, GlobalElementId, Hitbox, HitboxBehavior, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, LayoutId, Modifiers, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent, Style,
    Subscription, Task, UTF16Selection, Window, div, point, prelude::*, px, relative, size,
};

use crate::ask::{Answer, Question, Target};
use crate::hints::{Hinting, Hints, Typed};
use crate::keys;
use crate::page::{Event, Msg, Page, PaintedFrame};
use crate::policy::{self, DropRefused};
use crate::reader::{Article, ReaderColors};
use crate::vim::{Step, Vim, VimAction, VimMode, types_text, without_hints};

/// Pixels per wheel "line" (GTK's tick size in cefclient).
const PIXELS_PER_LINE: f32 = 40.0;
/// How far `j` scrolls, in logical pixels (Vimium's distance).
const VIM_SCROLL: i32 = 60;
/// How long a key waits for the page to say whether a text field has the focus.
const VIM_ANSWER: Duration = Duration::from_millis(150);
/// How long a page may take to say where its links are; nothing else waits for that.
const HINTS_ANSWER: Duration = Duration::from_secs(1);
/// How long a page may take to give its article.
const ARTICLE_ANSWER: Duration = Duration::from_secs(5);
/// After a load or a new address: a page may still write its text.
const READABLE_AFTER: Duration = Duration::from_millis(500);

struct FileDrag {
    paths: ExternalPaths,
    /// What the page gets: all of them or nothing.
    files: Result<Vec<String>, DropRefused>,
    /// The page knows about the drag.
    entered: bool,
}

/// CEF paints BGRA and GPUI's `RenderImage` is BGRA: no conversion.
fn render_image(frame: PaintedFrame) -> Option<Arc<RenderImage>> {
    let buffer = image::RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    let frames = smallvec::smallvec![image::Frame::new(buffer)];
    Some(Arc::new(RenderImage::new(frames)))
}

/// The view shows another image instead of `old`: frees its atlas entry, otherwise every frame leaks
/// GPU memory.
fn replaced(old: Option<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<WebView>) {
    if let Some(old) = old {
        cx.drop_image(old, Some(window));
        cx.notify();
    }
}

/// Paints `image` at `origin`, only inside `bounds`: also mid-resize.
fn paint_frame(
    image: Arc<RenderImage>,
    origin: Point<Pixels>,
    bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    window: &mut Window,
) {
    let device = image.size(0);
    let scale = window.scale_factor();
    let size = size(
        px(device.width.0 as f32 / scale),
        px(device.height.0 as f32 / scale),
    );
    let _ = window.paint_image(bounds, Bounds::new(origin, size), corners, image, 0, false);
}

/// One web page drawn into the window. Emits [`Event`]s; drop it (or call [`Page::close`]) to
/// destroy the CEF browser.
pub struct WebView {
    page: Page,
    focus: FocusHandle,
    image: Option<Arc<RenderImage>>,
    /// The open `<select>` or other widget that CEF draws outside the page.
    popup: Option<Arc<RenderImage>>,
    /// Where it is, in logical pixels of the view.
    popup_origin: Point<Pixels>,
    cursor: CursorStyle,
    /// UTF-16 length of the IME composition in progress.
    composing: Option<usize>,
    /// The buttons that went down on the page: moves and the release follow it outside the view.
    /// It gets no other release.
    pressed: Vec<MouseButton>,
    /// The left button went down in the window, on the page or not: files dragged from another
    /// program had theirs go down there.
    left_down: bool,
    hovered: bool,
    /// Files dragged over the window from another program.
    file_drag: Option<FileDrag>,
    bounds: Bounds<Pixels>,
    /// The radius of the bottom corners ([`WebView::set_bottom_radius`]).
    bottom_radius: Pixels,
    /// Vim mode, while it is on.
    vim: Option<Vim>,
    /// Keys (as CEF knows them) that the page saw go down: it sees only these come up.
    keys_down: HashSet<i32>,
    /// The page's context menu is open: no text reaches the page.
    menu_open: bool,
    /// The page's renderer died: no page answers to a key until the next document.
    crashed: bool,
    vim_quiet: Task<()>,
    /// Link hints, from `f` to the click.
    hinting: Option<Hinting>,
    /// The last question about hints.
    hint_question: u64,
    /// The last question for the article or whether there is one; a new document voids it.
    article_question: u64,
    /// [`WebView::read_article`] waits for the answer.
    reading: bool,
    article_task: Task<()>,
    readable_task: Task<()>,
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

    /// The article of a page as a page of its own, without scripts and requests; `None` if it is too
    /// long. `site` is the host it is from. The user's clicks on links are [`Event::Followed`].
    pub fn reader(
        article: &Article,
        site: &str,
        colors: &ReaderColors,
        storage: Option<&str>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let url = article.url(site, colors)?;
        let page = Page::create_reader(url, storage, 800, 600, window.scale_factor());
        Some(cx.new(|cx| Self::from_page(page, window, cx)))
    }

    /// Asks the page for its text; one [`Event::Article`] follows, unless a new document comes first.
    pub fn read_article(&mut self, cx: &mut Context<Self>) {
        self.article_question += 1;
        self.reading = true;
        self.page.ask(self.article_question, Question::Article);
        self.article_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ARTICLE_ANSWER).await;
            this.update(cx, |this, cx| this.article_read(None, cx)).ok();
        });
    }

    fn article_read(&mut self, article: Option<Article>, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.reading) {
            cx.emit(Event::Article(article.map(Arc::new)));
        }
    }

    /// Asks soon whether the page looks like an article; [`Event::Readable`] follows.
    fn look_for_article(&mut self, cx: &mut Context<Self>) {
        if self.page.is_reader() {
            return;
        }
        self.readable_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(READABLE_AFTER).await;
            this.update(cx, |this, _| this.page.ask(this.article_question, Question::Readable))
                .ok();
        });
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
            cx.on_blur(&focus, window, |this, _, cx| {
                this.keys_down.clear();
                this.page.set_focus(false);
                this.close_hints(cx);
            }),
        ];
        Self {
            page,
            focus,
            image: None,
            popup: None,
            popup_origin: Point::default(),
            cursor: CursorStyle::Arrow,
            composing: None,
            pressed: Vec::new(),
            left_down: false,
            hovered: false,
            file_drag: None,
            bounds: Bounds::default(),
            bottom_radius: px(0.),
            vim: None,
            keys_down: HashSet::new(),
            menu_open: false,
            crashed: false,
            vim_quiet: Task::ready(()),
            hinting: None,
            hint_question: 0,
            article_question: 0,
            reading: false,
            article_task: Task::ready(()),
            readable_task: Task::ready(()),
            _pump: pump,
            _focus: subscriptions,
        }
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Rounds the page's bottom corners: it ends where the card around it does.
    pub fn set_bottom_radius(&mut self, radius: Pixels) {
        self.bottom_radius = radius;
    }

    fn on_msg(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::Frame => {
                let painted = self.page.take_painted();
                if let Some(image) = painted.page.and_then(render_image) {
                    replaced(self.image.replace(image), window, cx);
                    cx.notify();
                }
                if painted.popup_origin.is_none() || painted.popup.is_some() {
                    let new = painted.popup.and_then(render_image);
                    replaced(std::mem::replace(&mut self.popup, new), window, cx);
                }
                if let Some((x, y)) = painted.popup_origin {
                    self.popup_origin = point(px(x as f32), px(y as f32));
                    cx.notify();
                }
            }
            Msg::Cursor(style) => {
                self.cursor = style;
                cx.notify();
            }
            Msg::Event(event) => {
                let loaded = matches!(event, Event::LoadingChanged { loading: false, .. });
                self.crashed |= matches!(event, Event::Crashed);
                if loaded || matches!(event, Event::AddressChanged(_)) {
                    self.look_for_article(cx);
                }
                cx.emit(event);
                if loaded {
                    self.vim(cx, Vim::loaded);
                }
            }
            Msg::NewDocument => {
                self.crashed = false;
                self.article_question += 1;
                self.reading = false;
                cx.emit(Event::Readable(false));
                self.lose_hints(cx);
                self.vim(cx, |vim| vim.new_document(Instant::now()))
            }
            Msg::NoAnswer => self.page.answered(),
            Msg::Answer { id, answer } => {
                self.page.answered();
                match answer {
                    Answer::Focus { editing } => {
                        let focused = self.focus.is_focused(window);
                        self.vim(cx, |vim| match vim.answer(id, editing) {
                            steps if focused => steps,
                            steps => without_hints(steps),
                        })
                    }
                    Answer::Left => {}
                    Answer::Hints(targets) => self.hints_found(id, targets, cx),
                    Answer::Where(target) => self.hint_click(id, target, cx),
                    Answer::Readable(yes) if id == self.article_question => {
                        cx.emit(Event::Readable(yes))
                    }
                    Answer::Article(article) if id == self.article_question => {
                        self.article_read(article, cx)
                    }
                    Answer::Readable(_) | Answer::Article(_) => {}
                }
            }
        }
    }

    /// Tells the page's context menu open or closed. While it is open the chrome takes the keys; text
    /// of an input method comes without one and is dropped here.
    pub fn set_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.menu_open = open;
        if open {
            // A label chosen just before must not click under the menu.
            self.close_hints(cx);
            if self.composing.take().is_some() {
                self.page.ime_finish();
            }
        }
    }

    /// Turns Vim mode on or off for this page. The page starts in normal mode.
    pub fn set_vim(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.vim.is_some() == on {
            return;
        }
        self.vim = on.then(Vim::default);
        if !on {
            self.close_hints(cx);
            self.page.stop_asking();
        }
        cx.emit(Event::VimMode(VimMode::Normal));
        self.vim(cx, Vim::loaded);
    }

    /// Tells Vim mode, if it is on, what happened and does what follows from it.
    fn vim(&mut self, cx: &mut Context<Self>, happened: impl FnOnce(&mut Vim) -> Vec<Step>) {
        if let Some(vim) = &mut self.vim {
            let steps = happened(vim);
            self.vim_steps(steps, cx);
        }
    }

    fn vim_steps(&mut self, steps: Vec<Step>, cx: &mut Context<Self>) {
        for step in steps {
            match step {
                Step::Ask(id) => {
                    self.page.ask(id, Question::Focus);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(VIM_ANSWER).await;
                        this.update(cx, |this, cx| this.vim(cx, |vim| vim.timeout(id)))
                            .ok();
                    })
                    .detach();
                }
                Step::ToPage(key) => {
                    // `n` searches without the find bar: Escape removes the highlights.
                    if key.key == "escape" {
                        self.page.stop_finding();
                        cx.emit(Event::FindReset);
                    }
                    self.press(&key)
                }
                Step::LeaveField => self.page.ask(0, Question::LeaveField),
                Step::Do(action) => self.vim_do(action, cx),
                Step::ToHints(key) => {
                    if !self.hint_key(&key, cx) {
                        self.vim(cx, |vim| vim.key(key, Instant::now()));
                    }
                }
                Step::Mode(mode) => cx.emit(Event::VimMode(mode)),
            }
        }
        if let Some(after) = self.vim.as_ref().and_then(Vim::ends_after) {
            self.vim_quiet = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(after).await;
                this.update(cx, |this, cx| this.vim(cx, |vim| vim.quiet(Instant::now())))
                    .ok();
            });
        }
    }

    /// Scrolls; everything else is the browser's.
    fn vim_do(&mut self, action: VimAction, cx: &mut Context<Self>) {
        let (width, height) = self.page.view_size();
        // At the middle of the view, so that a page with one scrolling box in it scrolls too.
        let scroll = |x, y| self.page.wheel(width / 2, height / 2, x, y, 0);
        match action {
            VimAction::Scroll { x, y } => {
                scroll(-i32::from(x) * VIM_SCROLL, -i32::from(y) * VIM_SCROLL)
            }
            VimAction::HalfPage(down) => scroll(0, -i32::from(down) * height / 2),
            VimAction::Top => self.press(&named("home")),
            VimAction::Bottom => self.press(&named("end")),
            VimAction::Hints { new_tab } => {
                self.close_hints(cx);
                self.hinting = Some(Hinting::new(new_tab));
                self.ask_for_hints(Question::Hints, cx);
            }
            action => cx.emit(Event::Vim(action)),
        }
    }

    fn ask_for_hints(&mut self, question: Question, cx: &mut Context<Self>) {
        self.hint_question += 1;
        let id = self.hint_question;
        self.page.ask(id, question);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HINTS_ANSWER).await;
            this.update(cx, |this, cx| {
                let waits = this.hinting.as_ref().is_some_and(Hinting::is_asking);
                if waits && this.hint_question == id {
                    this.lose_hints(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The page said what can be clicked: shows the labels. Keys typed since `f` belong to them.
    fn hints_found(&mut self, id: u64, targets: Vec<Target>, cx: &mut Context<Self>) {
        let current = self.hint_question == id;
        let Some(hinting) = self.hinting.as_mut().filter(|_| current) else {
            return;
        };
        if targets.is_empty() {
            self.lose_hints(cx);
            return;
        }
        let typed = hinting.show(Hints::new(targets));
        cx.emit(Event::Hints(hinting.shown()));
        for key in typed {
            self.hint_key(&key, cx);
        }
    }

    /// A key while there are hints. Returns whether it was one for them.
    fn hint_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(hinting) = &mut self.hinting else {
            return false;
        };
        match hinting.key(key) {
            Typed::Nothing => {}
            Typed::Changed => cx.emit(Event::Hints(hinting.shown())),
            Typed::Close => self.close_hints(cx),
            Typed::CloseAndGoOn => {
                self.lose_hints(cx);
                return false;
            }
            Typed::Click(number) => {
                cx.emit(Event::Hints(Vec::new()));
                // The page may have moved it, or put something else there.
                self.ask_for_hints(Question::Where(number), cx);
            }
        }
        true
    }

    /// The page said where the chosen target is now: an ordinary click there. Without a target
    /// nothing is clicked, and what was typed after the label is dropped with it.
    fn hint_click(&mut self, id: u64, target: Option<Target>, cx: &mut Context<Self>) {
        if self.hint_question != id {
            return;
        }
        let Some(Target { x, y, link, .. }) = target else {
            self.lose_hints(cx);
            return;
        };
        let Some(hinting) = self.hinting.take() else {
            return;
        };
        let modifiers = Modifiers {
            control: hinting.new_tab && link && !cfg!(target_os = "macos"),
            platform: hinting.new_tab && link && cfg!(target_os = "macos"),
            ..Default::default()
        };
        let down = Self::mouse_flags(&modifiers, Some(MouseButton::Left));
        let up = Self::mouse_flags(&modifiers, None);
        let left = cef::MouseButtonType::LEFT;
        self.page.mouse_move(x, y, up, false);
        self.page.mouse_click(x, y, left, false, 1, down);
        self.page.mouse_click(x, y, left, true, 1, up);
        self.vim(cx, Vim::clicked);
        // Typed after the label: for the field it opened.
        for key in hinting.into_waiting() {
            self.vim(cx, |vim| vim.key(key, Instant::now()));
        }
    }

    /// Closes the hints without the user asking for it. Text typed for a field is dropped, and the
    /// rest of it goes to the page.
    fn lose_hints(&mut self, cx: &mut Context<Self>) {
        let typed = self.hinting.as_ref().is_some_and(Hinting::is_typed_into);
        self.close_hints(cx);
        if typed {
            self.vim(cx, |vim| vim.lost_click(Instant::now()));
        }
    }

    fn close_hints(&mut self, cx: &mut Context<Self>) {
        if self.hinting.take().is_some() {
            cx.emit(Event::Hints(Vec::new()));
        }
    }

    /// A whole key press for the page: down, its text, up.
    fn press(&self, key: &Keystroke) {
        let modifiers = keys::cef_modifiers(&key.modifiers);
        self.page_key_down(key);
        if let Some(text) = key.key_char.as_deref().filter(|_| types_text(key)) {
            self.type_text(text);
        }
        if let Some(code) = keys::windows_key_code(&key.key) {
            self.page.key(code, false, modifiers);
        }
    }

    fn page_key_down(&self, key: &Keystroke) {
        let modifiers = keys::cef_modifiers(&key.modifiers);
        if let Some(code) = keys::windows_key_code(&key.key) {
            self.page.key(code, true, modifiers);
        }
        if let Some(c) = keys::control_char(&key.key) {
            self.page.chars(&String::from_utf16_lossy(&[c]), modifiers);
        }
    }

    fn type_text(&self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        self.page.chars(&text, 0);
    }

    /// Frees the image of a hidden page: CEF's copy, ours and the texture. Until CEF has painted
    /// again after the page is shown, its ground is empty.
    pub fn release_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page.release_frame();
        replaced(self.image.take(), window, cx);
        replaced(self.popup.take(), window, cx);
    }

    /// Where a place in the page (logical pixels of the view) is in the window.
    pub fn window_position(&self, x: i32, y: i32) -> Point<Pixels> {
        self.bounds.origin + point(px(x as f32), px(y as f32))
    }

    fn local(&self, position: Point<Pixels>) -> (i32, i32) {
        let p = position - self.bounds.origin;
        (f32::from(p.x) as i32, f32::from(p.y) as i32)
    }

    /// Files from another program move over the window.
    fn files_moved(
        &mut self,
        event: &DragMoveEvent<ExternalPaths>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI's moves for a file drag have the left button down. Without it, or if it went down in
        // this window, the drag is over: the other program sent its list after the drop, and GPUI
        // 0.3 took that for a new drag.
        if event.event.pressed_button.is_none() || self.left_down {
            self.end_file_drag();
            cx.stop_active_drag(window);
            return;
        }
        let paths = event.drag(cx);
        if self.file_drag.as_ref().is_some_and(|d| d.paths == *paths) {
            return;
        }
        let paths = paths.clone();
        self.end_file_drag();
        // Text or links from another program.
        if paths.paths().is_empty() {
            return;
        }
        self.file_drag = Some(FileDrag {
            files: policy::dropped_files(paths.paths()),
            paths,
            entered: false,
        });
    }

    /// The pointer of a file drag is at `position`, on the page (`over`) or not.
    fn drag_files(&mut self, position: Point<Pixels>, over: bool) {
        let (x, y) = self.local(position);
        let Some(FileDrag {
            files: Ok(files),
            entered,
            ..
        }) = &mut self.file_drag
        else {
            return;
        };
        match (over, *entered) {
            (true, false) => self.page.files_enter(files, x, y),
            (true, true) => self.page.files_over(x, y),
            (false, true) => self.page.files_leave(),
            (false, false) => {}
        }
        *entered = over;
    }

    /// The user let go of the files on the page.
    fn files_dropped(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.drag_files(position, true);
        let Some(drag) = self.file_drag.take() else {
            return;
        };
        match drag.files {
            Ok(_) => {
                let (x, y) = self.local(position);
                self.page.files_drop(x, y);
            }
            Err(refused) => cx.emit(Event::DropRefused(refused)),
        }
    }

    /// A button came up while the page was hidden. Left in `pressed`, it would make the next drop
    /// look like its release. With a drag going on (`dragging`) this can be the end of a file drag,
    /// which is no release of a button the page saw go down.
    pub fn released_while_hidden(&mut self, button: MouseButton, dragging: bool) {
        self.pressed.retain(|b| dragging || *b != button);
        self.left_down &= button != MouseButton::Left;
    }

    /// The file drag is over for this page, without a drop: it ended elsewhere, or the page is
    /// hidden now.
    pub fn end_file_drag(&mut self) {
        if self.file_drag.take().is_some_and(|drag| drag.entered) {
            self.page.files_leave();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if keys::is_reserved(k) {
            return;
        }
        // Also a key that the page does not get (Vim mode, leaving fullscreen).
        self.page.note_input(false);
        if k.key == "escape" && self.page.is_fullscreen() {
            // Trust: Escape always leaves fullscreen, whatever the page does with keys.
            self.page.exit_fullscreen();
            cx.stop_propagation();
            return;
        }
        if self.hint_key(k, cx) {
            cx.stop_propagation();
            return;
        }
        // CEF hands a key back only after a page had it.
        if self.crashed
            && let Some(shortcut) = keys::windows_key_code(&k.key)
                .and_then(|code| keys::page_shortcut(code, keys::cef_modifiers(&k.modifiers)))
        {
            cx.emit(Event::Shortcut(shortcut));
            cx.stop_propagation();
            return;
        }
        // A key of an input method's composition is part of a text.
        if self.composing.is_none()
            && let Some(vim) = &mut self.vim
        {
            let steps = vim.key(k.clone(), Instant::now());
            let as_usual = matches!(steps.as_slice(), [Step::ToPage(_)]);
            if !as_usual {
                self.vim_steps(steps, cx);
                // Its text is not typed either.
                cx.stop_propagation();
                return;
            }
            // Restarts the wait for the end of typing.
            self.vim_steps(Vec::new(), cx);
        }
        self.keys_down.extend(keys::windows_key_code(&k.key));
        self.page_key_down(k);
        // Printable text arrives through the input handler (`replace_text_in_range`), which GPUI
        // calls only while the key event keeps propagating; everything else stops here so the
        // chrome's Tab traversal does not take keys the page uses.
        if !types_text(k) {
            cx.stop_propagation();
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if keys::is_reserved(k) {
            return;
        }
        // A key whose name changed in between (Shift let go first, on some layouts) stays down for
        // the page until it is pressed again or the page loses the focus.
        if let Some(code) = keys::windows_key_code(&k.key)
            && self.keys_down.remove(&code)
        {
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

/// A key without modifiers or text.
fn named(key: &str) -> Keystroke {
    Keystroke {
        key: key.into(),
        ..Default::default()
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
            .on_drag_move(cx.listener(Self::files_moved))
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
        cx: &mut Context<Self>,
    ) {
        if self.menu_open {
            return;
        }
        if !text.is_empty() {
            self.page.note_input(false);
        }
        self.lose_hints(cx);
        self.vim(cx, |vim| vim.text(Instant::now()));
        if self.composing.take().is_some() {
            self.page.ime_commit(text);
            return;
        }
        self.type_text(text);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu_open {
            return;
        }
        if !text.is_empty() {
            self.page.note_input(false);
        }
        self.lose_hints(cx);
        self.vim(cx, |vim| vim.text(Instant::now()));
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
        if !cx.has_active_drag() {
            self.view.update(cx, |this, _| this.end_file_drag());
        }
        let view = self.view.read(cx);
        let (image, popup) = (view.image.clone(), view.popup.clone());
        let popup_origin = view.popup_origin;
        let (cursor, focus) = (view.cursor, view.focus.clone());
        let corners = Corners {
            bottom_left: view.bottom_radius,
            bottom_right: view.bottom_radius,
            ..Default::default()
        };
        if let Some(image) = image {
            paint_frame(image, bounds.origin, bounds, corners, window);
        }
        if let Some(popup) = popup {
            let origin = bounds.origin + popup_origin;
            paint_frame(popup, origin, bounds, Corners::default(), window);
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
            // The window manager can take the release, as when it moves the window.
            if phase == DispatchPhase::Capture && e.pressed_button.is_none() {
                entity.update(cx, |this, _| this.left_down = false);
            }
            if phase != DispatchPhase::Bubble {
                return;
            }
            let over = hb.is_hovered(window);
            let dragging = cx.has_active_drag();
            entity.update(cx, |this, _| {
                if dragging && this.file_drag.is_some() {
                    // `is_hovered` is false after a key press, and a file drag does not change that.
                    return this.drag_files(e.position, hb.is_hovered_at(e.position, window));
                }
                if e.pressed_button.is_none() {
                    // Whatever took the release, no button is down any more.
                    this.pressed.clear();
                }
                let captured = !this.pressed.is_empty();
                if !(over || captured || this.hovered) {
                    return;
                }
                let (x, y) = this.local(e.position);
                // Not a button that went down elsewhere, such as in the program files come from.
                let button = e.pressed_button.filter(|b| this.pressed.contains(b));
                let flags = WebView::mouse_flags(&e.modifiers, button);
                let leave = !over && !captured;
                this.page.mouse_move(x, y, flags, leave);
                this.hovered = over;
            });
        });

        // The pointer left the window without a move outside the page.
        let entity = self.view.clone();
        window.on_mouse_event(move |e: &MouseExitEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            entity.update(cx, |this, _| {
                if this.hovered && this.pressed.is_empty() {
                    let (x, y) = this.local(e.position);
                    let flags = WebView::mouse_flags(&e.modifiers, None);
                    this.page.mouse_move(x, y, flags, true);
                    this.hovered = false;
                }
            });
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            // No drag goes on when the left button goes down, and none of files with any button:
            // the other program holds the pointer (see `files_moved`).
            if phase == DispatchPhase::Capture
                && (e.button == MouseButton::Left || entity.read(cx).file_drag.is_some())
            {
                cx.stop_active_drag(window);
            }
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                entity.update(cx, |this, _| this.left_down = true);
            }
            if phase != DispatchPhase::Bubble || !hb.is_hovered(window) {
                return;
            }
            let Some(button) = cef_button(e.button) else {
                return;
            };
            let focus = entity.read(cx).focus.clone();
            window.focus(&focus, cx);
            entity.update(cx, |this, cx| {
                this.close_hints(cx);
                // Focus CEF before the click arrives (the focus subscription runs later): a page
                // that is not focused yet refuses what the click asks for (e.g. fullscreen).
                this.page.set_focus(true);
                let (x, y) = this.local(e.position);
                if !this.pressed.contains(&e.button) {
                    this.pressed.push(e.button);
                }
                let flags = WebView::mouse_flags(&e.modifiers, Some(e.button));
                this.page
                    .mouse_click(x, y, button, false, e.click_count as i32, flags);
            });
            cx.stop_propagation();
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                entity.update(cx, |this, _| this.left_down = false);
            }
            if phase != DispatchPhase::Bubble {
                return;
            }
            // Not GPUI's `on_drop`: it misses drops after a key press, like `is_hovered`.
            // A release of a button pressed in the page is no drop (see `files_moved`).
            let view = entity.read(cx);
            if cx.has_active_drag()
                && view.file_drag.is_some()
                && view.pressed.is_empty()
                && e.button == MouseButton::Left
                && hb.is_hovered_at(e.position, window)
            {
                entity.update(cx, |this, cx| this.files_dropped(e.position, cx));
                cx.stop_active_drag(window);
                cx.stop_propagation();
                return;
            }
            let Some(button) = cef_button(e.button) else {
                return;
            };
            entity.update(cx, |this, cx| {
                let Some(i) = this.pressed.iter().position(|b| *b == e.button) else {
                    return;
                };
                this.pressed.remove(i);
                let (x, y) = this.local(e.position);
                let flags = keys::cef_modifiers(&e.modifiers);
                this.page
                    .mouse_click(x, y, button, true, e.click_count as i32, flags);
                this.vim(cx, Vim::clicked);
            });
        });

        let entity = self.view.clone();
        let hb = hitbox.clone();
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            // `is_hovered` is false after a key press until the mouse moves.
            if phase != DispatchPhase::Bubble || !hb.should_handle_scroll(window) {
                return;
            }
            let (dx, dy) = match e.delta {
                ScrollDelta::Lines(p) => (p.x * PIXELS_PER_LINE, p.y * PIXELS_PER_LINE),
                ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            };
            entity.update(cx, |this, cx| {
                this.lose_hints(cx);
                let (x, y) = this.local(e.position);
                let flags = keys::cef_modifiers(&e.modifiers);
                this.page.wheel(x, y, dx as i32, dy as i32, flags);
            });
            cx.stop_propagation();
        });
    }
}
