//! Everything that belongs to one open text document, including its viewport.
mod animation;
mod pdf;
pub(crate) mod photo;
use crate::{
    buffer::{Buffer, Pos, WrapQuery},
    config::Config,
    input::{Mods, Nav},
};
pub(crate) use animation::Animation;
use std::{
    collections::{BTreeSet, VecDeque},
    path::PathBuf,
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Eol {
    #[default]
    Lf,
    CrLf,
    Cr,
}

impl Eol {
    pub fn detect(text: &str) -> Self {
        if text.contains("\r\n") {
            Self::CrLf
        } else if text.contains('\r') {
            Self::Cr
        } else {
            Self::Lf
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub eol: Eol,
    pub bom: bool,
    pub final_newline: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            eol: Eol::Lf,
            bom: false,
            final_newline: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp {
    pub modified: SystemTime,
    pub len: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum RowChange {
    Edit(crate::csv::Cell, Option<crate::csv::CellIndex>),
    Splice(usize),
}
#[derive(Clone)]
struct Snapshot {
    reload: Option<Format>,
    cell_row: Option<RowChange>,
    cell: Option<crate::csv::Cell>,
    buffer: Buffer,
    cursor: Pos,
    anchor: Option<Pos>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Edit {
    #[default]
    None,
    Type,
    Delete,
    MoveLine,
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Row {
    pub line: usize,
    pub segment: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub width: usize,
    pub height: usize,
    pub tab: usize,
    pub wrap: bool,
}

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Debug, Default)]
pub struct Place {
    pub unit: usize,
    pub line: usize,
    /// Source character at the start of a soft row and optional separator
    /// below it (a page rule, a paragraph gap, or both).
    pub col: usize,
    pub after: u8,
}
impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.unit, self.line)?;
        if self.col > 0 || self.after > 0 {
            write!(f, ":{}:{}", self.col, self.after)?;
        }
        Ok(())
    }
}

impl Place {
    pub fn parse(s: &str) -> Option<Self> {
        let (unit, line) = s.split_once(':').unwrap_or(("0", s));
        let mut fields = line.split(':');
        let line = fields.next()?.parse().ok()?;
        let (col, after) = match fields.next() {
            None => (0, 0),
            Some(col) => (col.parse().ok()?, fields.next()?.parse().ok()?),
        };
        let place = Self {
            unit: unit.parse().ok()?,
            line,
            col,
            after,
        };
        (place.unit < 100_000
            && place.line < usize::MAX
            && col <= 32 * 1024 * 1024
            && after <= 2
            && fields.next().is_none())
        .then_some(place)
    }
}

/// Documents owned by the editor have labels and syntax, but no on-disk
/// identity. Never interpret a label as a filesystem path when saving.
#[derive(Default)]
pub(crate) enum Generated {
    #[default]
    None,
    Manual,
    Activity(Box<[crate::terminal::report::Line]>),
    Commands,
}
pub struct Document {
    pub id: u64,
    recovered: bool,
    pub from_snapshot: bool,
    // The on-disk version shown by "As You Left Them". Kept on the
    // source document only, independently of the session's old stamp.
    snapshot_disk: Option<Stamp>,
    pub path: Option<PathBuf>,
    pub label: Option<String>,
    // A virtual document never uses a filesystem path for its identity.
    pub(crate) generated: Generated,
    pub stamp: Option<Stamp>,
    pub(crate) disk_changed: bool,
    pub buffer: Buffer,
    pub folder: Option<Box<crate::folder::Folder>>,
    pub table: Option<crate::csv::Table>,
    // Retain the spelling baseline across a round trip through source view.
    // A deliberate text edit establishes new spellings on the next Alt+T.
    source_quotes: Option<Box<crate::csv::Spelling>>,
    pub picture: Option<Box<crate::picture::Picture>>,
    pub vector: Option<Box<crate::vector::view::View>>,
    pub image_drag: Option<(crate::vector::Point, crate::vector::Point)>,
    pub image: Option<std::sync::Arc<crate::formats::image::Image>>,
    pub(crate) image_warning: Option<&'static str>,
    pub(crate) animation: Option<Box<Animation>>,
    pub(crate) photo: Option<Box<photo::Photo>>,
    pub pager: Option<crate::pager::Pager>,
    pub reader: Option<crate::formats::Reader>,
    pdf_index: Option<Box<pdf::Index>>,
    pub(crate) restore_word: Option<crate::vector::pages::Goal>,
    pub cursor: Pos,
    pub anchor: Option<Pos>,
    pub desired: usize,
    pub top: Row,
    pub left: usize,
    pub scroll_px: usize,
    pub readonly: bool,
    pub overwrite: bool,
    pub format: Format,
    pub bookmarks: BTreeSet<Place>,
    pub revision: u64,
    table_revisions: u64,
    saved: Buffer,
    saved_format: Format,
    undo: VecDeque<Snapshot>,
    redo: VecDeque<Snapshot>,
    pub(crate) discarded_large_redo: bool,
    last: Edit,
}

impl Default for Document {
    fn default() -> Self {
        Self::new(Buffer::default(), Format::default())
    }
}

const UNDO_LIMIT: usize = 1000;
const LARGE_TEXT: usize = 512 * 1024;
fn push(history: &mut VecDeque<Snapshot>, s: Snapshot) {
    push_with_limit(history, s, UNDO_LIMIT);
}
pub(crate) fn push_with_limit<T>(history: &mut VecDeque<T>, value: T, limit: usize) {
    if limit == 0 {
        return;
    }
    if history.len() >= limit {
        history.pop_front();
    }
    history.push_back(value);
}

impl Document {
    pub fn new(buffer: Buffer, format: Format) -> Self {
        Self {
            id: 1,
            recovered: false,
            from_snapshot: false,
            snapshot_disk: None,
            path: None,
            label: None,
            generated: Generated::None,
            stamp: None,
            disk_changed: false,
            saved: buffer.clone(),
            folder: None,
            table: None,
            source_quotes: None,
            image_drag: None,
            image: None,
            image_warning: None,
            animation: None,
            photo: None,
            vector: None,
            picture: None,
            pager: None,
            reader: None,
            pdf_index: None,
            restore_word: None,
            buffer,
            cursor: Pos::ZERO,
            anchor: None,
            desired: 0,
            top: Row::default(),
            left: 0,
            scroll_px: 0,
            readonly: false,
            overwrite: false,
            format,
            saved_format: format,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            discarded_large_redo: false,
            last: Edit::None,
            bookmarks: BTreeSet::new(),
            revision: 0,
            table_revisions: 0,
        }
    }
    pub(crate) fn syntax_path(&self) -> Option<&std::path::Path> {
        self.path.as_deref().or_else(|| match self.generated {
            Generated::None => None,
            Generated::Activity(_) => Some(std::path::Path::new(crate::terminal::report::URI)),
            _ => self.label.as_deref().map(std::path::Path::new),
        })
    }
    pub fn is_activity(&self) -> bool {
        self.pager.is_none() && matches!(self.generated, Generated::Activity(_))
    }
    /// The live terminal report and its unsaved CSV projection may
    /// include private command lines. Only a user-named file belongs in
    /// session storage. Ordinary unnamed edits still get crash recovery.
    pub(crate) fn journalable(&self) -> bool {
        self.can_journal_text() && self.modified()
    }
    /// Return only the text that could be written back to a file.
    /// A read-only reader keeps its laid-out projection in `buffer` for
    /// navigation. Binary containers have no underlying text buffer.
    pub fn source_buffer(&self) -> Option<&Buffer> {
        let d = self.source_document();
        (d.image.is_none() && d.pager.is_none() && d.folder.is_none() && d.reader.is_none())
            .then_some(&d.buffer)
    }
    pub(crate) fn can_journal_text(&self) -> bool {
        self.source_buffer().is_some() && matches!(self.generated, Generated::None)
    }
    pub fn name(&self) -> String {
        if let Some(folder) = &self.folder {
            return format!(
                "{}/",
                folder.dir.file_name().unwrap_or_default().to_string_lossy()
            );
        }
        self.path.as_ref().and_then(|p| p.file_name()).map_or_else(
            || self.label.clone().unwrap_or_else(|| "untitled".into()),
            |s| s.to_string_lossy().into_owned(),
        )
    }
    #[cfg(test)]
    pub(crate) fn saved_buffer(&self) -> &Buffer {
        &self.saved
    }
    pub fn modified(&self) -> bool {
        if self.is_rtf_preview() {
            return self.source_document().modified();
        }
        self.picture.as_ref().is_some_and(|p| p.modified())
            || self.recovered
            || self.format != self.saved_format
            || self.buffer != self.saved
    }
    /// A label is a draft until placed. A close or quit still has to
    /// protect a nonempty draft (and a deletion being edited).
    pub(crate) fn needs_save(&self) -> bool {
        self.modified()
            || self.picture.as_ref().is_some_and(|p| {
                p.text
                    .as_ref()
                    .is_some_and(|t| !t.text.is_empty() || p.replacing.is_some())
            })
    }
    pub(crate) fn batch_dirty(&self) -> bool {
        !self.source_document().readonly
            && self.source_buffer().is_some()
            && self.path.is_some()
            && self.modified()
    }
    pub fn mark_saved(&mut self) {
        self.disk_changed = false;
        self.source_quotes = None;
        self.recovered = false;
        self.from_snapshot = false;
        self.snapshot_disk = None;
        if let Some(t) = &mut self.table {
            t.spelling = t.save_spelling(&self.buffer);
        }
        self.saved = self.buffer.clone();
        self.saved_format = self.format;
        self.last = Edit::None;
    }
    /// Resizing a read-only projection is not a file change. Preserve the
    /// source revision, recovery flags and external modification notice.
    pub(crate) fn accept_projection(&mut self) {
        debug_assert!(self.reader.is_some() && self.readonly);
        self.saved = self.buffer.clone();
    }
    #[cfg(test)]
    pub(crate) fn reload_markers(&self) -> (bool, bool) {
        (
            self.undo.iter().any(|s| s.reload.is_some()),
            self.redo.iter().any(|s| s.reload.is_some()),
        )
    }
    pub fn history_depths(&self) -> (usize, usize) {
        if self.is_rtf_preview() {
            return self.source_document().history_depths();
        }
        (self.undo.len(), self.redo.len())
    }
    // Inspect bounded history only when disposing of the document. A
    // large paste can be invisible on screen but still available to Undo.
    pub(crate) fn has_large_storage(&self) -> bool {
        self.buffer.bytes() >= LARGE_TEXT
            || self.saved.bytes() >= LARGE_TEXT
            || self.discarded_large_redo
            // A tiny archive may contain many separately allocated parts.
            || self.reader.is_some()
            || self.pager.is_some()
            || self.table.as_ref().is_some_and(|t| t.rows() >= 4096)
            || self.folder.as_ref().is_some_and(|f| f.entries.len() >= 4096)
            || self.animation.is_some()
            || self.image.as_ref().is_some_and(|im| im.pixels.len() >= 256 * 1024)
            || self.vector.as_ref().is_some_and(|view| {
                view.scene_bytes >= 1024 * 1024
                    || view.pixels.as_ref().is_some_and(|p| p.image.pixels.len() >= 256 * 1024)
            })
            || self.undo.iter().chain(&self.redo).any(|s| s.buffer.bytes() >= LARGE_TEXT)
    }

    fn discard_redo(&mut self) {
        // Undo retains a paste for Redo. A new edit can release it even
        // if no frame ever showed the intermediate, undone state.
        if !self.redo.is_empty() {
            self.discarded_large_redo |= self
                .redo
                .iter()
                .any(|s| s.buffer.bytes().saturating_sub(self.buffer.bytes()) >= LARGE_TEXT);
            self.redo.clear();
        }
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            reload: None,
            cell_row: None,
            cell: self.table.as_ref().map(|t| t.current),
            buffer: self.buffer.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        }
    }
    pub fn begin(&mut self, kind: Edit) {
        self.source_quotes = None;
        self.commit_table_edit();
        if kind != self.last || !matches!(kind, Edit::Type | Edit::Delete | Edit::MoveLine) {
            let s = self.snapshot();
            push(&mut self.undo, s);
        }
        self.discard_redo();
        self.last = kind;
        self.revision += 1;
    }
    pub fn undo(&mut self, redo: bool) -> bool {
        if self.is_rtf_preview() {
            return self.change_source(|d| d.undo(redo));
        }
        self.commit_table_edit();
        let change = if redo {
            self.redo.pop_back()
        } else {
            self.undo.pop_back()
        };
        let Some(s) = change else { return false };
        self.source_quotes = None;
        let mut now = self.snapshot();
        now.cell_row = match s.cell_row {
            Some(RowChange::Edit(cell, _)) => Some(RowChange::Edit(
                cell,
                self.table.as_ref().and_then(|t| t.index_at(cell)),
            )),
            other => other,
        };
        if let Some(format) = s.reload {
            now.reload = Some(self.format);
            self.format = format;
        }
        push(if redo { &mut self.undo } else { &mut self.redo }, now);
        self.buffer = s.buffer;
        self.cursor = self.buffer.clamp(s.cursor);
        self.anchor = s.anchor;
        if let Some(mut t) = self.table.take() {
            let current = t.current;
            let updated = match s.cell_row {
                Some(RowChange::Edit(cell, index)) if cell.row < t.rows() => {
                    t.restore_index(&self.buffer, cell, index).is_ok()
                }
                Some(RowChange::Splice(row)) => t.splice_row(&self.buffer, row).is_ok(),
                _ => false,
            };
            if updated {
                t.goto_text(&self.buffer, self.cursor);
                self.table = Some(t);
            } else {
                let _ = self.open_table();
                if s.cell.is_some()
                    && s.reload.is_none()
                    && let Some(next) = &mut self.table
                {
                    next.spelling = t.spelling.take();
                }
            }
            if let Some(table) = &mut self.table {
                if s.cell.is_some() {
                    // Table history changes the grid under the current
                    // cursor. Clamp it only if its row or column vanished.
                    table.current = current;
                    table.clamp();
                }
                self.cursor = table.text_position(&self.buffer);
            }
        }
        self.last = Edit::None;
        self.revision += 1;
        true
    }
    pub fn selection(&self) -> Option<(Pos, Pos)> {
        let a = self.anchor?;
        let b = self.cursor;
        (a != b).then_some((a.min(b), a.max(b)))
    }
    pub fn select(&mut self, start: Pos, end: Pos) {
        if let Some(idx) = self.pdf_index.as_mut() {
            idx.all = false;
        }
        self.anchor = Some(self.buffer.clamp(start));
        self.cursor = self.buffer.clamp(end);
        self.last = Edit::None;
    }
    pub fn select_all(&mut self) {
        self.select(Pos::ZERO, self.buffer.end());
        if let Some(idx) = self.pdf_index.as_mut() {
            idx.all = true;
        }
    }
    pub fn clipboard_text(&self) -> String {
        let mut text = String::new();
        self.copy_clipboard(&mut text)
            .expect("clipboard allocation");
        text
    }

    pub(crate) fn copy_clipboard(
        &self,
        dest: &mut String,
    ) -> Result<(), std::collections::TryReserveError> {
        if self.pdf_all()
            && let Some(r) = &self.reader
        {
            let mut text = String::new();
            r.visit_export(|s| {
                text.try_reserve(s.len())?;
                text.push_str(s);
                Ok::<_, std::collections::TryReserveError>(())
            })?;
            *dest = text;
            return Ok(());
        }
        if let Some((a, b)) = self.selection() {
            self.buffer.copy_into(a, b, dest, false)
        } else {
            let line = self.cursor.line;
            self.buffer
                .copy_into(Pos::start(line), self.buffer.eol(line), dest, true)
        }
    }
    pub fn move_to(&mut self, p: Pos, extend: bool) {
        if let Some(idx) = self.pdf_index.as_mut() {
            idx.all = false;
        }
        let old = self.cursor;
        self.cursor = self.buffer.clamp(p);
        let anchor = self.anchor.unwrap_or(old);
        self.anchor = (extend && anchor != self.cursor).then_some(anchor);
        self.last = Edit::None;
    }
    pub fn display(&self, p: Pos, tab: usize) -> usize {
        self.buffer.display(p, tab)
    }
    pub fn column(&self, line: usize, target: usize, tab: usize) -> usize {
        self.buffer.column(line, target, tab)
    }
    pub fn row_at(&self, p: Pos, v: Viewport) -> Row {
        let segment = if v.wrap {
            self.buffer
                .wrapped(p.line, v.tab, v.width, WrapQuery::Column(p.col))
                .index
        } else {
            0
        };
        Row {
            line: p.line,
            segment,
        }
    }
    pub fn row_bounds(&self, r: Row, v: Viewport) -> (usize, usize) {
        if !v.wrap {
            return (0, self.buffer.len(r.line));
        }
        let span = self
            .buffer
            .wrapped(r.line, v.tab, v.width, WrapQuery::Row(r.segment));
        (span.start, span.end)
    }
    pub fn step_row(&self, r: Row, delta: isize, v: Viewport) -> Row {
        if !v.wrap {
            return Row {
                line: r
                    .line
                    .saturating_add_signed(delta)
                    .min(self.buffer.lines() - 1),
                segment: 0,
            };
        }
        let mut row = r;
        for _ in 0..delta.unsigned_abs() {
            if delta < 0 {
                if row.segment > 0 {
                    row.segment -= 1
                } else if row.line > 0 {
                    row.line -= 1;
                    row.segment = self.row_at(self.buffer.eol(row.line), v).segment
                } else {
                    break;
                }
            } else if self.row_bounds(row, v).1 < self.buffer.len(row.line) {
                row.segment += 1
            } else if row.line + 1 < self.buffer.lines() {
                row.line += 1;
                row.segment = 0
            } else {
                break;
            }
        }
        row
    }
    pub fn row_x(&self, r: Row, v: Viewport) -> usize {
        if !v.wrap {
            return self.left;
        }
        self.buffer
            .wrapped(r.line, v.tab, v.width, WrapQuery::Row(r.segment))
            .x
    }
    pub fn pos_in_row(&self, r: Row, x: usize, v: Viewport) -> Pos {
        let (a, b) = self.row_bounds(r, v);
        let x = x.saturating_sub(
            self.formatted_line(r.line)
                .map_or(0, |l| usize::from(l.pad)),
        );
        let col = self.column(r.line, x + self.row_x(r, v), v.tab).clamp(a, b);
        Pos::new(r.line, col)
    }
    fn visual_column(&self, v: Viewport) -> usize {
        let x = self.display(self.cursor, v.tab);
        if v.wrap {
            x.saturating_sub(self.row_x(self.row_at(self.cursor, v), v))
        } else {
            x
        }
    }
    pub fn update_desired(&mut self, v: Viewport) {
        if self.pager.is_none() {
            self.desired = self.visual_column(v);
        }
    }
    pub fn ensure_visible(&mut self, v: Viewport) {
        if self.laid_out() {
            self.left = 0;
            self.scroll(0, v);
            return;
        }
        if let Some(p) = &self.pager {
            self.cursor.line = self.cursor.line.min(p.total - 1);
            self.top.line = self
                .top
                .line
                .clamp(
                    (self.cursor.line + 1).saturating_sub(v.height),
                    self.cursor.line,
                )
                .min(p.total.saturating_sub(v.height));
            return;
        }
        if !v.wrap {
            self.top.segment = 0;
            self.top.line = self.top.line.clamp(
                (self.cursor.line + 1).saturating_sub(v.height),
                self.cursor.line,
            );
            let display = self.display(self.cursor, v.tab);
            self.left = self
                .left
                .clamp((display + 1).saturating_sub(v.width), display);
        } else {
            self.left = 0;
            let row = self.row_at(self.cursor, v);
            let above = v.height.saturating_sub(1);
            // Keep the caret visible even when one logical line spans
            // several screens. A wheel gesture can start inside that line.
            if self.top.line == row.line || row.segment >= above {
                let segment = if self.top.line == row.line {
                    self.top.segment.min(row.segment)
                } else {
                    0
                };
                self.top = Row {
                    line: row.line,
                    segment: segment.max(row.segment.saturating_sub(above)),
                };
                return;
            }

            // Fit whole preceding lines as in ensureVisibleWrap. Asking
            // for at most the available rows also bounds the lookahead
            // when the previous line is a multi-megabyte paragraph.
            let mut first = row.line;
            let mut room = above - row.segment;
            while first > self.top.line && room != 0 {
                let prev = self
                    .buffer
                    .wrapped(first - 1, v.tab, v.width, WrapQuery::Row(room - 1));
                if prev.end < self.buffer.len(first - 1) {
                    break;
                }
                room -= prev.index + 1;
                first -= 1;
            }
            self.top = Row {
                line: first,
                segment: 0,
            };
        }
    }
    pub fn scroll(&mut self, delta: isize, v: Viewport) {
        if self.pdf_text() {
            self.fit_pdf(v);
            if let Some((_, offset)) = self.pdf_extent() {
                self.pdf_scroll_to(offset.saturating_add_signed(delta), v);
            }
            return;
        }
        let old = self.top;
        self.top = self.step_row(self.top, delta, v);
        if self.laid_out() {
            self.top.line = self
                .top
                .line
                .min(self.buffer.lines().saturating_sub(v.height));
            if old != self.top && delta != 0 {
                self.scrolled_reader();
            }
            return;
        }
        let row = self.row_at(self.cursor, v);
        let bottom = self.step_row(self.top, v.height as isize - 1, v);
        if row < self.top || row > bottom {
            let r = row.clamp(self.top, bottom);
            let (a, b) = self.row_bounds(r, v);
            self.cursor = Pos::new(r.line, self.cursor.col.clamp(a, b));
        }
    }
    /// Each step starts at the row containing the previous destination.
    /// Landing on a break can advance to the next visual row. At either
    /// document edge keep the exact character, including combining marks.
    fn move_wrapped(&self, delta: isize, v: Viewport) -> Pos {
        let mut p = self.cursor;
        for _ in 0..delta.unsigned_abs() {
            let row = self.row_at(p, v);
            let next = self.step_row(row, delta.signum(), v);
            if next == row {
                break;
            }
            let dest = self.pos_in_row(next, self.desired, v);
            if dest == p {
                break;
            }
            p = dest;
        }
        p
    }
    pub fn navigate(&mut self, key: Nav, m: Mods, v: Viewport) {
        use Nav::*;
        let p = self.cursor;
        let dest = match key {
            Left if m.ctrl => self.buffer.word_left(p),
            Right if m.ctrl => self.buffer.word_right(p),
            Left => self.buffer.left(p),
            Right => self.buffer.right(p),
            Home if m.ctrl => Pos::ZERO,
            End if m.ctrl => self.buffer.end(),
            Home => {
                let indent = self
                    .buffer
                    .chars_from(Pos::start(p.line))
                    .take_while(|c| c.is_whitespace())
                    .count();
                Pos::new(p.line, if p.col == indent { 0 } else { indent })
            }
            End => self.buffer.eol(p.line),
            Up | Down | PageUp | PageDown => {
                let n = if matches!(key, PageUp | PageDown) {
                    v.height.saturating_sub(1).max(1)
                } else {
                    1
                } as isize;
                let delta = if matches!(key, Up | PageUp) { -n } else { n };
                if m.ctrl {
                    // Ctrl+arrows scroll by source line. Wheel gestures
                    // can also move within a tall wrapped paragraph.
                    self.scroll(delta, Viewport { wrap: false, ..v });
                    return;
                }
                let dest = if v.wrap {
                    self.move_wrapped(delta, v)
                } else {
                    let row = self.step_row(self.row_at(p, v), delta, v);
                    Pos::new(row.line, self.column(row.line, self.desired, v.tab))
                };
                self.move_to(dest, m.shift);
                return;
            }
            _ => return,
        };
        self.move_to(dest, m.shift);
        self.update_desired(v);
    }
    pub fn insert(&mut self, s: &str, kind: Edit) {
        let selection = self.selection();
        let (a, b) = selection.unwrap_or((self.cursor, self.cursor));
        let overwrite = kind == Edit::Type
            && self.overwrite
            && selection.is_none()
            && b.col < self.buffer.len(b.line);
        self.begin(if selection.is_some() {
            Edit::Other
        } else {
            kind
        });
        let end = if overwrite { self.buffer.right(b) } else { b };
        self.cursor = self.buffer.replace(a, end, s);
        self.anchor = None;
    }
    pub(crate) fn paste(&mut self, text: String) -> Result<(), &'static str> {
        if text.len() < 128 * 1024 {
            self.insert(&text, Edit::Other);
        } else {
            let insert = Buffer::from_owned(text)?;
            let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
            self.begin(Edit::Other);
            self.cursor = self.buffer.splice(a, b, insert);
            self.anchor = None;
        }
        Ok(())
    }

    pub fn newline(&mut self, auto: bool) {
        let mut text = String::from("\n");
        if auto {
            let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
            let prefix = self.buffer.chars_from(Pos::start(a.line)).take(a.col);
            text.extend(
                prefix
                    .chain(self.buffer.chars_from(b))
                    .take_while(|c| c.is_whitespace()),
            );
        }
        self.insert(&text, Edit::Other)
    }
    pub fn delete(&mut self, left: bool, word: bool) {
        let selection = self.selection();
        let p = self.cursor;
        let (a, b) = selection.unwrap_or_else(|| {
            let dest = match (left, word) {
                (true, true) => self.buffer.word_left(p),
                (false, true) => self.buffer.word_right(p),
                (true, false) => self.buffer.left(p),
                (false, false) => self.buffer.right(p),
            };
            (dest, p)
        });
        self.begin(if selection.is_some() || word {
            Edit::Other
        } else {
            Edit::Delete
        });
        self.cursor = self.buffer.replace(a, b, "");
        self.anchor = None;
    }
    pub fn tab(&mut self, outdent: bool, spaces: bool, v: Viewport) {
        let tw = v.tab;
        if !outdent && self.selection().is_none() {
            if spaces {
                let x = self.visual_column(v);
                let n = tw - x % tw;
                // After a vertical scroll the new line can start to the
                // left of the viewport. Typing the first space would pan
                // there even if a whole tab stop is inserted at once.
                if !v.wrap {
                    self.left = self.left.min(x + 1);
                }
                for _ in 0..n {
                    self.insert(" ", Edit::Type)
                }
            } else {
                self.insert("\t", Edit::Type)
            }
            return;
        }
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        let pad = if spaces { " ".repeat(tw) } else { "\t".into() };
        self.begin(Edit::Other);
        for line in a.line..=b.line {
            let start = Pos::start(line);
            if outdent {
                let n = match self.buffer.chars_from(start).next() {
                    Some('\t') => 1,
                    _ => self
                        .buffer
                        .chars_from(start)
                        .take(tw)
                        .take_while(|&c| c == ' ')
                        .count(),
                };
                self.buffer.replace(start, Pos::new(line, n), "");
            } else {
                self.buffer.replace(start, start, &pad);
            }
        }
        let adjust = |p: Pos| {
            if outdent {
                self.buffer.clamp(p)
            } else {
                Pos::new(p.line, p.col + pad.len())
            }
        };
        self.anchor = self.anchor.map(adjust);
        self.cursor = adjust(self.cursor);
    }
}

