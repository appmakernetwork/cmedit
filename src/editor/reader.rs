//! Read-only document projections share movement, selection, search and copy
//! with text. Binary origins can only export a separate text or CSV file.
use super::{Editor, Effect};
use crate::{
    buffer::Pos,
    dialog::{Dialog, Kind as DialogKind},
    document::{Document, Format, Place, Viewport},
    formats::{Kind, Reader},
    input::{Key, Nav},
};
use std::path::Path;

impl Document {
    pub fn reader(mut reader: Reader) -> Self {
        reader.join_chapters();
        let mut d = Self::new(reader.body().clone(), Format::default());
        d.readonly = true;
        d.reader = Some(reader);
        d.set_part(0);
        d
    }

    pub fn show_rtf(&mut self) -> Result<(), &'static str> {
        if self.reader.is_some() {
            return Err("Already in a reading view");
        }
        if self.buffer.bytes() > crate::formats::rtf::LIMIT {
            return Err("RTF exceeds 8 MiB");
        }
        let part = crate::formats::rtf::read(&self.buffer.text())?;
        let mut reader = Reader::new(Kind::Rtf, vec![part]);
        let mut original = std::mem::take(self);
        let (id, path, stamp) = (original.id, original.path.clone(), original.stamp);
        let (revision, format) = (original.revision, original.format);
        let (changed, snapshot) = (original.disk_changed, original.from_snapshot);
        let bookmarks = std::mem::take(&mut original.bookmarks);
        reader.markup = Some(Box::new(original));
        *self = Self::reader(reader);
        self.path = path;
        self.stamp = stamp;
        self.id = id;
        self.bookmarks = bookmarks;
        self.revision = revision;
        self.format = format;
        self.disk_changed = changed;
        self.from_snapshot = snapshot;
        Ok(())
    }

    /// An RTF preview owns a live source document. File writes, snapshots
    /// and recovery must never treat its formatted text as the file.
    pub(crate) fn source_document(&self) -> &Self {
        self.reader
            .as_ref()
            .and_then(|r| r.markup.as_deref())
            .unwrap_or(self)
    }
    pub fn is_rtf_preview(&self) -> bool {
        self.reader.as_ref().is_some_and(|r| r.markup.is_some())
    }
    fn formatting(&self) -> Option<&crate::formats::rtf::Formatting> {
        let reader = self.reader.as_ref()?;
        if reader.show_listing {
            return None;
        }
        reader.view().formatted.as_deref()
    }
    pub(crate) fn laid_out(&self) -> bool {
        self.formatting().is_some_and(|f| f.ready())
    }
    pub(crate) fn formatted_line(&self, line: usize) -> Option<crate::formats::rtf::Line> {
        self.formatting()?.line(line)
    }
    /// Search, navigation and saved positions address the unwrapped text.
    /// Selections and the clipboard use the lines actually on screen.
    pub(crate) fn paragraph_pos(&self, p: Pos) -> Pos {
        let Some(layout) = self.formatting() else {
            return p;
        };
        self.reader
            .as_ref()
            .unwrap()
            .body()
            .pos(layout.offset(&self.buffer, p))
    }
    pub(crate) fn display_pos(&self, p: Pos) -> Pos {
        let Some(layout) = self.formatting() else {
            return p;
        };
        layout.position(&self.buffer, self.reader.as_ref().unwrap().body().offset(p))
    }
    pub(super) fn reading_line(&self) -> usize {
        let row = self.paragraph_pos(Pos::start(self.top.line)).line;
        self.formatting().map_or(row, |f| f.origin(row))
    }
    pub(super) fn reading_row(&self, origin: usize) -> Pos {
        let row = self.formatting().map_or(origin, |f| f.source_row(origin));
        self.display_pos(Pos::start(row))
    }
    pub(crate) fn select_reader(&mut self, start: usize, end: usize) {
        if let Some(layout) = self.formatting() {
            let reader = self.reader.as_ref().unwrap();
            let base = reader.start(reader.current).offset;
            self.select(
                layout.position(&self.buffer, base + start),
                layout.range_end(&self.buffer, base + end),
            );
        } else {
            self.select(self.buffer.pos(start), self.buffer.pos(end));
        }
    }
    /// Rebuild only at a geometry change. Release old line numbers before
    /// a different piece of text can be highlighted at those coordinates.
    pub(super) fn fit_reader(&mut self, v: Viewport) -> bool {
        if self.pdf_text() {
            return self.fit_pdf(v);
        }
        let Some(reader) = self.reader.as_mut().filter(|r| !r.show_listing) else {
            return false;
        };
        let part = reader.view_mut();
        let Some(layout) = part.formatted.as_deref_mut() else {
            return false;
        };
        if layout.current(v.width, v.tab) {
            return false;
        }
        let cursor = layout.offset(&self.buffer, self.cursor);
        let restore = layout.restore.take();
        let (col, after) =
            restore.unwrap_or_else(|| (0, layout.line(self.top.line).map_or(0, |line| line.after)));
        let top = layout.offset(&self.buffer, Pos::new(self.top.line, col));
        let anchor = self
            .anchor
            .filter(|_| layout.initial())
            .map(|p| layout.offset(&self.buffer, p));
        self.buffer = layout.fit(&part.body, v.width, v.tab);
        self.cursor = if anchor.is_some_and(|a| a < cursor) {
            layout.range_end(&self.buffer, cursor)
        } else {
            layout.position(&self.buffer, cursor)
        };
        self.anchor = anchor.map(|a| layout.position(&self.buffer, a));
        let pos = layout.after(layout.position(&self.buffer, top), after);
        self.top.line = pos.line;
        if restore.is_some() && anchor.is_none() {
            self.cursor = pos;
        }
        self.top.segment = 0;
        self.left = 0;
        self.scroll_px = 0;
        self.accept_projection();
        true
    }
    pub(crate) fn reveal_reader(&mut self, v: Viewport) {
        if self.laid_out() {
            self.top.line = self.top.line.clamp(
                (self.cursor.line + 1).saturating_sub(v.height),
                self.cursor.line,
            );
            self.scroll(0, v)
        }
    }
    pub(crate) fn leave_rtf(&mut self) {
        if let Some(mut source) = self.reader.as_mut().and_then(|r| r.markup.take()) {
            source.id = self.id;
            source.path = self.path.take();
            source.stamp = self.stamp;
            source.disk_changed = self.disk_changed;
            source.from_snapshot = self.from_snapshot;
            source.bookmarks = std::mem::take(&mut self.bookmarks);
            *self = *source;
        }
    }
    /// Reparse only after a source revision changes. Replacing a saved
    /// baseline or moving the cursor never reparses the document.
    pub(crate) fn change_source<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(source) = self.reader.as_mut().and_then(|r| r.markup.as_deref_mut()) else {
            return f(self);
        };
        source.id = self.id;
        source.path.clone_from(&self.path);
        source.stamp = self.stamp;
        source.disk_changed = self.disk_changed;
        source.from_snapshot = self.from_snapshot;
        let before = source.revision;
        let result = f(source);
        self.path.clone_from(&source.path);
        self.format = source.format;
        self.stamp = source.stamp;
        self.disk_changed = source.disk_changed;
        self.from_snapshot = source.from_snapshot;
        self.revision = source.revision;
        if !self.is_rtf() {
            self.leave_rtf();
        } else if self.revision != before {
            let top = self.paragraph_pos(Pos::start(self.top.line));
            let cursor = self.paragraph_pos(self.cursor);
            self.leave_rtf();
            // A malformed or oversized edit is always recoverable as source.
            if self.show_rtf().is_ok() {
                self.cursor = self.buffer.clamp(cursor);
                self.top.line = top.line.min(self.buffer.lines() - 1);
            }
        }
        result
    }

    pub(crate) fn scrolled_reader(&mut self) {
        if let Some(r) = self.reader.as_mut().filter(|r| r.continuous()) {
            let off = r
                .view()
                .formatted
                .as_ref()
                .unwrap()
                .offset(&self.buffer, Pos::start(self.top.line));
            r.current = r.locate(off).0;
        }
    }
    fn chapter_start(&self, index: usize) -> Pos {
        let Some(r) = &self.reader else {
            return Pos::ZERO;
        };
        self.display_pos(Pos::start(r.start(index).row))
    }
    pub fn set_part(&mut self, index: usize) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let old = reader.current;
        let index = index.min(reader.parts.len() - 1);
        if reader.continuous()
            && reader
                .view()
                .formatted
                .as_ref()
                .is_some_and(|f| !f.initial())
        {
            reader.current = index;
            let p = self.chapter_start(index);
            self.top.line = p.line;
            self.top.segment = 0;
            self.move_to(p, false);
            self.desired = 0;
            return;
        }
        if let Some(layout) = reader.view_mut().formatted.as_mut() {
            layout.reset();
        }
        reader.current = index;
        self.buffer = reader.body().clone();
        let next = reader.sheet().then_some(reader.current);
        self.table = reader
            .sheets
            .as_mut()
            .and_then(|s| s.switch(old, self.table.take(), next, &self.buffer));
        self.cursor = self.table.as_ref().map_or_else(
            || Pos::start(reader.start(index).row),
            |t| t.text_position(&self.buffer),
        );
        self.anchor = None;
        self.top = Default::default();
        if reader.continuous() {
            self.top.line = self.cursor.line;
        }
        self.left = 0;
        self.desired = 0;
        self.revision += 1;
        if let Some(view) = self.vector.as_mut().filter(|v| v.pages.is_some()) {
            view.switch_page(reader.current, self.revision)
        }
        self.mark_saved()
    }

    pub(super) fn unit_status(&self, reader: &Reader) -> String {
        let n = reader.current + 1;
        let total = reader.parts.len();
        match self.unit() {
            Some("Chapter") => format!("Ch {n}/{total}   "),
            Some("Sheet") => format!("Sheet {n}/{total}   "),
            Some(unit) => format!("{unit} {n} of {total}   "),
            None => String::new(),
        }
    }
    pub fn unit(&self) -> Option<&'static str> {
        if self.pages().is_some() {
            return Some("Page");
        }
        self.reader
            .as_ref()
            .filter(|r| !r.show_listing)
            .and_then(|r| r.kind.unit())
    }
    pub(crate) fn is_word(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.kind == Kind::Docx && r.pages.is_some())
    }
    // Word has a single reading story. Unit zero remains the legacy
    // source coordinate. One and two distinguish reflow and page goals
    // without giving up the soft-row and separator fields.
    pub fn reading_position(&self) -> Place {
        if let Some(img) = &self.image {
            return self
                .photo
                .as_ref()
                .and_then(|p| p.place(img.zoom))
                .unwrap_or_else(|| img.place());
        }
        if let Some(p) = self.pages()
            && let Some(book) = p.source.docx()
        {
            return Place {
                unit: 2,
                col: match p.goal {
                    Some(crate::vector::pages::Goal::Page(n)) => n.min(4999),
                    _ => p.index,
                },
                line: book.line(p.index),
                ..Default::default()
            };
        }
        let unit = self.reader.as_ref().map_or(0, |r| r.current);
        if let Some(layout) = self.formatting() {
            let p = self.paragraph_pos(Pos::start(self.top.line));
            let base = self.reader.as_ref().unwrap().start(unit).row;
            if p.line < base {
                // A short final chapter can share the last screen with
                // the previous chapter even after an explicit jump.
                return Place {
                    unit,
                    ..Default::default()
                };
            }
            let (col, after) = layout
                .restore
                .unwrap_or_else(|| (p.col, layout.line(self.top.line).map_or(0, |l| l.after)));
            Place {
                unit: if self.is_word() { 1 } else { unit },
                line: layout.origin(p.line) - base,
                col,
                after,
            }
        } else {
            Place {
                unit: if self.is_word() { 1 } else { unit },
                line: if self.is_word() {
                    self.top.line
                } else {
                    self.cursor.line
                },
                ..Default::default()
            }
        }
    }
    pub fn set_place(&mut self, mut place: Place) {
        use crate::vector::pages::Goal;
        if self.is_word() && matches!(place.unit, 1 | 2) {
            let page = place.unit == 2;
            let goal = if page {
                Goal::Page(place.col.min(4999))
            } else {
                Goal::Line(place.line)
            };
            if let Some(v) = self.vector.as_mut()
                && let Some(p) = v.pages.as_mut()
            {
                p.auto = false;
                p.automatic = false;
                p.clear();
                v.visible = page;
                if page {
                    self.page_goal(goal);
                    return;
                }
            } else {
                self.restore_word = Some(goal);
            }
            place.unit = 0;
            if page {
                place.col = 0;
                place.after = 0;
            }
        }
        if let Some(img) = &mut self.image {
            if let Some(p) = &mut self.photo {
                std::sync::Arc::make_mut(img).fit(p.restore(place));
            } else {
                std::sync::Arc::make_mut(img).restore(place);
            }
            return;
        }
        if self.pages().is_some_and(|p| p.source.docx().is_some()) {
            self.page_goal(crate::vector::pages::Goal::Line(place.line));
            return;
        }
        if self
            .reader
            .as_ref()
            .is_some_and(|r| r.current != place.unit)
        {
            self.set_part(place.unit)
        }
        let mut pos = Pos::start(place.line);
        if let Some(r) = self.reader.as_mut().filter(|r| !r.show_listing) {
            let base = r.start(r.current).row;
            let line = if r.continuous() {
                place.line.min(r.parts[r.current].body.lines() - 1)
            } else {
                place.line
            };
            let part = r.view_mut();
            if let Some(layout) = part.formatted.as_mut() {
                let p = Pos::new(base + layout.source_row(line), place.col);
                pos = layout.after(
                    layout.position(&self.buffer, part.body.offset(p)),
                    place.after,
                );
                if layout.initial() {
                    layout.restore = Some((pos.col, place.after));
                }
            }
        }
        self.goto_text(pos);
        if self.reader.is_some() {
            self.top.line = self.cursor.line;
            self.top.segment = 0
        }
    }
    pub fn seek_reading(&mut self, position: usize) {
        if self.pages().is_some_and(|p| p.source.docx().is_some()) {
            self.page_goal(crate::vector::pages::Goal::Page(position));
        } else if self.unit().is_some() {
            self.set_part(position)
        } else {
            self.goto_text(self.display_pos(Pos::start(position)));
            if self.reader.is_some() {
                self.top.line = self.cursor.line;
                self.top.segment = 0
            }
        }
    }
    pub fn is_rtf(&self) -> bool {
        self.path
            .as_deref()
            .and_then(Path::extension)
            .is_some_and(|s| s.eq_ignore_ascii_case("rtf"))
    }
    fn reader_nav(&mut self, nav: Nav, extend: bool, ctrl: bool, v: Viewport) {
        use Nav::*;
        let page = v.height as isize;
        if !extend {
            // Plain motion scrolls the window, leaving the highlighted
            // passage available for copying even after it scrolls away.
            let delta = match nav {
                Up => -1,
                Down => 1,
                PageUp => -page,
                PageDown => page,
                Home => -(self.top.line as isize),
                End => self.buffer.lines() as isize,
                _ => return,
            };
            self.scroll(delta, v);
            return;
        }
        let p = self.cursor;
        let dest = match nav {
            Left => self.buffer.left(p),
            Right => self.buffer.right(p),
            Home if ctrl => Pos::ZERO,
            End if ctrl => self.buffer.end(),
            Home => Pos::start(p.line),
            End => self.buffer.eol(p.line),
            Up | Down | PageUp | PageDown => {
                let count = if matches!(nav, PageUp | PageDown) {
                    v.height
                } else {
                    1
                };
                let mut pos = p;
                for _ in 0..count {
                    let line = if matches!(nav, Up | PageUp) {
                        pos.line.saturating_sub(1)
                    } else {
                        pos.line + 1
                    };
                    let next = self.buffer.clamp(Pos::new(line, pos.col));
                    if next == pos {
                        break;
                    }
                    pos = next;
                }
                pos
            }
            _ => return,
        };
        self.select(self.anchor.unwrap_or(p), dest);
        self.reveal_reader(v);
    }
}

