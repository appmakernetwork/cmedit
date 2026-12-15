//! Read-only document projections share movement, selection, search and copy
//! with text. Binary origins can only export a separate text or CSV file.
use super::{Editor, Effect};
use crate::{
    buffer::Pos,
    dialog::{Dialog, Kind as DialogKind},
    document::{Document, Format, Place},
    formats::{Kind, Reader},
    input::{Key, Nav},
};
use std::path::Path;

impl Document {
    pub fn reader(reader: Reader) -> Self {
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
            let (top, cursor) = (self.top, self.cursor);
            self.leave_rtf();
            // A malformed or oversized edit is always recoverable as source.
            if self.show_rtf().is_ok() {
                self.cursor = self.buffer.clamp(cursor);
                self.top.line = top.line.min(self.buffer.lines() - 1);
            }
        }
        result
    }

    pub fn set_part(&mut self, index: usize) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        let old = reader.current;
        reader.current = index.min(reader.parts.len() - 1);
        self.buffer = reader.body().clone();
        let next = reader.sheet().then_some(reader.current);
        self.table = reader
            .sheets
            .as_mut()
            .and_then(|s| s.switch(old, self.table.take(), next, &self.buffer));
        self.cursor = self
            .table
            .as_ref()
            .map_or(Pos::ZERO, |t| t.text_position(&self.buffer));
        self.anchor = None;
        self.top = Default::default();
        self.left = 0;
        self.desired = 0;
        self.revision += 1;
        if let Some(view) = self.vector.as_mut().filter(|v| v.pages.is_some()) {
            view.switch_page(reader.current, self.revision)
        }
        self.mark_saved()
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
                unit: 0,
                line: book.line(p.index),
            };
        }
        Place {
            unit: self.reader.as_ref().map_or(0, |r| r.current),
            line: self.cursor.line,
        }
    }
    pub fn set_place(&mut self, place: Place) {
        if let Some(img) = &mut self.image {
            if let Some(p) = &mut self.photo {
                std::sync::Arc::make_mut(img).fit(p.restore(place));
            } else {
                std::sync::Arc::make_mut(img).restore(place);
            }
            return;
        }
        if self
            .reader
            .as_ref()
            .is_some_and(|r| r.current != place.unit)
        {
            self.set_part(place.unit)
        }
        self.goto_text(Pos::start(place.line));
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
            self.goto_text(Pos::start(position));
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
            Key::Char(c @ ('[' | ']')) if d.unit().is_some() => {
                let i = if *c == ']' {
                    (r.current + 1).min(r.parts.len() - 1)
                } else {
                    r.current.saturating_sub(1)
                };
                self.push_navigation();
                self.doc_mut().set_part(i);
                self.status.clear();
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