impl Document {
    pub fn line_span(&self) -> (usize, usize) {
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        (a.line, b.line - usize::from(b.col == 0 && b.line > a.line))
    }
    fn shift_positions(&mut self, delta: isize) {
        let shift = |p: Pos| {
            self.buffer
                .clamp(Pos::new(p.line.saturating_add_signed(delta), p.col))
        };
        self.anchor = self.anchor.map(shift);
        self.cursor = shift(self.cursor);
    }
    pub fn duplicate(&mut self, down: bool) {
        let (a, b) = self.line_span();
        let end = self.buffer.eol(b);
        let block = format!("\n{}", self.buffer.range(Pos::start(a), end));
        self.begin(Edit::Other);
        self.buffer.replace(end, end, &block);
        if down {
            self.shift_positions((1 + b - a) as isize)
        }
    }
    pub fn move_lines(&mut self, down: bool) {
        let (a, b) = self.line_span();
        if (!down && a == 0) || (down && b + 1 >= self.buffer.lines()) {
            return;
        }
        self.begin(Edit::MoveLine);
        if down {
            let s = format!("{}\n", self.buffer.line(b + 1));
            self.buffer
                .replace(self.buffer.eol(b), self.buffer.eol(b + 1), "");
            let p = Pos::start(a);
            self.buffer.replace(p, p, &s);
            self.shift_positions(1)
        } else {
            let s = format!("\n{}", self.buffer.line(a - 1));
            self.buffer.replace(Pos::start(a - 1), Pos::start(a), "");
            let p = self.buffer.eol(b - 1);
            self.buffer.replace(p, p, &s);
            self.shift_positions(-1)
        }
    }
    pub fn delete_lines(&mut self) {
        let (a, b) = self.line_span();
        self.begin(Edit::Other);
        if b + 1 < self.buffer.lines() {
            self.buffer.replace(Pos::start(a), Pos::start(b + 1), "");
        } else {
            let start = if a > 0 {
                self.buffer.eol(a - 1)
            } else {
                Pos::ZERO
            };
            self.buffer.replace(start, self.buffer.end(), "");
        }
        self.cursor = self.buffer.clamp(Pos::new(a, self.cursor.col));
        self.anchor = None;
    }
    pub fn cut(&mut self) {
        if self.selection().is_some() {
            self.delete(true, false);
            return;
        }
        let l = self.cursor.line;
        self.begin(Edit::Other);
        // Cmedit.EditorEdit.cut asks for [line 0, next-line 0). On the
        // final line of a multi-line document the reference clamps both
        // endpoints to the start of that line. Keep this observable quirk.
        let a = Pos::start(l);
        let b = if self.buffer.lines() == 1 {
            self.buffer.end()
        } else {
            self.buffer.clamp(Pos::start(l + 1))
        };
        self.cursor = self.buffer.replace(a, b, "");
        // Outdent can have brought the two ends of a selection together.
        // A cut which only moves to the start of the final line leaves
        // its other end in place. Never carry it onto a different line.
        if a != b {
            self.anchor = None;
        }
    }
    pub fn join_lines(&mut self) {
        let (a, b) = self.line_span();
        if a + 1 >= self.buffer.lines() {
            return;
        }
        let end = b.max(a + 1);
        let mut text = self.buffer.line(a).into_owned();
        let mut seam = 0;
        for i in a + 1..=end {
            text.truncate(text.trim_end().len());
            let line = self.buffer.line(i);
            let rhs = line.trim_start();
            if !text.is_empty() && !rhs.is_empty() {
                text.push(' ')
            }
            seam = text.len();
            text.push_str(rhs);
        }
        self.begin(Edit::Other);
        self.buffer
            .replace(Pos::start(a), self.buffer.eol(end), &text);
        self.cursor = Pos::new(a, text[..seam].chars().count());
        self.anchor = None;
    }

