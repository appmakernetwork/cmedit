//! Folder document interaction. Filesystem access stays in App.
use super::{
    Editor, Effect, Layout,
    mouse::{Drag, track_target},
    view_thumb,
};
use crate::folder::{DropTarget, FileDrag};
use crate::{
    browser::Operation,
    dialog::{Dialog, Kind, Rect},
    document::Document,
    folder::header::Hit,
    folder::{Action, Entry, Folder, Grid, Kind as FileKind, Order, ScrollBar, Visit, git::Badge},
    input::{Button, Key, Mouse, Nav},
    menu::{Action as MenuAction, Item, Menu},
    width,
};
use std::path::PathBuf;

/// Identifies a visible tile without retaining an entry, thumbnail or path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FolderHover {
    doc: u64,
    revision: u64,
    index: usize,
    tile: Rect,
}

impl Editor {
    pub(crate) fn folder_history(&self) -> (bool, bool) {
        let f = self.doc().folder.as_deref();
        (
            self.reachable_history(true) || f.is_some_and(|f| !f.back.is_empty()),
            self.reachable_history(false) || f.is_some_and(|f| !f.forward.is_empty()),
        )
    }

    pub fn grid(&self) -> Option<Grid> {
        self.doc()
            .folder
            .as_ref()
            .map(|v| v.grid(self.layout(), self.caps.cell_size()))
    }

    fn hovered_tile(&self, x: usize, y: usize) -> Option<FolderHover> {
        let f = self.doc().folder.as_ref()?;
        if !self.config.folder_git
            || !self.focused
            || self.has_modal()
            || self.menu.is_some()
            || self.loading.is_some()
            || self.file_work
            || self.transfer.active.is_some()
            || self.panel.visible
            || self.explorer.dragging
            || !matches!(self.drag, Drag::None)
            || !matches!(self.terminal.drag, crate::terminal::Drag::None)
            || f.drag.is_some()
            || f.look.is_some()
            || f.location.is_some()
            || f.naming.is_some()
            || f.search_focused()
        {
            return None;
        }
        let grid = f.grid(self.layout(), self.caps.cell_size());
        let index = grid.at(f.top, f.entries.len(), x, y)?;
        Some(FolderHover {
            doc: self.doc().id,
            revision: f.revision,
            index,
            tile: grid.rect(f.top, index)?,
        })
    }

    /// SGR 35 and native motion differ in their pressed flag. Neither is
    /// a click, a file drag, or a reason to reveal a path in the tree.
    pub(super) fn folder_motion(&mut self, key: &Key) -> bool {
        let hover = match key {
            Key::Mouse(m) if m.drag && m.button == Button::None => {
                // A buttonless motion means we missed the release. It
                // carries no drop coordinates, even over a valid target.
                if let Some(f) = self.doc_mut().folder.as_mut()
                    && f.drag.take().is_some()
                {
                    self.folder_hover = None;
                    self.folder_tip_visible = false;
                    self.status = "Drag cancelled".into();
                    return true;
                }
                self.hovered_tile(m.x, m.y)
            }
            _ => None,
        };
        if hover != self.folder_hover {
            self.folder_hover = hover;
            self.folder_tip_visible = false;
        }
        hover.is_some()
    }

    pub(crate) fn folder_tip(&self) -> Option<(Badge, Rect)> {
        let target = self.folder_hover.filter(|_| self.folder_tip_visible)?;
        let (x, y) = self.terminal.pointer?;
        if self.hovered_tile(x, y)? != target {
            return None;
        }
        // A background Git update can change or remove the badge in place.
        let f = self.doc().folder.as_ref()?;
        Some((f.git.badge(f.entries.get(target.index)?)?, target.tile))
    }

    pub(crate) fn folder_bar(&self, l: Layout) -> Option<ScrollBar> {
        let f = self.doc().folder.as_ref()?;
        if !l.vbar
            || l.cols < 8
            || l.rows < 4
            || l.terminal_top <= l.top
            || self.loading.is_some()
            || self.panel.visible
        {
            return None;
        }
        let grid = f.grid(l, self.caps.cell_size());
        let total = f.entries.len().div_ceil(grid.cols);
        if total <= grid.rows {
            return None;
        }
        let rect = Rect {
            x: l.cols - 1,
            y: l.top,
            w: 1,
            h: l.body_height(),
        };
        let (start, len) = view_thumb(rect.h, grid.rows, total, f.top);
        Some(ScrollBar {
            rect,
            start,
            len,
            total,
            grid,
        })
    }

