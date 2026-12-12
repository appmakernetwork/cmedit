//! Read-only document projections share movement, selection, search and copy
//! with text. Binary origins can only export a separate text or CSV file.
use super::{Editor, Effect};
use crate::{
    buffer::Pos,
    dialog::{Dialog, Kind as DialogKind},
    document::{Document, Format, Place},
    formats::{Kind, Reader},
    input::{Button, Key, Nav},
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
        if self.modified() {
            return Err("Save markup before entering formatted view");
        }
        let part = crate::formats::rtf::read(&self.buffer.text())?;
        let mut reader = Reader::new(Kind::Rtf, vec![part]);
        let mut original = std::mem::take(self);
        let (id, path, stamp) = (original.id, original.path.clone(), original.stamp);
        let bookmarks = std::mem::take(&mut original.bookmarks);
        reader.markup = Some(Box::new(original));
        *self = Self::reader(reader);
        self.path = path;
        self.stamp = stamp;
        self.id = id;
        self.bookmarks = bookmarks;
        Ok(())
    }

    pub fn set_part(&mut self, index: usize) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        reader.current = index.min(reader.parts.len() - 1);
        self.buffer = reader.body().clone();
        self.table = if reader.sheet() {
            crate::csv::Table::build(&self.buffer, ',').ok()
        } else {
            None
        };
        self.cursor = Pos::ZERO;
        self.anchor = None;
        self.top = Default::default();
        self.left = 0;
        self.desired = 0;
        self.revision += 1;
        self.mark_saved()
    }

    pub fn unit(&self) -> Option<&'static str> {
        self.reader
            .as_ref()
            .filter(|r| !r.show_listing)
            .and_then(|r| r.kind.unit())
    }
    pub fn reading_position(&self) -> Place {
        if let Some(img) = &self.image {
            return img.place();
        }
        Place {
            unit: self.reader.as_ref().map_or(0, |r| r.current),
            line: self.cursor.line,
        }
    }
    pub fn set_place(&mut self, place: Place) {
        if let Some(img) = &mut self.image {
            std::sync::Arc::make_mut(img).restore(place);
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
        if self.unit().is_some() {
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
        if r.kind == Kind::Pdf && matches!(key, Key::Alt('t' | 'T')) {
            let d = self.doc_mut();
            let r = d.reader.as_mut().unwrap();
            r.thumbnail = !r.thumbnail;
            d.anchor = None;
            self.status = if r.thumbnail {
                "Text layout thumbnail".into()
            } else {
                "Reading view".into()
            };
            return Some(vec![]);
        }
        if r.thumbnail {
            let page = match key {
                Key::Nav(Nav::Home, _) => Some(0),
                Key::Nav(Nav::End, _) => Some(r.parts.len() - 1),
                Key::Nav(Nav::PageDown | Nav::Right | Nav::Down, _) | Key::Char(' ' | ']') => {
                    Some(r.current + 1)
                }
                Key::Nav(Nav::PageUp | Nav::Left | Nav::Up, _) | Key::Char('[') => {
                    Some(r.current.saturating_sub(1))
                }
                Key::Mouse(m) if m.button == Button::WheelDown => Some(r.current + 1),
                Key::Mouse(m) if m.button == Button::WheelUp => Some(r.current.saturating_sub(1)),
                Key::Mouse(m) if m.y != 0 => return Some(vec![]),
                _ => None,
            };
            if let Some(i) = page {
                self.push_navigation();
                self.doc_mut().set_part(i);
                return Some(vec![]);
            }
        }
        match key {
            Key::Alt('t' | 'T') => {
                let d = self.doc_mut();
                let reader = d.reader.as_mut().unwrap();
                if let Some(mut markup) = reader.markup.take() {
                    markup.id = d.id;
                    markup.path = d.path.clone();
                    markup.bookmarks = std::mem::take(&mut d.bookmarks);
                    *d = *markup;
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
            Key::Ctrl('s') => self.status = "Read-only — use Save As to export a copy".into(),
            _ => return None,
        }
        self.ensure_visible();
        Some(vec![])
    }
}