    pub fn fixup(&mut self, cfg: &Config) {
        if self.is_rtf_preview() {
            return self.change_source(|d| d.fixup(cfg));
        }
        if self.table.is_some()
            || self.image.is_some()
            || self.reader.is_some()
            || self.pager.is_some()
        {
            return;
        }
        if cfg.final_newline {
            self.format.final_newline = true
        }
        if !cfg.trim {
            return;
        }
        let mut changed = false;
        for line in 0..self.buffer.lines() {
            let s = self.buffer.line(line);
            let trimmed = s.trim_end();
            if trimmed.len() < s.len() {
                let col = trimmed.chars().count();
                if !changed {
                    self.begin(Edit::Other);
                    changed = true;
                }
                self.buffer
                    .replace(Pos::new(line, col), self.buffer.eol(line), "");
            }
        }
        self.cursor = self.buffer.clamp(self.cursor);
        self.anchor = self.anchor.map(|p| self.buffer.clamp(p));
    }
}

impl Document {
    pub fn showing_vector(&self) -> bool {
        self.vector.as_ref().is_some_and(|v| v.visible)
    }
    pub fn is_svg(&self) -> bool {
        self.folder.is_none()
            && self.reader.is_none()
            && self.table.is_none()
            && self.image.is_none()
            && self.pager.is_none()
            && self
                .path
                .as_deref()
                .is_some_and(crate::formats::svg::is_path)
    }
    pub fn show_source(&mut self) {
        if let Some(v) = self.vector.as_mut() {
            v.visible = false;
            if let Some(p) = v.pages.as_mut() {
                p.auto = false;
                p.clear()
            }
            v.drag = None
        }
    }
    pub fn reload(&mut self, d: Document) {
        if self.is_rtf_preview() {
            return self.change_source(|source| source.reload(d));
        }
        if let Some(view) = self.vector.as_mut() {
            view.invalidate(self.revision);
            view.compressed = d.vector.as_ref().is_some_and(|v| v.compressed);
        } else {
            self.vector = d.vector
        }
        self.readonly = d.readonly;
        self.stamp = d.stamp;
        if self.buffer == d.buffer && self.format == d.format {
            self.mark_saved();
            return;
        }
        let follow =
            self.cursor.line + 1 == self.buffer.lines() && d.buffer.lines() > self.buffer.lines();
        // A whole-file reload shares no storage with its predecessor. Keep
        // one such boundary, along with any more recent ordinary edits.
        if let Some(i) = self.undo.iter().rposition(|s| s.reload.is_some()) {
            self.undo.drain(..=i);
        }
        let old = self.revision;
        self.begin(Edit::Other);
        if let Some(v) = self.vector.as_mut() {
            // Reload already invalidated the view. Keep the source edit
            // counter stable across the epoch change while the document
            // revision remains monotonic for search, lint and undo.
            v.reloads = v.reloads.wrapping_add(self.revision.wrapping_sub(old));
            v.revision = self.revision;
        }
        self.undo.back_mut().unwrap().reload = Some(self.format);
        self.buffer = d.buffer;
        self.format = d.format;
        let table = self.table.take().is_some();
        self.mark_saved();
        self.cursor = if follow {
            self.buffer
                .clamp(Pos::new(self.buffer.lines() - 1, self.cursor.col))
        } else {
            self.buffer.clamp(self.cursor)
        };
        self.anchor = None;
        if table {
            let _ = self.open_table();
        }
    }
}