    /// A captured thumb owns the pointer until release, even over the
    /// explorer, footer or terminal panel. Never initiate a file drag here.
    pub(super) fn folder_bar_mouse(&mut self, m: Mouse) -> bool {
        let capture = match self.drag {
            Drag::Folder { doc, grab } => {
                if doc != self.doc().id || !m.pressed || m.button == Button::None {
                    self.drag = Drag::None;
                    if doc == self.doc().id {
                        self.sync_folder_selection();
                    }
                    return true;
                }
                if m.button != Button::Left {
                    self.drag = Drag::None;
                    self.sync_folder_selection();
                    return m.drag;
                }
                // A new press can follow a release outside the window.
                self.drag = Drag::None;
                m.drag.then_some(grab)
            }
            _ => None,
        };
        if capture.is_none()
            && (m.x != self.cols.saturating_sub(1)
                || !m.pressed
                || m.drag
                || m.button != Button::Left
                || self.explorer.dragging
                || !matches!(self.terminal.drag, crate::terminal::Drag::None)
                || self.doc().folder.as_ref().is_none_or(|f| f.drag.is_some()))
        {
            return false;
        }
        let Some(bar) = self.folder_bar(self.layout()) else {
            return capture.is_some();
        };
        let rel = m.y.saturating_sub(bar.rect.y);
        let doc = &mut self.docs[self.active];
        let f = doc.folder.as_mut().unwrap();
        let grab = if let Some(grab) = capture {
            grab
        } else {
            if !bar.rect.contains(m.x, m.y) {
                return false;
            }
            self.explorer.focused = false;
            self.terminal.focused = false;
            f.location = None;
            f.typeahead.clear();
            if let Some(search) = &mut f.search {
                search.focused = false;
            }
            if (bar.start..bar.start + bar.len).contains(&rel) {
                rel - bar.start
            } else {
                bar.len / 2
            }
        };
        self.drag = Drag::Folder { doc: doc.id, grab };
        let start = rel.saturating_sub(grab);
        // An unmoved thumb can represent thousands of entries. Do not
        // round its position back into a different row on button down.
        // Going beyond an endpoint must still reach the first/last row.
        if start != bar.start || m.y < bar.rect.y || rel >= bar.rect.h {
            f.scroll_to(
                bar.grid,
                track_target(bar.rect.h, bar.grid.rows, bar.total, start),
            );
        }
        true
    }

