//! A single-line text box. GPUI has no text field of its own, so this one is built on its text input
//! API (it follows GPUI's `input` example): selection, clipboard, IME, and scrolling when the text is
//! wider than the box.

use crate::ui;
use gpui::{
    actions, div, fill, point, prelude::*, px, relative, size, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, Role, ShapedLine, SharedString, Style, Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;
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
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Next,
        Prev
    ]
);

const CONTEXT: &str = "TextInput";

/// The shortcut of a key with the main modifier of the system: Cmd on macOS, Ctrl elsewhere.
macro_rules! secondary {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}
pub(crate) use secondary;

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new(secondary!("a"), SelectAll, c),
        KeyBinding::new(secondary!("v"), Paste, c),
        KeyBinding::new(secondary!("c"), Copy, c),
        KeyBinding::new(secondary!("x"), Cut, c),
        KeyBinding::new("tab", Next, c),
        KeyBinding::new("shift-tab", Prev, c),
    ]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-left", Home, c),
        KeyBinding::new("cmd-right", End, c),
        KeyBinding::new("shift-cmd-left", SelectHome, c),
        KeyBinding::new("shift-cmd-right", SelectEnd, c),
    ]);
}

pub enum InputEvent {
    /// the user changed the text (not sent for `set_text`)
    Changed(String),
    Blurred,
}

pub struct TextInput {
    focus: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    mono: bool,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// how far the text is scrolled to the left, so the cursor stays in view
    scroll: Pixels,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    _blur: Subscription,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, mono: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let blur = cx.on_blur(&focus, window, |_, _, cx| cx.emit(InputEvent::Blurred));
        TextInput {
            focus,
            content: "".into(),
            placeholder: placeholder.into(),
            mono,
            selected: 0..0,
            reversed: false,
            marked: None,
            scroll: px(0.0),
            last_layout: None,
            last_bounds: None,
            selecting: false,
            _blur: blur,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Replace the whole text from the program (does not send `Changed`).
    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.content = text.replace(['\n', '\r'], " ").into();
        self.selected = self.content.len()..self.content.len();
        self.reversed = false;
        self.marked = None;
        self.scroll = px(0.0);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>) {
        self.placeholder = text.into();
    }