impl Document {
    pub(crate) fn save_baseline(&self) -> Option<Stamp> {
        // A clean session restore acknowledges only the version just
        // loaded. External changes since the offer still conflict. A
        // deleted or detached path must not keep that permission.
        if self.from_snapshot && self.stamp.is_some() {
            self.source_document().snapshot_disk.or(self.stamp)
        } else {
            self.stamp
        }
    }
    pub(crate) fn restore_snapshot(&mut self, j: crate::persistence::Journal) {
        self.change_source(|doc| {
            let disk = doc.stamp;
            doc.recover(j);
            doc.from_snapshot = true;
            doc.snapshot_disk = disk;
        });
    }
    pub fn recover(&mut self, j: crate::persistence::Journal) {
        if self.is_rtf_preview() {
            return self.change_source(|d| d.recover(j));
        }
        self.from_snapshot = false;
        self.snapshot_disk = None;
        // Recovery installs the starting point for this editing session.
        // The first Undo must never silently discard the entire draft.
        self.undo.clear();
        self.discard_redo();
        self.last = Edit::None;
        self.source_quotes = None;
        self.revision += 1;
        if self.path.is_some() && self.path == j.path {
            let old = self.stamp;
            self.disk_changed = old.map(|s| crate::persistence::picos(s.modified)) != j.mtime;
            self.stamp = j
                .mtime
                .and_then(crate::persistence::disk_time)
                .map(|modified| Stamp {
                    modified,
                    len: old.map_or(0, |s| s.len),
                });
        }
        self.buffer = j.buffer;
        self.cursor = self.buffer.clamp(j.cursor);
        self.anchor = None;
        self.format = j.format;
        if self.table.take().is_some() {
            let _ = self.open_table();
        }
        self.recovered = self.buffer == self.saved && self.format == self.saved_format;
    }
}