    pub(crate) fn sync_folder_selection(&mut self) -> Option<Effect> {
        let f = self.docs[self.active].folder.as_ref()?;
        let entry = f.active()?;
        if self.explorer.focused || f.naming.is_some() || entry.kind == FileKind::Parent {
            return None;
        }
        let height = self.layout().body_height().saturating_sub(1).max(1);
        let tree = self.explorer.panel.as_mut()?;
        if let Some(missing) = tree.reveal_path(&entry.path) {
            return Some(Effect::List(
                crate::browser::Target::Explorer,
                missing,
                false,
            ));
        }
        tree.scroll(height);
        None
    }
    pub(super) fn follow_tree_selection(&mut self) -> Option<Effect> {
        let tree = self.explorer.panel.as_ref()?;
        let path = tree.node()?.entry.path.clone();
        let dir = path.parent()?;
        let f = self.docs[self.active].folder.as_mut()?;
        if f.naming.is_some() || f.searching() || !dir.starts_with(&tree.root) {
            return None;
        }
        if dir != f.dir {
            // Selection in the tree is not a navigation jump. Empty the
            // previous listing before changing its root, keeping history.
            f.install(dir.into(), vec![], Visit::Refresh);
            f.entries.clear();
            f.pending_select = Some(path.clone());
            self.docs[self.active].label =
                dir.file_name().map(|s| s.to_string_lossy().into_owned());
            return Some(Effect::Folder(dir.into(), Visit::Select(path)));
        }
        if f.pending_select.is_some() {
            f.pending_select = Some(path);
        } else {
            f.reveal(&path);
            self.ensure_visible();
        }
        None
    }
    pub(crate) fn missing_folder(
        &mut self,
        path: &std::path::Path,
        visit: &Visit,
    ) -> Option<PathBuf> {
        let folder = self.doc_mut().folder.as_mut()?;
        let history = match visit {
            Visit::Back => &mut folder.back,
            Visit::Forward => &mut folder.forward,
            _ => return None,
        };
        if history.front()?.0 != path {
            return None;
        }
        history.pop_front();
        history.front().map(|(dir, _)| dir.clone())
    }
    pub(super) fn new_folder(&self, dir: PathBuf) -> Document {
        let mut d = Document::default();
        d.readonly = true;
        let mut folder = Folder::new(dir.clone());
        folder.home = self.home.clone();
        folder.details = self.config.folder_details;
        folder.dirs_first = self.config.folder_dirs_first;
        folder.order = self.config.folder_order;
        folder.reverse = folder.order.descending(self.config.folder_descending);
        d.folder = Some(Box::new(folder));
        d.label = dir.file_name().map(|s| s.to_string_lossy().into_owned());
        d
    }
    pub(super) fn on_switch(&self, previous: u64, effects: &mut Vec<Effect>) {
        if self.doc().id != previous
            && let Some(f) = self.doc().folder.as_ref()
            && f.entries.is_empty()
            && !f.searching()
            && !effects.iter().any(|e| matches!(e, Effect::Folder(..)))
        {
            effects.push(Effect::Folder(f.dir.clone(), Visit::Refresh));
        }
    }
    pub fn folder_ready(&mut self, dir: PathBuf, entries: Vec<Entry>, mut visit: Visit) {
        if visit == Visit::Startup {
            if self.doc().modified()
                && !self
                    .docs
                    .iter()
                    .any(|d| d.folder.as_ref().is_some_and(|f| f.dir == dir))
            {
                let mut d = self.new_folder(dir.clone());
                d.folder
                    .as_mut()
                    .unwrap()
                    .install(dir, entries, Visit::Open);
                d.id = self.next_id;
                self.next_id += 1;
                self.navigation.inserted_first();
                self.docs.insert(0, d);
                self.active += 1;
                return;
            }
            visit = Visit::Open;
        }
        // An asynchronous refresh is addressed to the directory that
        // requested it. Never turn a different active tab into its target.
        if matches!(visit, Visit::Open | Visit::Refresh) {
            let shown = |d: &Document| d.folder.as_ref().is_some_and(|f| f.dir == dir);
            let found = if shown(self.doc()) {
                Some(self.active)
            } else {
                self.docs.iter().position(shown)
            };
            match (&visit, found) {
                (Visit::Open, Some(i)) => {
                    self.switch(i);
                    visit = Visit::Refresh;
                }
                (Visit::Refresh, None) => return,
                (Visit::Refresh, Some(i)) if i != self.active => {
                    self.docs[i]
                        .folder
                        .as_mut()
                        .unwrap()
                        .install(dir, entries, Visit::Refresh);
                    return;
                }
                _ => (),
            }
        }
        self.folder_hover = None;
        if visit == Visit::Open {
            let d = self.new_folder(dir.clone());
            self.loaded(d);
        }
        let d = self.doc_mut();
        let Some(f) = d.folder.as_mut() else { return };
        d.label = Some(
            dir.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        );
        let naming = f.naming.is_some();
        let renaming = f.naming.as_ref().is_some_and(|n| !n.creating());
        let pending = if f.dir == dir && matches!(visit, Visit::Select(_) | Visit::Refresh) {
            f.pending_select.take()
        } else {
            f.pending_select = None;
            None
        };
        let refresh = visit == Visit::Refresh || pending.is_some();
        f.install(dir.clone(), entries, visit);
        if let Some(p) = pending {
            f.reveal(&p);
        }
        let vanished = naming && f.naming.is_none();
        let h = self.layout().body_height().saturating_sub(1);
        if !refresh {
            if let Some(tree) = self.explorer.panel.as_mut() {
                tree.reveal(&dir);
                tree.scroll(h.max(1))
            }
            self.explorer.focused = false;
        }
        self.ensure_visible();
        self.status = if vanished {
            if refresh {
                "File is no longer there — nothing was renamed".into()
            } else if renaming {
                "Not renamed — left the folder".into()
            } else {
                "Name edit cancelled".into()
            }
        } else {
            String::new()
        }
    }
    pub(crate) fn offer_folder(&mut self) -> Vec<Effect> {
        if let Some(path) = self.explorer.offer.take()
            && self.caps.pixels().is_some()
            && self.config.folder_view
        {
            return vec![Effect::Folder(path, Visit::Startup)];
        }
        vec![]
    }
    fn visit_folder(&self, path: PathBuf) -> Vec<Effect> {
        vec![Effect::Folder(path, Visit::Push)]
    }
    pub(super) fn ask_delete(
        &mut self,
        paths: Vec<PathBuf>,
        dirs: std::collections::HashSet<PathBuf>,
    ) {
        let folders = dirs.len();
        let mut message = if paths.len() == 1 {
            let name = paths[0].file_name().unwrap_or_default().to_string_lossy();
            if folders == 1 {
                format!("Delete {name} and everything in it?")
            } else {
                format!("Delete {name}?")
            }
        } else {
            let warning = match folders {
                0 => String::new(),
                1 => ", including 1 folder and everything in it".into(),
                n => format!(", including {n} folders and everything in them"),
            };
            let names = paths
                .iter()
                .take(6)
                .filter_map(|p| p.file_name())
                .map(|n| n.to_string_lossy())
                .collect::<Vec<_>>()
                .join("\n");
            format!("Delete {} items{warning}?\n{names}", paths.len())
        };
        if folders > 0 {
            message.push_str("\nThis cannot be undone.");
        }
        let ops = paths
            .into_iter()
            .map(|p| {
                if dirs.contains(&p) {
                    Operation::DeleteTree(p)
                } else {
                    Operation::Delete(p)
                }
            })
            .collect();
        let mut dialog = Dialog::new(
            Kind::DeleteItems(ops),
            "Delete",
            &message,
            &["Delete", "Cancel"],
        );
        dialog.focus = 1;
        self.dialog = Some(dialog);
    }
    pub(super) fn folder_action(&mut self, action: Action) -> Vec<Effect> {
        use Action::*;
        if action == Forward && self.navigation.can_forward() {
            self.navigate_history(false);
            return vec![];
        }
        if action == Follow {
            self.toggle_follow();
            return vec![];
        }
        if action == View {
            let path = if let Some(t) = &self.explorer.panel
                && self.explorer.focused
            {
                t.directory()
            } else if let Some(f) = &self.doc().folder {
                f.dir.clone()
            } else {
                self.doc()
                    .path
                    .as_ref()
                    .and_then(|p| p.parent())
                    .map_or_else(|| self.root.clone(), PathBuf::from)
            };
            if self.doc().folder.as_ref().is_some_and(|f| f.dir == path) {
                self.explorer.focused = false;
                return vec![];
            }
            return vec![Effect::Folder(path, Visit::Open)];
        }
        let Some(f) = self.docs[self.active].folder.as_mut() else {
            return vec![];
        };
        if f.naming.is_some()
            && !matches!(
                action,
                Details | Layout(_) | Sort(_) | Reverse | DirsFirst | Hidden | Refresh
            )
        {
            return vec![];
        }
        if f.details && matches!(action, Zoom(_)) {
            return vec![];
        }
        if !matches!(
            action,
            Look | Details | Layout(_) | Sort(_) | Reverse | DirsFirst | Refresh | Zoom(_)
        ) {
            f.look = None;
        }
        if matches!(action, New(_)) {
            f.close_search();
        }
        if f.searching() && matches!(action, Sort(_) | Reverse | DirsFirst) {
            self.status = "Search results are ranked by relevance".into();
            return vec![];
        }
        let path = f.active_path();
        let entry = f.active();
        let parent = entry.is_none_or(|e| e.kind == FileKind::Parent);
        let dir = f.dir.clone();
        // Zoom and layout controls must not clone a whole marked listing.
        if action == Open && !f.marks.is_empty() {
            let files = || {
                f.marks
                    .iter()
                    .filter_map(|&i| f.entries.get(i))
                    .filter(|file| !file.dir())
            };
            let n = files().count();
            if n > 20 {
                self.status = format!("Selected {n} files — open up to 20 at once");
                return vec![];
            }
            if n == 0 {
                self.status = "Select files to open".into();
                return vec![];
            }
            return files()
                .map(|file| Effect::Open(file.path.clone()))
                .collect();
        }
        let clip = if matches!(action, Open | Copy(_) | Delete | Path(_)) {
            f.paths()
        } else {
            vec![]
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match action {
            Open if entry.is_some_and(Entry::dir) => return self.visit_folder(path),
            Open if !parent => {
                self.push_navigation();
                return clip.into_iter().map(Effect::Open).collect();
            }
            Parent => {
                if let Some(up) = dir.parent() {
                    return self.visit_folder(up.into());
                }
            }
            Back | Forward => {
                let (list, mode) = if action == Back {
                    (&f.back, Visit::Back)
                } else {
                    (&f.forward, Visit::Forward)
                };
                if let Some((p, _)) = list.front() {
                    return vec![Effect::Folder(p.clone(), mode)];
                }
                self.navigate_history(action == Back)
            }
            Refresh => return vec![Effect::Folder(dir, Visit::Refresh)],
            New(folder) => f.begin_name(Some(folder)),
            Rename if f.marks.len() > 1 => self.status = "Select a single item to rename".into(),
            Rename if !parent && f.searching() => {
                self.dialog = Some(
                    Dialog::new(
                        Kind::RenamePath(path.clone()),
                        "Rename",
                        "",
                        &["Rename", "Cancel"],
                    )
                    .field("Name:", &name),
                );
            }
            Rename if !parent => f.begin_name(None),
            Rename => self.status = "Nothing selected to rename".into(),
            Delete if !clip.is_empty() => {
                let dirs = f
                    .marks
                    .iter()
                    .copied()
                    .chain(f.marks.is_empty().then_some(f.selected))
                    .filter_map(|i| f.entries.get(i))
                    .filter(|v| v.kind == FileKind::Directory)
                    .map(|v| v.path.clone())
                    .collect();
                self.ask_delete(clip, dirs);
            }
            Copy(cut) if !clip.is_empty() => {
                self.explorer.clip = Some((clip[0].clone(), cut));
                self.clipboard = clip
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.explorer.files = clip;
                self.status = format!(
                    "{} {}",
                    if self.explorer.files.len() == 1 {
                        name.into_owned()
                    } else {
                        format!("{} items", self.explorer.files.len())
                    },
                    if cut { "cut" } else { "copied" }
                );
                return vec![Effect::Copy];
            }
            Copy(false) if parent => {
                self.clipboard = dir.to_string_lossy().into_owned();
                self.status = "Path copied".into();
                return vec![Effect::Copy];
            }
            Paste | PasteInto => {
                let target = if action == PasteInto {
                    let Some(target) = f.active().filter(|v| v.dir()) else {
                        return vec![];
                    };
                    target.path.clone()
                } else {
                    dir
                };
                if let Some((src, cut)) = self.explorer.clip.clone() {
                    let files = if self.explorer.files.is_empty() {
                        vec![src]
                    } else {
                        self.explorer.files.clone()
                    };
                    return self.place_files(files, target, cut);
                } else {
                    self.status = "Nothing to paste".into()
                }
            }
            Duplicate if !parent => return vec![Effect::FileOp(Operation::Duplicate(path))],
            Path(relative) => {
                self.clipboard = clip
                    .iter()
                    .map(|s| {
                        if relative {
                            s.strip_prefix(&dir).unwrap_or(s)
                        } else {
                            s
                        }
                    })
                    .map(|s| s.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n");
                self.status = "Path copied".into();
                return vec![Effect::Copy];
            }
            Terminal => {
                let cwd = if !f.empty_menu && entry.is_some_and(Entry::dir) {
                    path
                } else {
                    dir
                };
                let effects = self.terminal_action(crate::terminal::Action::New);
                if !effects.is_empty()
                    && let Some(t) = self.terminal.tab_mut()
                {
                    t.cwd = cwd
                }
                return effects;
            }
            Search => {
                f.start_search();
                self.status.clear()
            }
            Location => {
                self.start_location();
                return vec![];
            }
            Details => f.details = !f.details,
            Layout(details) => f.details = details,
            DirsFirst => {
                f.dirs_first = !f.dirs_first;
                f.sort();
                self.status = if f.dirs_first {
                    "Folders first"
                } else {
                    "Folders and files together"
                }
                .into();
            }
            Hidden => {
                f.hidden = !f.hidden;
                return vec![Effect::Folder(dir, Visit::Refresh)];
            }
            Sort(order) => {
                f.reverse = f.order == order && !f.reverse;
                f.order = order;
                f.sort();
                self.status = f.sort_message();
            }
            Reverse => {
                f.reverse = !f.reverse;
                f.sort();
                self.status = f.sort_message();
            }
            Zoom(delta) => f.zoom = f.zoom.saturating_add_signed(delta as isize).min(4),
            Look => f.open_look(),
            _ => {}
        }
        self.ensure_visible();
        vec![]
    }
    pub(super) fn place_files(
        &mut self,
        mut files: Vec<PathBuf>,
        dir: PathBuf,
        cut: bool,
    ) -> Vec<Effect> {
        // Search can select both a directory and its contents. Compare
        // components in sorted order, then keep the original paste order.
        if files.len() > 1 {
            let mut order: Vec<_> = (0..files.len()).collect();
            order.sort_by(|&i, &j| files[i].cmp(&files[j]));
            let mut keep = vec![true; files.len()];
            let mut parent = order[0];
            for i in order.into_iter().skip(1) {
                if files[i].starts_with(&files[parent]) {
                    keep[i] = false;
                } else {
                    parent = i;
                }
            }
            let mut mask = keep.into_iter();
            files.retain(|_| mask.next().unwrap());
        }
        if let Some(src) = files.iter().find(|p| dir.starts_with(p)) {
            self.status = if *src == dir {
                "Cannot paste a folder into itself".into()
            } else {
                "Cannot paste a folder into a folder inside it".into()
            };
            return vec![];
        }
        let mut ops = vec![];
        self.file_skipped = 0;
        for src in files {
            let Some(name) = src.file_name() else {
                continue;
            };
            let dest = dir.join(name);
            if cut && src == dest {
                self.file_skipped += 1;
                continue;
            }
            ops.push(if cut {
                Operation::Move(src, dest)
            } else if src == dest {
                Operation::Duplicate(src)
            } else {
                Operation::Copy(src, dest)
            })
        }
        if ops.is_empty() {
            if cut {
                self.status = format!(
                    "Already in {}",
                    dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy()
                );
            }
            return vec![];
        }
        vec![Effect::FileBatch(ops)]
    }
    pub(super) fn folder_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use Action::*;
        let g = self.grid()?;
        if self.explorer.focused {
            return None;
        }
        let f = self.docs[self.active].folder.as_mut()?;
        if let Key::Char(c) = key
            && *c != '/'
            && !c.is_control()
            && (!f.typeahead.is_empty() || !matches!(c, '.' | '+' | '=' | '-' | ' '))
        {
            f.type_name(*c, g);
            return Some(vec![]);
        }
        if !f.typeahead.is_empty() {
            f.typeahead.clear();
            if *key == Key::Esc {
                return Some(vec![]);
            }
        }
        let action = match key {
            Key::Mouse(m) if f.drag.is_none() && (m.y == 0 || m.y + 2 >= self.rows) => {
                return Some(self.mouse(*m));
            }
            Key::Mouse(m) => return Some(self.folder_mouse(*m, g)),
            Key::Nav(Nav::Left, m) if m.alt => Back,
            Key::Nav(Nav::Right, m) if m.alt => Forward,
            Key::Nav(Nav::Up, m) if m.alt => Parent,
            Key::Nav(Nav::Down, m) if m.alt => {
                let dir = f.dir.clone();
                return Some(self.crumb_list(dir));
            }
            Key::Nav(Nav::Insert, _) => New(false),
            Key::CtrlShift('n') => New(true),
            Key::Nav(Nav::Delete, _) => Delete,
            Key::Nav(nav, m) => {
                let n = f.entries.len();
                let page = g.rows * g.cols;
                let i = match nav {
                    Nav::Up => f.selected.saturating_sub(g.cols),
                    Nav::Down => f.selected + g.cols,
                    Nav::Left => f.selected.saturating_sub(1),
                    Nav::Right => f.selected + 1,
                    Nav::Home => 0,
                    Nav::End => n,
                    Nav::PageUp => f.selected.saturating_sub(page),
                    Nav::PageDown => f.selected + page,
                    _ => f.selected,
                };
                f.select(i.min(n.saturating_sub(1)), m.shift, false);
                f.ensure(g);
                return Some(vec![]);
            }
            Key::Ctrl('a') => {
                f.mark_all();
                return Some(vec![]);
            }
            Key::Esc if f.search.is_some() && f.marks.is_empty() && f.drag.is_none() => {
                f.close_search();
                self.status.clear();
                return Some(vec![]);
            }
            Key::Esc => {
                f.clear_marks();
                if f.drag.take().is_some() {
                    self.status = "Drag cancelled".into()
                } else if self.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut) {
                    self.explorer.clip = None;
                    self.explorer.files.clear();
                    self.status = "Cut cancelled".into()
                } else {
                    self.status.clear()
                }
                return Some(vec![]);
            }
            Key::Enter => Open,
            Key::Backspace => Parent,
            Key::Ctrl('l' | 'g') => Location,
            Key::Ctrl('x') => Copy(true),
            Key::Ctrl('c') => Copy(false),
            Key::Ctrl('v') => Paste,
            Key::Ctrl('d') => Duplicate,
            Key::Function(2, _) => Rename,
            Key::Function(10, m) if m.shift => {
                let (x, y) = g
                    .rect(f.top, f.selected)
                    .map(|r| (r.x, r.y))
                    .unwrap_or((g.x, g.y));
                self.folder_menu(x, y, false);
                return Some(vec![]);
            }
            Key::Function(5, _) => Refresh,
            Key::Paste(s) if self.caps.transfer() && self.transfer.active.is_none() => {
                return Some(crate::transfer::dropped(s).map_or_else(Vec::new, |paths| {
                    vec![Effect::DropOffer(paths, f.dir.clone())]
                }));
            }
            Key::Char('/') | Key::Ctrl('f') => Search,
            Key::Char('.') => Hidden,
            Key::Char('+' | '=') => Zoom(1),
            Key::Char('-') => Zoom(-1),
            Key::Char(' ') => Look,
            Key::Ctrl('1') => Layout(false),
            Key::Ctrl('2') => Layout(true),
            Key::Alt('s') => Sort(f.order.next()),
            Key::Alt('S') => Reverse,
            Key::Ctrl('n' | 'q' | 'w' | 'o' | 'p' | 'b')
            | Key::CtrlShift('p')
            | Key::CtrlTab
            | Key::Alt(_)
            | Key::Function(1 | 10, _) => return None,
            _ => return Some(vec![]),
        };
        Some(self.folder_action(action))
    }
}