    pub fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.content.len();
        self.reversed = false;
        cx.notify();
    }

    // ---------------------------------------------------------------- actions
    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.previous(self.cursor()) } else { self.selected.start };
        self.move_to(to, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.next(self.cursor()) } else { self.selected.end };
        self.move_to(to, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous(self.cursor()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_everything(cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.previous(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next(self.cursor()), window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace(['\n', '\r'], " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            self.copy(&Copy, window, cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    // ---------------------------------------------------------------- mouse
    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        if e.click_count >= 2 {
            self.select_everything(cx);
            self.selecting = false;
        } else if e.modifiers.shift {
            self.select_to(self.index_at(e.position), window, cx);
        } else {
            self.move_to(self.index_at(e.position), window, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && e.dragging() {
            self.select_to(self.index_at(e.position), window, cx);
        }
    }

    // ---------------------------------------------------------------- cursor and selection
    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        match (self.last_bounds.as_ref(), self.last_layout.as_ref()) {
            (Some(b), Some(line)) if !self.content.is_empty() => line.closest_index_for_x(position.x - b.left() + self.scroll),
            _ => 0,
        }
    }

    fn previous(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    fn next(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.content.len())
    }

    // ---------------------------------------------------------------- UTF-16 offsets (what the system speaks)
    fn utf8_offset(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn utf16_offset(&self, offset: usize) -> usize {
        self.content[..offset].encode_utf16().count()
    }

    fn range_utf16_offset(&self, r: &Range<usize>) -> Range<usize> {
        self.utf16_offset(r.start)..self.utf16_offset(r.end)
    }

    fn range_utf8_offset(&self, r: &Range<usize>) -> Range<usize> {
        self.utf8_offset(r.start)..self.utf8_offset(r.end)
    }

    /// Put `new` where `range` (or the marked text, or the selection) is. Returns where it was put.
    fn splice(&mut self, range: Option<Range<usize>>, new: &str, window: &mut Window, cx: &mut Context<Self>) -> Range<usize> {
        let range =
            range.map(|r| self.range_utf8_offset(&r)).or_else(|| self.marked.clone()).unwrap_or_else(|| self.selected.clone());
        self.content = format!("{}{new}{}", &self.content[..range.start], &self.content[range.end..]).into();
        let end = range.start + new.len();
        self.selected = end..end;
        self.reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(InputEvent::Changed(self.content.to_string()));
        cx.notify();
        range.start..end
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.range_utf8_offset(&range);
        actual.replace(self.range_utf16_offset(&r));
        Some(self.content[r].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_utf16_offset(&self.selected), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.range_utf8_offset(&range);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_utf16_offset(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.splice(range, new, window, cx);
        self.marked = None;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.splice(range, new, window, cx);
        self.marked = (!new.is_empty()).then(|| at.clone());
        if let Some(sel) = selected {
            let (base, len) = (self.utf16_offset(at.start), new.encode_utf16().count());
            self.selected = self.range_utf8_offset(&(base + sel.start.min(len)..base + sel.end.min(len)));
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref().filter(|l| l.text == self.content)?;
        let r = self.range_utf8_offset(&range);
        let left = bounds.left() - self.scroll;
        Some(Bounds::from_corners(
            point(left + line.x_for_index(r.start), bounds.top()),
            point(left + line.x_for_index(r.end), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.utf16_offset(self.index_at(p)))
    }
}

/// The text itself, with its cursor and selection.
struct TextElement {
    input: Entity<TextInput>,
}

struct Prepared {
    line: ShapedLine,
    scroll: Pixels,
    cursor: PaintQuad,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepared {
        let theme = ui::theme(window);
        let input = self.input.read(cx);
        let style = window.text_style();
        let empty = input.content.is_empty();
        let shown = if empty { input.placeholder.clone() } else { input.content.clone() };
        let run = TextRun {
            len: shown.len(),
            font: style.font(),
            color: if empty { theme.weak.opacity(0.7) } else { style.color },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs: Vec<TextRun> = match input.marked.as_ref().filter(|_| !empty) {
            Some(m) => {
                let line = UnderlineStyle { color: Some(run.color), thickness: px(1.0), wavy: false };
                [
                    TextRun { len: m.start, ..run.clone() },
                    TextRun { len: m.end - m.start, underline: Some(line), ..run.clone() },
                    TextRun { len: shown.len() - m.end, ..run },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            }
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(shown, font_size, &runs, None);

        let (cursor, selected) = (input.cursor(), input.selected.clone());
        let cursor_x = if empty { px(0.0) } else { line.x_for_index(cursor) };
        let room = (bounds.size.width - px(2.0)).max(px(0.0));
        let most = if empty { px(0.0) } else { (line.width() - room).max(px(0.0)) };
        let scroll = input.scroll.min(cursor_x).max(cursor_x - room).clamp(px(0.0), most);

        let left = bounds.left() - scroll;
        let selection = (!selected.is_empty()).then(|| {
            fill(
                Bounds::from_corners(
                    point(left + line.x_for_index(selected.start), bounds.top()),
                    point(left + line.x_for_index(selected.end), bounds.bottom()),
                ),
                ui::accent().opacity(0.4),
            )
        });
        let cursor = fill(Bounds::new(point(left + cursor_x, bounds.top()), size(px(1.5), bounds.size.height)), theme.text);
        Prepared { line, scroll, cursor, selection }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        p: &mut Prepared,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let focused = focus.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let (Some(s), true) = (p.selection.take(), focused) {
                window.paint_quad(s);
            }
            let origin = point(bounds.left() - p.scroll, bounds.top());
            let _ = p.line.paint(origin, window.line_height(), TextAlign::Left, None, window, cx);
            if focused {
                window.paint_quad(p.cursor.clone());
            }
        });
        let (line, scroll) = (p.line.clone(), p.scroll);
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll = scroll;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = ui::theme(window);
        let focused = self.is_focused(window);
        div()
            .id("text-input")
            .role(Role::TextInput)
            .aria_value(self.content.clone())
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(|_, _: &Next, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Prev, window, cx| window.focus_prev(cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .w_full()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(if focused { ui::accent() } else { theme.border })
            .bg(theme.field)
            .text_color(theme.text)
            .text_size(px(if self.mono { 13. } else { 14.5 }))
            .line_height(px(20.))
            .when(self.mono, |d| d.font_family(ui::MONO))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
