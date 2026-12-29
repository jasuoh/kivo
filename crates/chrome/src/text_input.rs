//! A single-line text input with IME support.
//!
//! Adapted from GPUI's `examples/input.rs` (Apache-2.0, Zed Industries), trimmed to one line
//! and themed by the caller. Modified: own colours, a change event, no character palette.
//!
//! Accessibility (GPUI's AccessKit tree, published on Linux over AT-SPI for X11 and Wayland):
//! the field is a `TextInput` node with the name its owner gives ([`TextInput::labelled`]), its
//! value, placeholder, shortcut, keyboard focus, and the text as one `TextRun` child carrying
//! the caret and selection. Not exposed yet: character bounds (a magnifier cannot follow the
//! caret), IME composition, and the AccessKit actions that let assistive technology move the
//! caret or edit the text (`SetTextSelection`, `ReplaceSelectedText`, `SetValue`).

use std::ops::Range;

use gpui::{
    A11ySubtreeBuilder, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, accesskit, actions, div, fill, point, prelude::*, px,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
    ]
);

/// Key bindings of the input; call once at startup.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("TextInput");
    macro_rules! primary {
        ($key:literal) => {
            if cfg!(target_os = "macos") {
                concat!("cmd-", $key)
            } else {
                concat!("ctrl-", $key)
            }
        };
    }
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new(primary!("a"), SelectAll, ctx),
        KeyBinding::new(primary!("v"), Paste, ctx),
        KeyBinding::new(primary!("c"), Copy, ctx),
        KeyBinding::new(primary!("x"), Cut, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
    ]);
}

/// What a masked field shows for each character.
const DOT: &str = "\u{2022}";

/// The longest text the input holds, in bytes; longer typing or pasting is cut.
pub const MAX_LEN: usize = 8 * 1024;