impl Editor {
    fn folder_menu(&mut self, x: usize, y: usize, empty: bool) {
        use Action::*;
        let f = self.doc().folder.as_ref().unwrap();
        let mut items = Vec::new();
        let mut add = |label, hint, a| items.push(Item::new(label, hint, MenuAction::Folder(a)));
        if !empty {
            add("&Open", "Enter", Open);
            add("&Quick Look", "Space", Look);
            add("Cu&t", "Ctrl+X", Copy(true));
            add("&Copy", "Ctrl+C", Copy(false));
            if f.marks.len() <= 1 {
                add("&Rename…", "F2", Rename);
                add("D&uplicate", "Ctrl+D", Duplicate)
            }
            add("&Delete…", "Del", Delete);
            add("Copy &Path", "", Path(false));
            add("Copy Relative Path", "", Path(true));
        }
        if self.explorer.clip.is_some() {
            if !empty && f.active().is_some_and(Entry::dir) {
                add("Paste into Folder", "", PasteInto)
            } else {
                add("Paste", "Ctrl+V", Paste)
            }
        }
        add("&New File…", "Ins", New(false));
        add(
            "New &Folder…",
            if self.caps.extended_keys {
                "Ctrl+Shift+N"
            } else {
                ""
            },
            New(true),
        );
        add("Open Terminal &Here", "", Terminal);
        add("Go to Folder…", "Ctrl+L", Location);
        if empty {
            add(
                if f.hidden {
                    "Hide Hidden Files"
                } else {
                    "Show Hidden Files"
                },
                ".",
                Hidden,
            );
            add(
                "Follow Terminal Folder",
                if self.following() { "on" } else { "off" },
                Follow,
            );
            for (label, order) in [
                ("Sort by Name", Order::Name),
                ("Sort by Size", Order::Size),
                ("Sort by Date Modified", Order::Date),
                ("Sort by Type", Order::Type),
            ] {
                let hint = if f.order != order {
                    ""
                } else if order.descending(f.reverse) {
                    "↓"
                } else {
                    "↑"
                };
                add(label, hint, Sort(order));
            }
            add("Reverse Order", "Alt+Shift+S", Reverse);
            add(
                "Folders First",
                if f.dirs_first { "on" } else { "off" },
                DirsFirst,
            );
            if f.details {
                add(
                    "Grid View",
                    if self.caps.extended_keys {
                        "Ctrl+1"
                    } else {
                        ""
                    },
                    Details,
                );
            } else {
                add(
                    "Details View",
                    if self.caps.extended_keys {
                        "Ctrl+2"
                    } else {
                        ""
                    },
                    Details,
                );
            }
            add("Refresh", "F5", Refresh)
        }
        let onto = !empty && f.active().is_some_and(Entry::dir);
        self.transfer_menu(
            &mut items,
            if empty { vec![] } else { f.paths() },
            if onto { f.active_path() } else { f.dir.clone() },
            onto,
        );
        if self.file_work && !self.file_stopping {
            items.insert(
                0,
                Item::new("Cancel Move or Copy", "Esc", MenuAction::StopFiles),
            )
        }
        self.menu = Some(Menu::popup(items, x, y))
    }
    pub(crate) fn folder_drag_edge(&self) -> Option<(u64, usize, isize)> {
        if self.menu.is_some() || self.dialog.is_some() || self.explorer.focused {
            return None;
        }
        let (x, y) = self.doc().folder.as_ref()?.drag?.at?;
        let l = self.layout();
        let (first, end, top, max) = if x < l.sidebar {
            let tree = self.explorer.panel.as_ref()?;
            (
                l.top + 1,
                l.top + l.body_height(),
                tree.top,
                tree.rows
                    .len()
                    .saturating_sub(l.body_height().saturating_sub(1)),
            )
        } else {
            let g = self.grid()?;
            let f = self.doc().folder.as_ref()?;
            (g.y, g.y + g.h * g.rows, f.top, g.max_top(f.entries.len()))
        };
        let delta = if y == first && top > 0 {
            -1
        } else if y + 1 >= end && y < l.top + l.body_height() && top < max {
            1
        } else {
            return None;
        };
        Some((self.doc().id, x, delta))
    }
    pub(crate) fn tick_folder_drag(&mut self, k: (u64, usize, isize)) -> bool {
        self.folder_drag_edge() == Some(k) && self.scroll_folder_drag(k.1, k.2)
    }
    fn scroll_folder_drag(&mut self, x: usize, delta: isize) -> bool {
        let l = self.layout();
        let Some(g) = self.grid() else {
            return false;
        };
        let Some(f) = self.docs[self.active].folder.as_mut() else {
            return false;
        };
        let Some(drag) = f.drag else {
            return false;
        };
        if x < l.sidebar
            && let Some(tree) = &mut self.explorer.panel
        {
            tree.top = tree.top.saturating_add_signed(delta * 3).min(
                tree.rows
                    .len()
                    .saturating_sub(l.body_height().saturating_sub(1)),
            );
        } else {
            f.scroll_by(g, delta);
        }
        if let Some((x, y)) = drag.at {
            self.folder_mouse(
                Mouse {
                    x,
                    y,
                    button: Button::Left,
                    pressed: true,
                    drag: true,
                    clicks: 1,
                    mods: crate::input::Mods {
                        ctrl: drag.copy,
                        ..Default::default()
                    },
                },
                g,
            );
        }
        true
    }
    fn folder_mouse(&mut self, m: Mouse, g: Grid) -> Vec<Effect> {
        use Action::*;
        let l = self.layout();
        let Some(f) = self.docs[self.active].folder.as_mut() else {
            return vec![];
        };
        let header = f.header(l);
        let crumbs = if m.y == l.top { f.crumbs(l) } else { vec![] };
        let control = if m.y == l.top {
            header.hit(m.x, &crumbs)
        } else {
            Hit::None
        };
        let query = control == Hit::Search;
        if m.pressed
            && !m.drag
            && matches!(m.button, Button::Left | Button::Right)
            && !query
            && let Some(s) = &mut f.search
        {
            s.focused = false;
            f.cancel_reveal();
        }
        let hit = g.at(f.top, f.entries.len(), m.x, m.y);
        if let Some(mut drag) = f.drag
            && (!m.pressed || m.drag || matches!(m.button, Button::WheelUp | Button::WheelDown))
        {
            if matches!(m.button, Button::WheelUp | Button::WheelDown) {
                self.scroll_folder_drag(m.x, if m.button == Button::WheelUp { -1 } else { 1 });
                return vec![];
            }
            if !m.pressed
                && (hit == Some(drag.pressed) || (drag.at.is_none() && (m.x, m.y) == drag.from))
            {
                if drag.collapse {
                    f.clear_marks();
                }
                f.drag = None;
                self.status.clear();
                return vec![];
            }
            if drag.at.is_none() && drag.from == (m.x, m.y) {
                return vec![];
            }
            drag.at = Some((m.x, m.y));
            drag.copy = m.mods.ctrl;
            let dest = if m.x < l.sidebar.saturating_sub(1)
                && m.y > l.top
                && m.y < l.top + l.body_height()
            {
                self.explorer.panel.as_ref().and_then(|tree| {
                    let i = tree.top + m.y - l.top - 1;
                    tree.rows
                        .get(i)
                        .filter(|n| n.entry.dir)
                        .map(|n| (DropTarget::Explorer(i), n.entry.path.clone()))
                })
            } else if let Hit::Crumb(index) = control {
                Some((DropTarget::Crumb(index), crumbs[index].2.clone()))
            } else {
                hit.filter(|&j| f.entries[j].dir())
                    .map(|j| (DropTarget::Tile(j), f.entries[j].path.clone()))
            }
            .filter(|(_, p)| f.accepts_drop(p, drag.copy));
            if !m.pressed {
                f.drag = None;
                if let Some((_, dest)) = dest {
                    let paths = f.paths();
                    return self.place_files(paths, dest, !drag.copy);
                }
                self.status = "Drag cancelled".into();
                return vec![];
            }
            drag.target = dest.as_ref().map(|d| d.0);
            self.status = dest.map_or_else(String::new, |(_, p)| {
                let what = if f.marks.len() > 1 {
                    format!("{} items", f.marks.len())
                } else {
                    format!("“{}”", f.entries[drag.pressed].name)
                };
                format!(
                    "{} {what} to “{}”{}",
                    if drag.copy { "Copy" } else { "Move" },
                    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy(),
                    if drag.copy { "" } else { " (Ctrl to copy)" }
                )
            });
            f.drag = Some(drag);
            return vec![];
        }
        if m.drag || !m.pressed {
            return vec![];
        }
        match m.button {
            Button::Back => return self.folder_action(Back),
            Button::Forward => return self.folder_action(Forward),
            Button::WheelUp | Button::WheelDown => {
                if m.mods.ctrl {
                    return self.folder_action(Zoom(if m.button == Button::WheelUp {
                        1
                    } else {
                        -1
                    }));
                }
                f.scroll_by(g, if m.button == Button::WheelUp { -1 } else { 1 });
            }
            Button::Left if g.details && m.y == 3 => {
                if f.searching() {
                    self.status = "Search results are ranked by relevance".into();
                    return vec![];
                }
                let columns = crate::folder::details::columns(g.x, g.w);
                if let Some(order) = crate::folder::details::header_at(&columns, m.x) {
                    return self.folder_action(Sort(order));
                }
            }
            Button::Left if m.y == l.top => {
                return match control {
                    Hit::Back => self.folder_action(Back),
                    Hit::Forward => self.folder_action(Forward),
                    Hit::ZoomIn => self.folder_action(Zoom(1)),
                    Hit::ZoomOut => self.folder_action(Zoom(-1)),
                    Hit::Search => {
                        if let (Some(r), Some(search)) = (header.search, f.search.as_mut()) {
                            let field = &mut search.picker.field;
                            let w = r.w.saturating_sub(3).max(1);
                            let (start, _) = width::input_window(&field.text, field.cursor, w);
                            let shown = &field.text[crate::buffer::byte_at(&field.text, start)..];
                            field.cursor =
                                start + width::column(shown, m.x.saturating_sub(r.x + 2), 1);
                            field.pristine = false;
                        }
                        self.folder_action(Search)
                    }
                    Hit::Crumb(i) if crumbs[i].2 != f.dir => self.visit_folder(crumbs[i].2.clone()),
                    Hit::Separator(i) => self.crumb_list(crumbs[i].2.clone()),
                    Hit::Path => self.folder_action(Location),
                    _ => vec![],
                };
            }
            Button::Right => {
                let empty = hit.is_none_or(|i| f.entries[i].kind == FileKind::Parent);
                if let Some(i) = hit
                    && !empty
                {
                    if !f.marks.contains(&i) {
                        f.clear_marks()
                    }
                    f.selected = i
                } else {
                    f.clear_marks()
                }
                f.empty_menu = empty;
                self.folder_menu(m.x, m.y, empty)
            }
            Button::Left => {
                if let Some(i) = hit {
                    if !f.marks.contains(&i) || m.mods.shift || m.mods.ctrl {
                        f.select(i, m.mods.shift, m.mods.ctrl)
                    } else {
                        f.selected = i
                    }
                    if m.clicks == 2 && !m.mods.ctrl && !m.mods.shift {
                        return self.folder_action(Open);
                    }
                    f.drag = (f.entries[i].kind != FileKind::Parent).then_some(FileDrag {
                        pressed: i,
                        from: (m.x, m.y),
                        at: None,
                        copy: false,
                        target: None,
                        collapse: !m.mods.shift && !m.mods.ctrl && f.marks.contains(&i),
                    })
                } else {
                    f.clear_marks()
                }
            }
            _ => {}
        }
        vec![]
    }
}