impl Document {
    pub(crate) fn close_table(&mut self) {
        self.commit_table_edit();
        if let Some(t) = self.table.take() {
            self.cursor = t.text_position(&self.buffer);
            self.source_quotes = t.spelling.map(Box::new);
        }
    }

    pub fn open_table(&mut self) -> Result<(), &'static str> {
        let sep = self
            .path
            .as_deref()
            .or_else(|| self.label.as_deref().map(std::path::Path::new))
            .and_then(crate::csv::delimiter)
            .ok_or("Table view requires a CSV or TSV file")?;
        let mut table = crate::csv::Table::build(&self.buffer, sep)?;
        if let Some(spelling) = self.source_quotes.take() {
            table.spelling = Some(*spelling);
        }
        table.goto_text(&self.buffer, self.cursor);
        self.cursor = table.text_position(&self.buffer);
        self.anchor = None;
        self.table = Some(table);
        Ok(())
    }
    pub fn goto_text(&mut self, p: Pos) {
        self.commit_table_edit();
        self.show_source();
        if let Some(pg) = &self.pager {
            self.cursor = Pos::start(p.line.min(pg.total - 1));
            self.anchor = None;
            return;
        }
        self.move_to(p, false);
        if let Some(t) = self.table.as_mut() {
            t.goto_text(&self.buffer, self.cursor);
            self.cursor = t.text_position(&self.buffer);
        }
    }
    /// CSV edits update the authoritative byte buffer directly. Keep
    /// the general invalidation counter monotonic, but a text filter must
    /// also compare its saved input after a trip through the table.
    pub(crate) fn text_revision(&self) -> u64 {
        self.revision.wrapping_sub(self.table_revisions)
    }
    pub(crate) fn changed_table(&mut self) {
        self.revision += 1;
        self.table_revisions += 1;
    }
    pub(crate) fn commit_table_edit(&mut self) {
        if let Some(t) = self.table.as_mut()
            && let Some(edit) = t.edit.take()
        {
            let cell = t.current;
            self.record_cell_edit(cell, edit);
        }
    }
    pub(crate) fn record_cell_edit(&mut self, cell: crate::csv::Cell, edit: crate::csv::Editing) {
        if edit.original != edit.field.text {
            let mut snapshot = self.snapshot();
            snapshot.cell = Some(cell);
            snapshot.cell_row = Some(RowChange::Edit(cell, edit.index));
            snapshot.buffer = edit.before;
            push(&mut self.undo, snapshot);
            self.discard_redo();
            self.last = Edit::None;
        }
    }
    /// Record changes only after the entire table operation succeeds. A
    /// rejected paste (for example) must leave the redo chain intact.
    pub(crate) fn change_table<T>(
        &mut self,
        table: &mut crate::csv::Table,
        change: Option<RowChange>,
        apply: impl FnOnce(&mut crate::csv::Table, &mut Buffer) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let mut before = self.snapshot();
        before.cell = Some(table.current);
        before.cell_row = change;
        let result = apply(table, &mut self.buffer)?;
        push(&mut self.undo, before);
        self.discard_redo();
        self.last = Edit::None;
        self.changed_table();
        Ok(result)
    }
}

impl Document {
    pub(crate) fn saved_snapshot(
        &mut self,
        buffer: Buffer,
        format: Format,
        stamp: Stamp,
        spelling: Option<crate::csv::Spelling>,
    ) {
        self.source_quotes = None;
        if let Some(t) = &mut self.table {
            t.spelling = spelling;
        }
        self.saved = buffer;
        self.saved_format = format;
        self.stamp = Some(stamp);
        self.disk_changed = false;
        self.recovered = false;
        self.from_snapshot = false;
        self.snapshot_disk = None;
        self.last = Edit::None;
    }
}

impl Document {
    pub fn install_edit(&mut self, buffer: Buffer) {
        self.begin(Edit::Other);
        self.buffer = buffer;
        self.cursor = self.buffer.clamp(self.cursor);
        self.anchor = None;
        if self.table.take().is_some() {
            let _ = self.open_table();
        }
    }
}