/// The longest prefix of `text` (at a char boundary) that is at most `max` bytes.
fn prefix(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The UTF-8 length of each character of `text`, for an AccessKit text run. A character is a
/// grapheme, which is what the caret steps over; one too long for a `u8` is split.
fn char_lengths(text: &str) -> Vec<u8> {
    let mut lengths = Vec::new();
    for mut grapheme in text.graphemes(true) {
        while !grapheme.is_empty() {
            let part = prefix(grapheme, u8::MAX.into()).len();
            lengths.push(part as u8);
            grapheme = &grapheme[part..];
        }
    }
    lengths
}

/// The selection `range` (bytes) as the anchor and focus (caret) indices into `lengths`
/// ([`char_lengths`]). An offset inside a character counts as its start.
fn selection_indices(lengths: &[u8], range: &Range<usize>, reversed: bool) -> (usize, usize) {
    let index = |offset: usize| {
        let mut end = 0;
        lengths
            .iter()
            .take_while(|len| {
                end += usize::from(**len);
                end <= offset
            })
            .count()
    };
    let (start, end) = (index(range.start), index(range.end));
    if reversed { (end, start) } else { (start, end) }
}

/// Emitted after every change of the text.
pub struct Changed;

#[derive(Clone, Copy)]
pub struct InputColors {
    pub text: Hsla,
    pub placeholder: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    /// The accessible name, set by the owner ([`TextInput::labelled`]).
    label: SharedString,
    key_shortcuts: Option<SharedString>,
    /// A password: shown, read out and given to input methods as dots, never copied.
    masked: bool,
    pub colors: InputColors,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    pub(crate) last_layout: Option<ShapedLine>,
    pub(crate) last_bounds: Option<Bounds<Pixels>>,
    /// How far the line is scrolled left so the caret stays visible.
    pub(crate) scroll_x: Pixels,
    is_selecting: bool,
}

impl EventEmitter<Changed> for TextInput {}

impl TextInput {
    pub fn new(
        placeholder: impl Into<SharedString>,
        colors: InputColors,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: SharedString::default(),
            placeholder: placeholder.into(),
            label: SharedString::default(),
            key_shortcuts: None,
            masked: false,
            colors,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
        }
    }

    /// Names the field for assistive technology (a screen reader announces it on focus).
    pub fn labelled(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// The shortcut that focuses the field, announced by assistive technology (no key binding).
    pub fn key_shortcuts(mut self, keys: impl Into<SharedString>) -> Self {
        self.key_shortcuts = Some(keys.into());
        self
    }

    /// Makes it a password field ([`TextInput::masked`]).
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// Makes the field reachable with Tab.
    pub fn tab_stop(mut self) -> Self {
        self.focus_handle = self.focus_handle.tab_stop(true);
        self
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    /// The text as drawn: a masked field shows one dot per character.
    fn shown(&self) -> SharedString {
        if self.masked {
            DOT.repeat(self.content.chars().count()).into()
        } else {
            self.content.clone()
        }
    }

    /// The offset in [`TextInput::shown`] of an offset in the text.
    fn shown_offset(&self, offset: usize) -> usize {
        if self.masked {
            self.content[..offset].chars().count() * DOT.len()
        } else {
            offset
        }
    }

    /// The offset in the text of an offset in [`TextInput::shown`].
    fn text_offset(&self, offset: usize) -> usize {
        if self.masked {
            self.content
                .char_indices()
                .nth(offset / DOT.len())
                .map_or(self.content.len(), |(i, _)| i)
        } else {
            offset
        }
    }

    /// Replaces the text and selects all of it (so typing replaces it).
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text: SharedString = text.into();
        self.content = prefix(&text, MAX_LEN).to_owned().into();
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(Changed);
        cx.notify();
    }

    /// Puts the cursor behind the text, so that typing goes on there.
    pub(crate) fn go_to_end(&mut self, cx: &mut Context<Self>) {
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    /// Selects the whole text, so that typing replaces it.
    pub(crate) fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace(['\n', '\r'], " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.masked && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        self.text_offset(line.closest_index_for_x(position.x - bounds.left() + self.scroll_x))
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        let text = &self.content[range];
        Some(if self.masked {
            DOT.repeat(text.encode_utf16().count())
        } else {
            text.to_string()
        })
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = prefix(new_text, MAX_LEN - (self.content.len() - range.len()));
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let new_text = prefix(new_text, MAX_LEN - (self.content.len() - range.len()));
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.marked_range =
            (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.shown() {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let range = self.shown_offset(range.start)..self.shown_offset(range.end);
        Some(Bounds::from_corners(
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() - self.scroll_x + last_layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text != self.shown() {
            return None;
        }
        let index = last_layout.closest_index_for_x(line_point.x + self.scroll_x);
        Some(self.offset_to_utf16(self.text_offset(index)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    scroll_x: Pixels,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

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
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.shown();
        let shown =
            |range: &Range<usize>| input.shown_offset(range.start)..input.shown_offset(range.end);
        let selected_range = shown(&input.selected_range);
        let cursor = input.shown_offset(input.cursor_offset());
        let colors = input.colors;
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), colors.placeholder)
        } else {
            (content, colors.text)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = input.marked_range.as_ref().map(shown) {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        // Scroll horizontally so the caret stays inside the box.
        let caret_width = px(1.5);
        let caret_x = if input.content.is_empty() {
            px(0.)
        } else {
            line.x_for_index(cursor)
        };
        let width = bounds.size.width;
        let mut scroll_x = input.scroll_x;
        if caret_x < scroll_x {
            scroll_x = caret_x;
        }
        if caret_x + caret_width > scroll_x + width {
            scroll_x = caret_x + caret_width - width;
        }
        let max_scroll = (line.width + caret_width - width).max(px(0.));
        let scroll_x = scroll_x.max(px(0.)).min(max_scroll);
        let left = bounds.left() - scroll_x;

        let (selection, cursor) = if selected_range.is_empty() || input.content.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(left + caret_x, bounds.top()),
                        size(caret_width, bounds.bottom() - bounds.top()),
                    ),
                    colors.cursor,
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(selected_range.start), bounds.top()),
                        point(left + line.x_for_index(selected_range.end), bounds.bottom()),
                    ),
                    colors.selection,
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            scroll_x,
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let Some(line) = prepaint.line.take() else {
            return;
        };
        let scroll_x = prepaint.scroll_x;
        // Clip to the input's box: a long line never paints over its surroundings.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection)
            }
            let origin = point(bounds.left() - scroll_x, bounds.top());
            line.paint(
                origin,
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            )
            .ok();
            if focus_handle.is_focused(window)
                && let Some(cursor) = prepaint.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.shown();
        let selected_range = self.shown_offset(self.selected_range.start)
            ..self.shown_offset(self.selected_range.end);
        let reversed = self.selection_reversed;
        div()
            .id("text-input")
            .role(if self.masked {
                accesskit::Role::PasswordInput
            } else {
                accesskit::Role::TextInput
            })
            .when(!self.label.is_empty(), |d| d.aria_label(self.label.clone()))
            .aria_value(content.clone())
            .when(!self.placeholder.is_empty(), |d| {
                d.aria_placeholder(self.placeholder.clone())
            })
            .when_some(self.key_shortcuts.clone(), |d, keys| {
                d.aria_keyshortcuts(keys)
            })
            // The text as one run, so a screen reader can follow the caret and the selection.
            .a11y_synthetic_children(move |tree: &mut A11ySubtreeBuilder| {
                let run_id = tree.synthetic_node_id("run");
                let mut run = accesskit::Node::new(accesskit::Role::TextRun);
                run.set_value(content.to_string());
                let lengths = char_lengths(&content);
                let (anchor, focus) = selection_indices(&lengths, &selected_range, reversed);
                run.set_character_lengths(lengths);
                tree.push_child(run_id, run);
                let position = |character_index| accesskit::TextPosition {
                    node: run_id,
                    character_index,
                };
                tree.parent_node()
                    .set_text_selection(accesskit::TextSelection {
                        anchor: position(anchor),
                        focus: position(focus),
                    });
            })
            .flex()
            .w_full()
            .overflow_hidden()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, white};

    fn colors() -> InputColors {
        let c = white();
        InputColors {
            text: c,
            placeholder: c,
            cursor: c,
            selection: c,
        }
    }

    /// The node of the last a11y frame with `role`, and its ephemeral id.
    fn a11y_node(cx: &mut gpui::VisualTestContext, role: &str) -> (String, serde_json::Value) {
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("a11y tree built");
        let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
        let (id, node) = tree["nodes"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, n)| n["aria"]["role"] == role)
            .unwrap_or_else(|| panic!("no {role} node in {json}"));
        (id.clone(), node.clone())
    }

    #[gpui::test]
    fn the_input_is_a_named_text_field_with_its_value(cx: &mut TestAppContext) {
        let (input, cx) = cx.add_window_view(|_, cx| {
            TextInput::new("Search", colors(), cx)
                .labelled("Address and search")
                .key_shortcuts("Ctrl+L")
        });
        cx.simulate_accessibility_activation();
        input.update_in(cx, |input, window, cx| {
            window.focus(&input.focus_handle(cx), cx);
            input.replace_text_in_range(None, "héllo", window, cx);
        });
        cx.run_until_parked();
        let (id, node) = a11y_node(cx, "TextInput");
        let aria = &node["aria"];
        assert_eq!(aria["label"], "Address and search");
        assert_eq!(aria["value"], "héllo");
        assert_eq!(aria["placeholder"], "Search");
        assert_eq!(aria["keyboard_shortcut"], "Ctrl+L");
        // Keyboard focus is reported on the field, not the window.
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .unwrap();
        let tree: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(tree["gpui_focus"], id.as_str());
        // The text is also exposed as a text run, for caret and selection.
        let (run_id, run) = a11y_node(cx, "TextRun");
        assert_eq!(run["aria"]["value"], "héllo");
        assert_eq!(node["children"], serde_json::json!([run_id]));
    }

    #[test]
    fn selection_offsets_count_characters() {
        // "héllo": é is two bytes; byte offsets 1..3 cover one character.
        let lengths = char_lengths("héllo");
        assert_eq!(lengths, [1, 2, 1, 1, 1]);
        assert_eq!(selection_indices(&lengths, &(1..3), false), (1, 2));
        assert_eq!(selection_indices(&lengths, &(1..3), true), (2, 1));
        assert_eq!(selection_indices(&lengths, &(6..6), false), (5, 5), "end");
        assert_eq!(selection_indices(&[], &(0..0), false), (0, 0));
    }

    #[test]
    fn characters_are_what_the_caret_steps_over() {
        // e + combining acute (3 bytes), and a family of three joined emoji (18 bytes).
        let text = "e\u{301}\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}x";
        let lengths = char_lengths(text);
        assert_eq!(lengths, [3, 18, 1]);
        assert_eq!(selection_indices(&lengths, &(3..21), false), (1, 2));
        assert_eq!(
            selection_indices(&lengths, &(1..1), false),
            (0, 0),
            "inside"
        );
        // A grapheme longer than a u8 is split at a char boundary, nothing is lost.
        let long = format!("e{}", "\u{301}".repeat(200));
        let lengths = char_lengths(&long);
        assert_eq!(lengths, [255, 146]);
    }

    #[gpui::test]
    fn typing_and_pasting_stop_at_max_len(cx: &mut TestAppContext) {
        let (input, cx) = cx.add_window_view(|_, cx| TextInput::new("", colors(), cx));
        input.update_in(cx, |input, window, cx| {
            input.replace_text_in_range(None, &"a".repeat(MAX_LEN + 10), window, cx);
            assert_eq!(input.text().len(), MAX_LEN);
            input.replace_text_in_range(None, "more", window, cx);
            assert_eq!(input.text().len(), MAX_LEN);
            // A multi-byte character is never split.
            input.set_text(format!("{}é", "a".repeat(MAX_LEN - 1)), cx);
            assert_eq!(input.text().len(), MAX_LEN - 1);
        });
    }

    #[gpui::test]
    fn a_masked_field_shows_and_gives_away_only_dots(cx: &mut TestAppContext) {
        let (input, cx) = cx.add_window_view(|_, cx| {
            TextInput::new("", colors(), cx)
                .labelled("Password")
                .masked()
        });
        cx.update(|_, cx| bind_keys(cx));
        cx.simulate_accessibility_activation();
        cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
        input.update_in(cx, |input, window, cx| {
            window.focus(&input.focus_handle(cx), cx);
            input.replace_text_in_range(None, "héllo\u{1f600}", window, cx);
        });
        cx.run_until_parked();
        let dots = "\u{2022}".repeat(6);
        let (_, node) = a11y_node(cx, "PasswordInput");
        assert_eq!(node["aria"]["value"], dots.as_str());
        let (_, run) = a11y_node(cx, "TextRun");
        assert_eq!(run["aria"]["value"], dots.as_str());
        input.update_in(cx, |input, window, cx| {
            assert_eq!(input.last_layout.as_ref().unwrap().text.as_ref(), dots);
            // What an input method can read: as many UTF-16 units, no text.
            let read = input.text_for_range(0..7, &mut None, window, cx).unwrap();
            assert_eq!(read, "\u{2022}".repeat(7));
        });
        // Neither copying nor cutting works; editing does.
        cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-x");
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(clipboard.as_deref(), Some("before"));
        input.read_with(cx, |input, _| assert_eq!(input.text(), "héllo\u{1f600}"));
        cx.simulate_keystrokes("end left left backspace");
        input.read_with(cx, |input, _| assert_eq!(input.text(), "hélo\u{1f600}"));
        // A click between two dots puts the caret between the characters.
        cx.run_until_parked();
        input.update_in(cx, |input, window, cx| {
            let line = input.last_layout.as_ref().unwrap();
            let x = line.x_for_index(2 * "\u{2022}".len());
            let at = input.last_bounds.unwrap().origin + point(x, px(1.));
            assert_eq!(input.index_for_mouse_position(at), "hé".len());
            let bounds = input.last_bounds.unwrap();
            let caret = input.bounds_for_range(2..2, bounds, window, cx).unwrap();
            assert_eq!(caret.left(), bounds.left() + x);
        });
    }
}