impl Editor {
    /// Text input in the header must never fall through to a file
    /// clipboard operation, drag-and-drop or the type-ahead selector.
    pub(super) fn folder_query(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let f = self.docs[self.active].folder.as_mut()?;
        let searching = f.searching();
        let s = f.search.as_mut()?;
        match key {
            Key::Esc | Key::Ctrl('f') => {
                f.close_search();
                self.status.clear();
            }
            Key::Ctrl('v') => return Some(vec![Effect::Paste]),
            Key::Ctrl('c' | 'x') => {
                self.clipboard = s.picker.field.text.clone();
                if *key == Key::Ctrl('x') {
                    f.edit_search(key)
                }
                return Some(vec![Effect::Copy]);
            }
            Key::Ctrl('a') => (),
            Key::Enter if searching => return Some(self.folder_action(Action::Open)),
            Key::Tab | Key::Nav(Nav::Down | Nav::PageDown, _) => {
                s.focused = false;
                self.ensure_visible();
            }
            Key::Backspace
            | Key::Ctrl('u' | 'h')
            | Key::Char(_)
            | Key::Paste(_)
            | Key::Truncated(_)
            | Key::Nav(Nav::Left | Nav::Right | Nav::Home | Nav::End | Nav::Delete, _) => {
                f.edit_search(key);
                self.status.clear();
                self.ensure_visible();
            }
            Key::Ctrl(_)
            | Key::CtrlShift(_)
            | Key::Alt(_)
            | Key::CtrlTab
            | Key::Function(..)
            | Key::Mouse(_) => return None,
            _ => (),
        }
        Some(vec![])
    }
}

#[cfg(test)]
#[path = "../../tests/original/file_clip.rs"]
pub(crate) mod original_file_clip;
