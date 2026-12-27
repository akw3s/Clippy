//! Multiline text editor widget backed by [`studio_editor::Buffer`].

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, Render, ShapedLine, SharedString, Style, TextRun, UTF16Selection, Window,
    actions, div, fill, point, prelude::*, px, relative, rgb, rgba, size,
};
use studio_editor::Buffer;
use studio_kernel::LocalFs;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        Newline,
        Indent,
        Undo,
        Redo,
        Paste,
        Cut,
        Copy,
        Save,
        ShowCharacterPalette,
    ]
);

const CURSOR_COLOR: u32 = 0x8ab4ff;

pub struct EditorView {
    focus_handle: FocusHandle,
    path: String,
    fs: Option<LocalFs>,
    buffer: Buffer,
    saved_text: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_lines: Vec<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Option<Pixels>,
    is_selecting: bool,
    status: Option<String>,
}

impl EditorView {
    pub fn new(cx: &mut Context<Self>, path: String, text: String, fs: Option<LocalFs>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            path,
            fs,
            buffer: Buffer::new(text.clone()),
            saved_text: text,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_bounds: None,
            last_line_height: None,
            is_selecting: false,
            status: None,
        }
    }

    pub fn editor_focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub fn is_dirty(&self) -> bool {
        self.buffer.text() != self.saved_text
    }

    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = previous_boundary(self.buffer.text(), self.cursor_offset());
            self.move_to(prev, window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx);
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = next_boundary(self.buffer.text(), self.cursor_offset());
            self.move_to(next, window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx);
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        let offset = move_vertical(self.buffer.text(), self.cursor_offset(), -1);
        self.move_to(offset, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        let offset = move_vertical(self.buffer.text(), self.cursor_offset(), 1);
        self.move_to(offset, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        let prev = previous_boundary(self.buffer.text(), self.cursor_offset());
        self.select_to(prev, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        let next = next_boundary(self.buffer.text(), self.cursor_offset());
        self.select_to(next, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let offset = move_vertical(self.buffer.text(), self.cursor_offset(), -1);
        self.select_to(offset, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let offset = move_vertical(self.buffer.text(), self.cursor_offset(), 1);
        self.select_to(offset, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        let end = self.buffer.len();
        self.select_to(end, window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        let offset = line_start(self.buffer.text(), self.cursor_offset());
        self.move_to(offset, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        let offset = line_end(self.buffer.text(), self.cursor_offset());
        self.move_to(offset, window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "    ", window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = previous_boundary(self.buffer.text(), self.cursor_offset());
            if self.cursor_offset() == prev {
                window.play_system_bell();
                return;
            }
            self.select_to(prev, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = next_boundary(self.buffer.text(), self.cursor_offset());
            if self.cursor_offset() == next {
                window.play_system_bell();
                return;
            }
            self.select_to(next, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.undo() {
            let offset = self.cursor_offset().min(self.buffer.len());
            self.selected_range = offset..offset;
            self.selection_reversed = false;
            self.marked_range = None;
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.redo() {
            let offset = self.cursor_offset().min(self.buffer.len());
            self.selected_range = offset..offset;
            self.selection_reversed = false;
            self.marked_range = None;
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.buffer.text()[self.selected_range.clone()].to_owned(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.buffer.text()[self.selected_range.clone()].to_owned(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        let Some(fs) = &self.fs else {
            self.status = Some("Workspace filesystem is unavailable".to_owned());
            cx.notify();
            return;
        };
        match fs.write(&self.path, self.buffer.text().as_bytes()) {
            Ok(()) => {
                self.saved_text = self.buffer.text().to_owned();
                self.status = Some("Saved".to_owned());
            }
            Err(error) => {
                self.status = Some(format!("Save failed: {error}"));
            }
        }
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();

        let offset = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            let offset = self.index_for_mouse_position(event.position);
            self.select_to(offset, window, cx);
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let offset = clamp_to_char_boundary(self.buffer.text(), offset);
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let text = self.buffer.text();
        if text.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line_height)) = (self.last_bounds.as_ref(), self.last_line_height)
        else {
            return 0;
        };
        if self.last_lines.is_empty() {
            return 0;
        }

        let mut y = bounds.top();
        let mut line_index = self.last_lines.len() - 1;
        for (index, _) in self.last_lines.iter().enumerate() {
            if position.y < y + line_height {
                line_index = index;
                break;
            }
            y += line_height;
        }
        let line = &self.last_lines[line_index];
        let line_start = line_start_for_index(text, line_index);
        let local_x = position.x - bounds.left();
        let column = line.closest_index_for_x(local_x);
        clamp_to_char_boundary(text, line_start + column)
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let offset = clamp_to_char_boundary(self.buffer.text(), offset);
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let text = self.buffer.text();
        offset_to_utf16(text, range.start)..offset_to_utf16(text, range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let text = self.buffer.text();
        let start = clamp_to_char_boundary(text, offset_from_utf16(text, range_utf16.start));
        let end = clamp_to_char_boundary(text, offset_from_utf16(text, range_utf16.end));
        start..end.max(start)
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.buffer.text()[range].to_owned())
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
        Some(self.buffer.text().encode_utf16().count())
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
        let text = self.buffer.text().to_owned();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| range_from_utf16(&text, range_utf16))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = clamp_range(&text, range);
        let new_text = normalize_newlines(new_text);

        if self.buffer.replace(range.clone(), &new_text).is_ok() {
            let end = range.start + new_text.len();
            self.selected_range = end..end;
            self.selection_reversed = false;
            self.marked_range = None;
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.buffer.text().to_owned();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| range_from_utf16(&text, range_utf16))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let range = clamp_range(&text, range);
        let new_text = normalize_newlines(new_text);

        if self.buffer.replace(range.clone(), &new_text).is_ok() {
            self.marked_range = if new_text.is_empty() {
                None
            } else {
                Some(range.start..range.start + new_text.len())
            };
            let after = self.buffer.text().to_owned();
            let insertion_start_utf16 = offset_to_utf16(&after, range.start);
            let inserted_length_utf16 = new_text.encode_utf16().count();
            self.selected_range = new_selected_range_utf16
                .map(|selected| {
                    range_from_utf16(
                        &after,
                        &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                            ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                    )
                })
                .unwrap_or_else(|| {
                    let end = range.start + new_text.len();
                    end..end
                });
            self.selection_reversed = false;
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line_height = self.last_line_height?;
        let text = self.buffer.text();
        let range = self.range_from_utf16(&range_utf16);
        let (start_line, start_column) = line_and_column(text, range.start);
        let (end_line, end_column) = line_and_column(text, range.end.max(range.start));
        let start_rendered = self.last_lines.get(start_line)?;
        let end_rendered = self.last_lines.get(end_line).unwrap_or(start_rendered);
        let top = bounds.top() + line_height * start_line as f32;
        let bottom = bounds.top() + line_height * (end_line + 1) as f32;
        let x_start = start_rendered.x_for_index(start_column);
        let x_end = if end_line == start_line {
            end_rendered.x_for_index(end_column)
        } else {
            end_rendered.width()
        };
        Some(Bounds::from_corners(
            point(bounds.left() + x_start, top),
            point(bounds.left() + x_end.max(x_start), bottom),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let text = self.buffer.text().to_owned();
        let utf8 = self.index_for_mouse_position(point);
        Some(offset_to_utf16(&text, utf8))
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context("StudioEditor")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .w_full()
            .child(EditorElement {
                editor: cx.entity(),
            })
    }
}

struct EditorElement {
    editor: Entity<EditorView>,
}

struct PrepaintState {
    lines: Vec<ShapedLine>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    line_height: Pixels,
    bounds: Bounds<Pixels>,
}

impl Element for EditorElement {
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
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let line_count = self
            .editor
            .read(cx)
            .buffer
            .text()
            .split('\n')
            .count()
            .max(1);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = (window.line_height() * line_count as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.editor.read(cx);
        let content = editor.buffer.text();
        let selected_range = editor.selected_range.clone();
        let cursor_offset = editor.cursor_offset();
        let line_height = window.line_height();
        let style = window.text_style();
        let style_color = style.color;
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());

        let mut lines = Vec::new();
        let mut selection = Vec::new();
        let mut line_start = 0usize;

        for (line_index, line_text) in content.split('\n').enumerate() {
            let line_end = line_start + line_text.len();
            let run = TextRun {
                len: line_text.len(),
                font: font.clone(),
                color: style_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                SharedString::from(line_text.to_owned()),
                font_size,
                &[run],
                None,
            );
            let y = bounds.top() + line_height * line_index as f32;

            if !selected_range.is_empty()
                && selected_range.start <= line_end
                && selected_range.end >= line_start
            {
                let start_in_line = selected_range.start.max(line_start) - line_start;
                let start_x = line.x_for_index(start_in_line.min(line_text.len()));
                let end_x = if selected_range.end > line_end {
                    line.width().max(px(4.0))
                } else {
                    let end_in_line =
                        (selected_range.end.min(line_end) - line_start).min(line_text.len());
                    line.x_for_index(end_in_line)
                };
                if end_x >= start_x || selected_range.end > line_end {
                    let width = if end_x > start_x {
                        end_x - start_x
                    } else {
                        px(4.0)
                    };
                    selection.push(fill(
                        Bounds::new(point(bounds.left() + start_x, y), size(width, line_height)),
                        rgba(0x8ab4ff33),
                    ));
                }
            }

            lines.push(line);
            line_start = line_end + 1;
        }

        let cursor_offset = clamp_to_char_boundary(content, cursor_offset);
        let (cursor_line_index, cursor_column) = line_and_column(content, cursor_offset);
        let cursor = lines.get(cursor_line_index).map(|line| {
            let x = line.x_for_index(cursor_column.min(line.text.len()));
            let y = bounds.top() + line_height * cursor_line_index as f32;
            fill(
                Bounds::new(point(bounds.left() + x, y), size(px(2.0), line_height)),
                rgb(CURSOR_COLOR),
            )
        });

        PrepaintState {
            lines,
            selection,
            cursor,
            line_height,
            bounds,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }

        let line_height = prepaint.line_height;
        let element_bounds = prepaint.bounds;
        for (index, line) in prepaint.lines.iter().enumerate() {
            let origin = point(
                element_bounds.left(),
                element_bounds.top() + line_height * index as f32,
            );
            line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx)
                .ok();
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        let lines = std::mem::take(&mut prepaint.lines);
        let line_height = prepaint.line_height;
        self.editor.update(cx, |editor, _cx| {
            editor.last_lines = lines;
            editor.last_bounds = Some(bounds);
            editor.last_line_height = Some(line_height);
        });
    }
}

pub fn bind_keys(cx: &mut App) {
    let bindings = [
        ("secondary-s", Box::new(Save) as Box<dyn gpui::Action>),
        ("secondary-z", Box::new(Undo)),
        ("secondary-shift-z", Box::new(Redo)),
        ("secondary-y", Box::new(Redo)),
        ("secondary-a", Box::new(SelectAll)),
        ("secondary-v", Box::new(Paste)),
        ("secondary-c", Box::new(Copy)),
        ("secondary-x", Box::new(Cut)),
        ("backspace", Box::new(Backspace)),
        ("delete", Box::new(Delete)),
        ("left", Box::new(Left)),
        ("right", Box::new(Right)),
        ("up", Box::new(Up)),
        ("down", Box::new(Down)),
        ("shift-left", Box::new(SelectLeft)),
        ("shift-right", Box::new(SelectRight)),
        ("shift-up", Box::new(SelectUp)),
        ("shift-down", Box::new(SelectDown)),
        ("home", Box::new(Home)),
        ("end", Box::new(End)),
        ("enter", Box::new(Newline)),
        ("tab", Box::new(Indent)),
        ("ctrl-shift-p", Box::new(ShowCharacterPalette)),
    ];

    let mut key_bindings = Vec::with_capacity(bindings.len());
    for (keys, action) in bindings {
        match KeyBinding::load(keys, action, None, false, None, cx) {
            Ok(binding) => key_bindings.push(binding),
            Err(error) => eprintln!("studio: ignored keybinding `{keys}`: {error}"),
        }
    }
    cx.bind_keys(key_bindings);
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn clamp_to_char_boundary(text: &str, mut offset: usize) -> usize {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn clamp_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = clamp_to_char_boundary(text, range.start);
    let end = clamp_to_char_boundary(text, range.end.max(start));
    start..end
}

fn grapheme_offset_to_byte(text: &str, index: usize) -> usize {
    let count = text.graphemes(true).count();
    if index >= count {
        return text.len();
    }
    text.grapheme_indices(true)
        .nth(index)
        .map_or(text.len(), |(offset, _)| offset)
}

fn previous_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    text.grapheme_indices(true)
        .rev()
        .find_map(|(index, _)| (index < offset).then_some(index))
        .unwrap_or(0)
}

fn next_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    text.grapheme_indices(true)
        .find_map(|(index, _)| (index > offset).then_some(index))
        .unwrap_or(text.len())
}

fn line_start(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    text[..offset].rfind('\n').map_or(0, |index| index + 1)
}

fn line_end(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    text[offset..]
        .find('\n')
        .map_or(text.len(), |index| offset + index)
}

fn line_start_for_index(text: &str, line_index: usize) -> usize {
    if line_index == 0 {
        return 0;
    }
    let mut current_line = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            current_line += 1;
            if current_line == line_index {
                return index + 1;
            }
        }
    }
    text.len()
}

fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let offset = clamp_to_char_boundary(text, offset);
    let mut line = 0;
    let mut line_start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if index >= offset {
            break;
        }
        if byte == b'\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let column = if offset >= line_start && offset <= text.len() {
        offset - line_start
    } else {
        0
    };
    (line, column)
}

fn move_vertical(text: &str, offset: usize, delta: i32) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    let current_line = text[..offset].bytes().filter(|byte| *byte == b'\n').count();
    let line_count = text.split('\n').count();
    let target_line = (current_line as i32 + delta).clamp(0, line_count as i32 - 1) as usize;
    if target_line == current_line {
        return offset;
    }
    let current_start = line_start(text, offset);
    let column = text[current_start..offset].graphemes(true).count();

    let target_start = line_start_for_index(text, target_line);
    let target_end = line_end(text, target_start);
    target_start + grapheme_offset_to_byte(&text[target_start..target_end], column)
}

fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_count = 0;
    for ch in text.chars() {
        if utf16_count >= offset {
            break;
        }
        utf16_count += ch.len_utf16();
        utf8_offset += ch.len_utf8();
    }
    utf8_offset
}

fn offset_to_utf16(text: &str, offset: usize) -> usize {
    let offset = clamp_to_char_boundary(text, offset);
    let mut utf16_offset = 0;
    for ch in text[..offset].chars() {
        utf16_offset += ch.len_utf16();
    }
    utf16_offset
}

fn range_from_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = clamp_to_char_boundary(text, offset_from_utf16(text, range.start));
    let end = clamp_to_char_boundary(text, offset_from_utf16(text, range.end));
    start..end.max(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_movement_preserves_grapheme_column() {
        let text = "hello\nworld\néé";
        assert_eq!(move_vertical(text, 2, 1), 8);
        assert_eq!(move_vertical(text, 8, -1), 2);
        assert_eq!(move_vertical(text, 8, 1), 16);
        assert_eq!(move_vertical(text, 16, 1), 16);
        assert_eq!(move_vertical(text, 0, -1), 0);
    }

    #[test]
    fn home_and_end_operate_on_current_line() {
        let text = "first\nsecond\nthird";
        assert_eq!(line_start(text, 9), 6);
        assert_eq!(line_end(text, 9), 12);
        assert_eq!(line_start(text, 0), 0);
        assert_eq!(line_end(text, 0), 5);
    }

    #[test]
    fn utf16_round_trips_astral_characters() {
        let text = "a🙂é\nz";
        for boundary in [0, 1, 5, 7, 8, 9] {
            let utf16 = offset_to_utf16(text, boundary);
            assert_eq!(offset_from_utf16(text, utf16), boundary);
        }
    }

    #[test]
    fn line_column_tracks_newlines() {
        let text = "a\nbc\n";
        assert_eq!(line_and_column(text, 0), (0, 0));
        assert_eq!(line_and_column(text, 2), (1, 0));
        assert_eq!(line_and_column(text, 4), (1, 2));
        assert_eq!(line_and_column(text, 5), (2, 0));
    }
}
