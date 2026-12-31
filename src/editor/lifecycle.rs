use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Kind, Result},
    document::{Document, Generated, Stamp},
    input::{Key, Nav},
};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Default)]
pub(super) enum After {
    #[default]
    Stay,
    Close,
    Quit(usize),
}

impl Editor {
    pub fn switch(&mut self, i: usize) {
        if i >= self.docs.len() || i == self.active {
            return;
        }
        self.panel.visible = false;
        self.clear_brush_hover();
        self.doc_mut().commit_table_edit();
        self.doc_mut().park_photo();
        self.dismiss_folder_panels();
        self.push_navigation();
        self.navigation.leaving(self.active);
        self.active = i;
        self.park_word_books();
        self.ensure_visible();
        self.status.clear();
    }
    pub(super) fn remember_file(&mut self, path: &std::path::Path) {
        self.recents.retain(|p| p != path);
        while self.recents.len() >= 50 {
            if let Some(old) = self.recents.pop_back() {
                self.recent_positions.remove(&old);
            }
        }
        self.recents.push_front(path.into());
    }
    pub(super) fn append(&mut self, mut doc: Document) {
        doc.id = self.next_id;
        self.next_id += 1;
        self.docs.push(doc)
    }
    pub(crate) fn word_reloaded(&mut self, mut doc: Document, id: u64) {
        if self.doc().id != id || self.doc().path != doc.path || !self.doc().is_word() {
            return;
        }
        if !doc.is_word() {
            self.error("Reload failed — no Word pages in replacement".into());
            return;
        }
        doc.set_place(self.doc().reading_position());
        doc.bookmarks = std::mem::take(&mut self.doc_mut().bookmarks);
        doc.install_pages(&self.config, self.caps.pixels().is_some());
        doc.id = self.next_id;
        self.next_id += 1;
        self.replace_tab(self.active, doc);
        self.ensure_visible();
        self.status = "Reloaded from disk".into();
    }
    pub(crate) fn image_reloaded(&mut self, mut doc: Document, id: u64) {
        if self.doc().id != id || self.doc().path != doc.path || self.doc().image.is_none() {
            return;
        }
        if doc.image.is_none() {
            self.error("Reload failed — this file is no longer an image".into());
            return;
        }
        doc.id = self.next_id;
        self.next_id += 1;
        self.status = photo_status(&doc);
        self.replace_tab(self.active, doc);
    }
    pub(super) fn open_manual(&mut self) {
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| matches!(d.generated, Generated::Manual))
        {
            self.switch(i);
        } else {
            let (buffer, _) =
                crate::buffer::Buffer::from_file(include_str!("../../docs/manual.md"));
            let mut doc = Document::new(buffer, Default::default());
            doc.label = Some("Manual.md".into());
            doc.generated = Generated::Manual;
            doc.readonly = true;
            self.install(doc, false);
        }
        self.status = "Manual — Ctrl+F searches it, Ctrl+W closes it".into();
    }
    pub(crate) fn adopt_untitled_id(&mut self, id: u64) {
        // Never reuse a live or previously issued id. Jobs and leases
        // retain these identities independently of tab order.
        if id >= self.next_id && id <= i64::MAX as u64 {
            self.doc_mut().id = id;
            self.next_id = id + 1;
        }
    }
    pub fn loaded(&mut self, doc: Document) {
        self.install(doc, true)
    }
    pub(crate) fn install(&mut self, mut doc: Document, try_table: bool) {
        self.panel.visible = false;
        if let Some(path) = &doc.path {
            self.remember_file(path)
        }
        if let Some(path) = &doc.path
            && let Some(i) = self.docs.iter().position(|d| d.path.as_ref() == Some(path))
        {
            self.switch(i);
            return;
        }
        self.status = match &doc.path {
            Some(p) if doc.stamp.is_some() => format!("Opened {}", p.display()),
            Some(p) => format!("New file: {}", p.display()),
            None => String::new(),
        };
        if doc.image.is_some() {
            self.status = photo_status(&doc);
        }
        if doc
            .pager
            .as_ref()
            .is_some_and(|p| p.bytes <= crate::file::MAX_OPEN)
        {
            self.status = "Low memory — opened in read-only paged view".into();
        }
        if let Some(note) = doc.reader.as_ref().and_then(|r| r.load_note()) {
            self.status = note;
        }
        doc.install_pages(&self.config, self.caps.pixels().is_some());
        if doc
            .pages()
            .and_then(|p| p.source.docx())
            .is_some_and(|b| b.pending())
        {
            self.status = "DOCX · laying out pages…".into();
        }
        if let Some(warning) = doc.page_warning() {
            self.status = warning;
        }
        if let Some(view) = doc.vector.as_mut().filter(|v| v.pages.is_none()) {
            view.visible = self.config.svg_picture
        } else if doc.is_svg() && doc.stamp.is_some() && self.config.svg_picture {
            self.status = if doc.buffer.bytes() > crate::formats::svg::LIMIT {
                "SVG exceeds preview limit — opened as source"
            } else {
                "File does not look like SVG — opened as source"
            }
            .into();
        }
        if try_table
            && doc.table.is_none()
            && doc.image.is_none()
            && doc.reader.is_none()
            && doc.pager.is_none()
            && doc
                .path
                .as_deref()
                .and_then(crate::csv::delimiter)
                .is_some()
            && let Err(msg) = doc.open_table()
        {
            self.status = format!("{msg} — opened as text");
        }
        // Explicit jumps and session restore apply their own positions
        // after opening. Formatted views have separate reading positions.
        if doc.cursor == crate::buffer::Pos::default()
            && doc.image.is_none()
            && doc.reader.is_none()
            && doc.pager.is_none()
            && doc.folder.is_none()
            && doc.vector.is_none()
            && let Some(&pos) = doc
                .path
                .as_ref()
                .and_then(|path| self.recent_positions.get(path))
            && pos != crate::buffer::Pos::default()
        {
            doc.goto_text(pos);
            doc.update_desired(self.layout().view);
        }
        if self.docs.len() == 1
            && self.doc().folder.is_none()
            && self.doc().label.is_none()
            && self.doc().path.is_none()
            && !self.doc().modified()
            && self.doc().buffer.is_empty()
        {
            if doc.folder.is_some() {
                doc.id = self.next_id;
                self.next_id += 1;
            } else {
                doc.id = self.docs[0].id;
            }
            self.replace_tab(0, doc);
        } else {
            self.doc_mut().commit_table_edit();
            self.doc_mut().park_photo();
            self.dismiss_folder_panels();
            self.push_navigation();
            self.navigation.leaving(self.active);
            self.active = self.docs.len();
            self.append(doc);
        }
        self.ensure_visible();
    }
    // Several keys, including a switch followed by a close, can run
    // between frames. Signal a disposal when it actually happens.
    pub(super) fn replace_tab(&mut self, index: usize, doc: Document) {
        self.retired_large_document |= self.docs[index].has_large_storage();
        self.docs[index] = doc;
    }
    pub(super) fn remove_tab(&mut self, index: usize) -> Document {
        self.navigation.removed(index);
        let closed = self.docs.remove(index);
        self.retired_large_document |= closed.has_large_storage();
        closed
    }
    fn close_active(&mut self) {
        let closed = self.remove_tab(self.active);
        if let Some(path) = closed.path.as_ref()
            && self.recents.contains(path)
        {
            self.remember_file(path);
            self.recent_positions
                .insert(path.clone(), closed.source_document().cursor);
        }
        if self.docs.is_empty() {
            self.append(Document::default())
        }
        self.active = self.active.min(self.docs.len() - 1);
        self.status.clear();
        self.ensure_visible();
    }
    fn ask_save(&mut self) {
        self.dialog = Some(Dialog::new(
            Kind::Unsaved,
            "Unsaved Changes",
            &format!("Save changes to {}?", self.doc().name()),
            &["Save", "Don't Save", "Cancel"],
        ));
    }
    pub fn request_save(&mut self, as_copy: bool) -> Vec<Effect> {
        if self.doc().image.is_some() {
            return self.save_picture(as_copy);
        }
        if self.doc().folder.is_some() || self.doc().pager.is_some() {
            self.status = "This view cannot be saved as text".into();
            return vec![];
        }
        if !as_copy && self.doc().source_document().readonly {
            self.error("File is read-only — Save As (Ctrl+Shift+S) to write a copy".into());
            return vec![];
        }
        if !as_copy && let Some(path) = self.doc().path.clone() {
            return self.save_to(path, self.doc().save_baseline());
        }
        if let Some(r) = &self.doc().source_document().reader {
            let value = self
                .doc()
                .path
                .as_ref()
                .map(|p| {
                    if !r.sheet() {
                        return p.with_extension("txt");
                    }
                    let mut name = p.file_stem().unwrap_or_default().to_owned();
                    let sheet = &r.parts[r.current].title;
                    if !sheet.is_empty() {
                        let suffix: String = sheet
                            .chars()
                            .take(40)
                            .map(|c| {
                                if c.is_control() || "/\\:*?\"<>|".contains(c) {
                                    '_'
                                } else {
                                    c
                                }
                            })
                            .collect();
                        name.push("-");
                        name.push(suffix);
                    }
                    name.push(".csv");
                    p.with_file_name(name)
                })
                .unwrap_or_default();
            self.dialog = Some(
                Dialog::new(Kind::SaveAs, "Export As", "", &["Export", "Cancel"])
                    .field("Path:", &value.to_string_lossy()),
            );
            return vec![];
        }
        let (title, value) = match self.doc().generated {
            Generated::Activity(_) => ("Save a Copy of the Report", "terminal-activity.md"),
            Generated::Commands => ("Save As", "terminal-activity.csv"),
            Generated::Manual => ("Save As", "Manual.md"),
            Generated::None => (
                "Save As",
                self.doc()
                    .path
                    .as_deref()
                    .and_then(|p| p.to_str())
                    .unwrap_or(""),
            ),
        };
        self.dialog =
            Some(Dialog::new(Kind::SaveAs, title, "", &["Save", "Cancel"]).field("Path:", value));
        vec![]
    }
    fn save_to(&mut self, path: PathBuf, stamp: Option<Stamp>) -> Vec<Effect> {
        if !self.doc().source_document().readonly {
            self.docs[self.active].fixup(&self.config);
        }
        vec![Effect::Save(path, stamp)]
    }
    pub fn conflict(&mut self, path: PathBuf, stamp: Option<Stamp>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let same_file = self.doc().path.as_ref() == Some(&path);
        let msg = if same_file {
            format!("{name} changed on disk. Overwrite?")
        } else {
            format!("{name} already exists. Overwrite?")
        };
        let mut dialog = Dialog::new(
            Kind::Overwrite(path, stamp),
            "Confirm Overwrite",
            &msg,
            &["Overwrite", "Cancel"],
        );
        // A second Enter after entering a new name must not replace
        // an unrelated file. Keep ordinary stale-save confirmation distinct.
        if !same_file {
            dialog.focus = 1;
        }
        self.dialog = Some(dialog);
    }
    pub fn saved(&mut self, path: PathBuf, stamp: Stamp) -> Vec<Effect> {
        if self.doc().is_activity() {
            self.status = format!("Saved a copy of the report to {}", path.display());
            return vec![];
        }
        self.remember_file(&path);
        self.recent_positions
            .insert(path.clone(), self.doc().source_document().cursor);
        self.status = format!("Saved {} bytes", stamp.len);
        self.doc_mut().change_source(|doc| {
            if doc.path.as_ref() != Some(&path)
                && let Some(view) = doc.vector.as_mut()
            {
                view.invalidate(doc.revision);
                view.compressed = false;
            }
            if !matches!(doc.generated, Generated::None) {
                doc.generated = Generated::None;
                doc.label = None;
            }
            doc.path = Some(path);
            if !doc.is_svg() {
                doc.vector = None;
            }
            doc.stamp = Some(stamp);
            doc.readonly = false;
            doc.mark_saved();
        });
        let mut effects = self.resume();
        if effects.is_empty() && self.dialog.is_none() {
            effects.extend(self.rerun_saved())
        }
        effects
    }
    pub fn open_error(&mut self, s: String) {
        self.report_error("Open failed", s)
    }
    /// A background failure must not dismiss a dialog the user opened
    /// while the operation was in flight.
    pub(crate) fn report_error(&mut self, title: &str, message: String) {
        if self.dialog.is_none() {
            self.dialog = Some(Dialog::new(Kind::Message, title, &message, &["OK"]));
        }
        self.error(message)
    }
    pub fn error(&mut self, s: String) {
        self.status = s;
        self.after = After::Stay;
    }
    pub(super) fn resume(&mut self) -> Vec<Effect> {
        match std::mem::take(&mut self.after) {
            After::Stay => {}
            After::Close => self.close_active(),
            After::Quit(start) => {
                if let Some(i) = (start..self.docs.len()).find(|&i| self.docs[i].needs_save()) {
                    self.switch(i);
                    self.after = After::Quit(i + 1);
                    self.ask_save();
                } else {
                    return vec![Effect::Quit];
                }
            }
        }
        vec![]
    }
    pub(super) fn file_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let n = self.docs.len();
        match key {
            Key::Ctrl('n') => {
                self.append(Document::default());
                self.switch(n);
            }
            Key::Ctrl('o') => {
                let folder = self
                    .doc()
                    .path
                    .as_deref()
                    .and_then(std::path::Path::parent)
                    .unwrap_or(&self.root);
                return Some(vec![Effect::List(
                    crate::browser::Target::Open,
                    folder.into(),
                    true,
                )]);
            }
            Key::Ctrl('s') => return Some(self.request_save(false)),
            Key::CtrlShift('s') => return Some(self.request_save(true)),
            Key::Ctrl('w') => {
                if self.doc().needs_save() {
                    self.after = After::Close;
                    self.ask_save()
                } else {
                    self.close_active()
                }
            }
            Key::Ctrl('q') => {
                let count = self.docs.iter().filter(|d| d.needs_save()).count();
                if count > 8 {
                    self.dialog = Some(Dialog::new(
                        Kind::QuitAll,
                        "Unsaved Changes",
                        &format!("{count} files have unsaved changes."),
                        &["Save All", "Discard All", "Cancel"],
                    ));
                    return Some(vec![]);
                }
                self.after = After::Quit(0);
                return Some(self.resume());
            }
            Key::Ctrl('g' | 'l') => {
                self.dialog = Some(
                    Dialog::new(Kind::GoTo, "Go to Line", "", &["Go", "Cancel"]).field("Line:", ""),
                )
            }
            Key::Alt('.') => self.switch((self.active + 1) % n),
            Key::Alt(',') => self.switch((self.active + n - 1) % n),
            Key::Alt('0') => {
                if let Some(i) = self.navigation.others(n, self.active).next() {
                    self.switch(i)
                } else {
                    self.status = "No other open files".into()
                }
            }
            Key::Alt(c @ '1'..='9') => self.switch(*c as usize - '1' as usize),
            Key::Nav(Nav::PageUp, m) if m.ctrl => self.switch((self.active + n - 1) % n),
            Key::Nav(Nav::PageDown, m) if m.ctrl => self.switch((self.active + 1) % n),
            _ => return None,
        }
        Some(vec![])
    }
    pub(super) fn dialog_key(&mut self, key: Key) -> Vec<Effect> {
        if self.recall(&key) {
            return vec![];
        }
        let d = self.dialog.as_mut().unwrap();
        if d.page_help(self.rows, self.cols, &key) {
            return vec![];
        }
        // Moving between resize fields must not round the dimensions
        // through Percent. Only recalculate after a value actually changes.
        let before = (d.kind == Kind::PictureResize)
            .then(|| ([0, 1, 2].map(|i| d.value(i).to_owned()), d.checks[0].1));
        let result = match key {
            Key::Paste(text) | Key::Truncated(text) if d.focus < d.fields.len() => {
                let field = &mut d.fields[d.focus];
                let kept = if field.pristine { 0 } else { field.text.len() };
                if matches!(d.kind, Kind::Open | Kind::SaveAs | Kind::PictureSaveAs)
                    && kept.saturating_add(text.len()) > crate::dialog::PATH_PASTE_LIMIT
                {
                    d.note = "Path too long".into();
                    return vec![];
                }
                if field.paste(text).is_err() {
                    self.status = "Not enough memory to paste".into();
                    d.note.clone_from(&self.status);
                    return vec![];
                }
                Result::Stay
            }
            _ => d.update(&key),
        };
        match result {
            Result::Stay => {
                if let Some((values, locked)) = before {
                    let changed = (0..3)
                        .find(|&i| d.value(i) != values[i])
                        .or_else(|| (!locked && d.checks[0].1).then_some(0));
                    if let Some(i) = changed {
                        self.sync_picture_size(i);
                    }
                }
                self.refresh_count();
                vec![]
            }
            Result::Cancel => {
                if matches!(d.kind, Kind::FileClash(..)) {
                    self.status = "Cancelled — nothing was moved or copied".into();
                    self.dialog = None;
                    return vec![];
                }
                if d.kind == Kind::Changed {
                    self.snapshots.clear();
                }
                if d.kind == Kind::Recovery {
                    self.dialog = None;
                    return vec![Effect::Recover(2)];
                }
                self.dialog = None;
                self.after = After::Stay;
                self.status.clear();
                vec![]
            }
            Result::Paste => vec![Effect::Paste],
            Result::Copy(s) => {
                self.clipboard = s;
                vec![Effect::Copy]
            }
            Result::Submit(i) => self.submit(i),
        }
    }
    pub fn submit(&mut self, button: usize) -> Vec<Effect> {
        let Some(mut d) = self.dialog.take() else {
            return vec![];
        };
        self.search.recall = None;
        if d.kind == Kind::Changed {
            if button == 1 {
                let mut count = 0;
                for snapshot in std::mem::take(&mut self.snapshots) {
                    if let Some(doc) = self.docs.iter_mut().find(|doc| {
                        doc.path == snapshot.path
                            && doc.can_journal_text()
                            && !doc.modified()
                            && !doc.source_document().readonly
                    }) {
                        doc.restore_snapshot(snapshot);
                        count += 1;
                    }
                }
                self.ensure_visible();
                self.status = format!(
                    "Restored {count} file{} as the session left them — unsaved, nothing has been written to disk",
                    if count == 1 { "" } else { "s" }
                );
            } else {
                self.snapshots.clear()
            }
            return vec![];
        }
        if d.kind == Kind::Recovery {
            return vec![Effect::Recover(button)];
        }
        if button >= d.buttons.len() - 1 && d.buttons.len() > 1 {
            self.after = After::Stay;
            return vec![];
        }
        match d.kind {
            Kind::TerminalQuit => return vec![Effect::QuitConfirmed],
            Kind::TerminalClose(id) => return self.close_terminal(id),
            Kind::TerminalKill(id, run) => return self.confirm_activity_kill(id, run),
            Kind::FileClash(mut ops, clashes) => {
                use crate::browser::Operation::*;
                let replace = button == 1 && clashes[0].stamp.is_some();
                let count = if d.checks.first().is_some_and(|v| v.1) {
                    clashes.len()
                } else {
                    1
                };
                let selected = &clashes[..count];
                if button == 0 {
                    return vec![Effect::KeepBoth(
                        ops,
                        selected.iter().map(|c| c.index).collect(),
                    )];
                }
                if replace {
                    for c in selected {
                        if let Some(stamp) = c.stamp
                            && let Copy(s, d) | Move(s, d) = &ops[c.index]
                        {
                            let moving = matches!(ops[c.index], Move(..));
                            ops[c.index] = if c.folder || c.source_folder {
                                ReplaceTree {
                                    source: s.clone(),
                                    dest: d.clone(),
                                    stamp,
                                    moving,
                                    dest_dir: c.folder,
                                }
                            } else {
                                Replace(s.clone(), d.clone(), stamp, moving)
                            };
                        }
                    }
                } else {
                    let mut skip = selected.iter().map(|c| c.index).peekable();
                    let mut index = 0;
                    ops.retain(|_| {
                        let keep = skip.next_if_eq(&index).is_none();
                        index += 1;
                        keep
                    });
                    self.file_skipped += count;
                }
                return vec![Effect::FileBatch(ops)];
            }
            Kind::DeleteItems(ops) => {
                if let Some(f) = self.doc_mut().folder.as_mut() {
                    f.clear_marks();
                }
                return vec![Effect::FileBatch(ops)];
            }
            Kind::Download(_) | Kind::Upload(_) | Kind::DropUpload(..) => {
                return self.transfer_submit(d);
            }
            Kind::Filter => return self.start_filter(d.value(0)),
            Kind::TerminalFind => self.terminal_find(d.value(0), false),
            Kind::Unsaved if button == 1 => return self.resume(),
            Kind::Unsaved => return self.request_save(false),
            Kind::PictureSaveAs
            | Kind::PictureResize
            | Kind::PictureColor
            | Kind::PictureNumber => {
                return self.submit_picture(d);
            }
            Kind::PictureReplace(path, stamp) => {
                return vec![Effect::PictureOut(Some((path, stamp)))];
            }
            Kind::Overwrite(path, stamp) => return self.save_to(path, stamp),
            Kind::SaveAs | Kind::Open => {
                let value = d.value(0);
                if value.is_empty() || value.contains(['\n', '\r', '\0']) {
                    d.note = "Enter a valid file name".into();
                    self.dialog = Some(d);
                    return vec![];
                }
                let path = PathBuf::from(value);
                if d.kind == Kind::Open {
                    return vec![Effect::Open(path)];
                }
                let stamp = if self.doc().path.as_ref() == Some(&path) {
                    // Canonical aliases are checked again by the IO driver.
                    if self.doc().source_document().reader.is_some() {
                        self.status = "Cannot export over the file this view came from".into();
                        return vec![];
                    }
                    self.doc().save_baseline()
                } else {
                    None
                };
                return self.save_to(path, stamp);
            }
            Kind::GoTo => {
                if let Ok(n) = d.value(0).trim().parse::<usize>()
                    && n > 0
                {
                    if self.doc().unit().is_some() || self.doc().cursor.line.abs_diff(n - 1) >= 20 {
                        self.push_navigation();
                    }
                    self.doc_mut().seek_reading(n - 1);
                    self.doc_mut().desired = 0;
                    self.ensure_visible();
                } else {
                    d.note = match self.doc().unit() {
                        Some(unit) => format!("Enter a {} number", unit.to_ascii_lowercase()),
                        None => "Enter a line number".into(),
                    };
                    self.dialog = Some(d);
                }
            }
            Kind::Find | Kind::Replace => self.search_submit(d, button),
            Kind::ReplaceFiles => return self.stage(None, true),
            Kind::SaveAll => return self.save_all(false),
            Kind::QuitAll if button == 0 => return self.save_all(true),
            Kind::QuitAll => return vec![Effect::Quit],
            Kind::Revert => {
                if let Some(p) = self.doc().path.clone() {
                    return vec![Effect::Reload(p)];
                }
            }
            Kind::CloseFolder => return vec![Effect::CloseFolder],
            Kind::NewPath(_) | Kind::RenamePath(_) => return self.file_prompt(d),
            Kind::DeletePath(p) => {
                return vec![Effect::FileOp(crate::browser::Operation::Delete(p))];
            }
            Kind::Help(_) => self.open_manual(),
            Kind::Theme => {
                if let Some(theme) = crate::dialog::THEME_CHOICES.get(button) {
                    self.config.theme = (*theme).into();
                }
            }
            Kind::Recovery | Kind::Changed | Kind::Message | Kind::About(_) => {}
        }
        vec![]
    }
}

impl Editor {
    pub fn dismiss_for_open(&mut self) {
        if let Some(settings) = self.settings.take() {
            self.apply_view(settings.original);
            self.terminal.height = settings.panel_height;
            self.layout_terminal();
        }
        self.dialog = None;
        self.search.recall = None;
        self.menu = None;
        self.picker = None;
        self.completion = None;
        self.explorer.modal = None;
        self.panel.visible = false;
        self.terminal.focused = false;
        self.explorer.focused = false;
        self.after = After::Stay;
    }
}

fn photo_status(d: &Document) -> String {
    if let Some(note) = d.image_warning {
        return format!("{note} · Save a copy only");
    }
    let Some(img) = d.image.as_ref() else {
        return String::new();
    };
    let (w, h) = d.photo.as_ref().map_or((img.width, img.height), |p| p.full);
    format!(
        "Viewing image  {} {w}x{h}  —  press 'a' for ASCII/colour",
        img.kind
    )
}