impl Editor {
    pub(super) fn reader_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let d = self.doc();
        if matches!(key, Key::Alt('t' | 'T')) && d.reader.is_none() && d.is_rtf() {
            self.status = match self.doc_mut().show_rtf() {
                Ok(()) => "Formatted view".into(),
                Err(msg) => msg.into(),
            };
            self.ensure_visible();
            return Some(vec![]);
        }
        let r = d.reader.as_ref()?;
        match key {
            Key::Nav(nav, mods)
                if d.pdf_text()
                    && !mods.shift
                    && matches!(
                        nav,
                        Nav::Up | Nav::Down | Nav::PageUp | Nav::PageDown | Nav::Home | Nav::End
                    ) =>
            {
                let v = self.layout().view;
                let d = self.doc_mut();
                let page = v.height.max(1) as isize;
                match nav {
                    Nav::Home => {
                        d.set_part(0);
                        d.scroll(0, v);
                    }
                    Nav::End => d.scroll(isize::MAX, v),
                    Nav::Up => d.scroll(-1, v),
                    Nav::Down => d.scroll(1, v),
                    Nav::PageUp => d.scroll(-page, v),
                    _ => d.scroll(page, v),
                }
                return Some(vec![]);
            }
            Key::Nav(nav, mods) if d.laid_out() && !matches!(nav, Nav::Insert | Nav::Delete) => {
                let v = self.layout().view;
                self.doc_mut().reader_nav(*nav, mods.shift, mods.ctrl, v);
                return Some(vec![]);
            }
            Key::Char(' ') if d.laid_out() => {
                let v = self.layout().view;
                self.doc_mut().scroll(v.height as isize, v);
                return Some(vec![]);
            }
            Key::Ctrl('c')
                if (d.laid_out() || r.kind == Kind::Pdf && !r.show_listing)
                    && d.selection().is_none() =>
            {
                self.status = "Nothing selected — drag over the text to select it".into();
                return Some(vec![]);
            }
            Key::Char(_)
            | Key::Enter
            | Key::ModEnter
            | Key::Tab
            | Key::BackTab
            | Key::Nav(Nav::Delete, _)
            | Key::Backspace
            | Key::Paste(_)
            | Key::Truncated(_)
                if d.is_rtf_preview() =>
            {
                self.status = "Formatted view is read-only — Alt+T edits the RTF markup".into();
                return Some(vec![]);
            }
            Key::Ctrl('z' | 'y') if r.markup.is_some() => {
                let redo = *key == Key::Ctrl('y');
                self.status = if self.doc_mut().undo(redo) {
                    if self.doc().is_rtf_preview() {
                        "Formatted view"
                    } else {
                        "RTF markup"
                    }
                } else if redo {
                    "Nothing to redo"
                } else {
                    "Nothing to undo"
                }
                .into();
            }
            Key::Alt('t' | 'T') => {
                let d = self.doc_mut();
                let reader = d.reader.as_mut().unwrap();
                if reader.markup.is_some() {
                    d.leave_rtf();
                    self.status = "RTF markup".into()
                } else if reader.listing.is_some() {
                    reader.show_listing = !reader.show_listing;
                    let i = reader.current;
                    d.set_part(i)
                }
            }
            Key::Char(c @ ('[' | ']' | 'n' | 'p'))
                if d.unit().is_some()
                    && (matches!(c, '[' | ']') || matches!(r.kind, Kind::Epub | Kind::Pdf)) =>
            {
                let i = if matches!(c, ']' | 'n') {
                    (r.current + 1).min(r.parts.len() - 1)
                } else if (r.kind == Kind::Epub && d.top.line > d.chapter_start(r.current).line)
                    || (r.kind == Kind::Pdf && d.top != Default::default())
                {
                    r.current
                } else {
                    r.current.saturating_sub(1)
                };
                self.push_navigation();
                self.doc_mut().set_part(i);
                let r = self.doc().reader.as_ref().unwrap();
                self.status = if r.kind == Kind::Epub {
                    r.parts[i].title.clone()
                } else {
                    String::new()
                };
            }
            Key::Ctrl('g' | 'l') if d.unit().is_some() => {
                let unit = d.unit().unwrap();
                self.dialog = Some(
                    Dialog::new(
                        DialogKind::GoTo,
                        &format!("Go to {unit}"),
                        "",
                        &["Go", "Cancel"],
                    )
                    .field(&format!("{unit}:"), ""),
                )
            }
            // The Find menu only offers Go To for readers with a unit.
            // Do not fall through to the editable buffer's line dialog.
            Key::Ctrl('g' | 'l') => {}
            Key::Nav(nav @ (Nav::PageDown | Nav::PageUp), m)
                if !m.ctrl && !m.shift && d.table.is_none() =>
            {
                let v = self.layout().view;
                let delta = if *nav == Nav::PageDown {
                    v.height as isize
                } else {
                    -(v.height as isize)
                };
                let row = d.step_row(d.row_at(d.cursor, v), delta, v);
                let dest = d.pos_in_row(row, 0, v);
                let d = self.doc_mut();
                d.move_to(dest, false);
                d.top = row;
                self.status.clear();
            }
            Key::Ctrl('s') if r.markup.is_none() => {
                self.status = "Read-only — use Save As to export a copy".into()
            }
            _ => return None,
        }
        self.ensure_visible();
        Some(vec![])
    }
}
