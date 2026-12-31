use super::{Editor, Effect};
use crate::{
    browser::{Entry, Operation, Target, Tree},
    dialog::{Dialog, Kind},
    input::{Button, Key, Mouse, Nav},
    menu::{Action, Item, Menu},
};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Explorer {
    pub panel: Option<Tree>,
    pub modal: Option<Tree>,
    pub focused: bool,
    pub collapsed: bool,
    pub width: usize,
    pub(super) dragging: bool,
    pub offer: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub clip: Option<(PathBuf, bool)>,
}

impl Explorer {
    pub(crate) fn is_cut(&self, path: &Path) -> bool {
        self.clip.as_ref().is_some_and(|(_, cut)| *cut) && self.files.iter().any(|p| p == path)
    }
}

use crate::browser::FileAction;
impl Editor {
    pub fn sidebar(&self) -> usize {
        if self.explorer.panel.is_none() || self.cols < 10 {
            return 0;
        }
        if self.explorer.collapsed {
            return 1;
        }
        let w = if self.explorer.width == 0 {
            30
        } else {
            self.explorer.width
        };
        w.max(12).min(self.cols.saturating_sub(8))
    }
    pub fn listed(&mut self, target: Target, path: PathBuf, entries: Vec<Entry>, reset: bool) {
        let tree = if target == Target::Explorer {
            &mut self.explorer.panel
        } else {
            &mut self.explorer.modal
        };
        if let Some(t) = tree
            && !reset
        {
            t.merge(path, entries);
        } else {
            *tree = Some(Tree::new(path.clone(), target, entries));
            if target == Target::Explorer {
                self.status = format!(
                    "Folder: {}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                self.explorer.offer = Some(path.clone());
                self.panel.root = None;
                self.root = path;
                self.update_session_menu();
                self.explorer.focused = true;
                self.explorer.collapsed = false;
                self.ensure_visible();
            }
        }
    }
    pub(super) fn tree_dispatch(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let modal = self.explorer.modal.is_some();
        if !modal {
            if *key == Key::Ctrl('b') {
                if self.explorer.panel.is_none() {
                    return Some(vec![Effect::List(
                        Target::Explorer,
                        self.root.clone(),
                        true,
                    )]);
                }
                self.explorer.focused = !self.explorer.focused || self.explorer.collapsed;
                self.explorer.collapsed = false;
                self.ensure_visible();
                return Some(vec![]);
            }
            if let Key::Mouse(m) = key {
                if self.explorer.dragging {
                    if !m.pressed {
                        self.explorer.dragging = false
                    } else if m.drag {
                        self.explorer.width = (m.x + 1).clamp(12, self.cols.max(12));
                        self.ensure_visible()
                    }
                    return Some(vec![]);
                }
                let l = self.layout();
                if m.x < l.sidebar && (l.top..l.top + l.body_height()).contains(&m.y) {
                    return Some(self.panel_mouse(*m));
                }
                if m.pressed && !m.drag {
                    self.explorer.focused = false
                }
                return None;
            }
            if !self.explorer.focused {
                return None;
            }
            if matches!(key, Key::Ctrl('n') | Key::Nav(Nav::Insert, _)) {
                return Some(self.file_action(FileAction::New));
            }
            if matches!(key, Key::Nav(Nav::Delete, _)) {
                return Some(self.file_action(FileAction::Delete));
            }
            if matches!(key, Key::Function(2, _)) {
                return Some(self.file_action(FileAction::Rename));
            }
            if let Key::Ctrl(c @ ('x' | 'c' | 'v')) = key {
                return Some(self.file_action(match c {
                    'x' => FileAction::Cut,
                    'c' => FileAction::Copy,
                    _ => FileAction::Paste,
                }));
            }
            if let Key::Function(10, m) = key
                && m.shift
            {
                self.tree_context(2, 2);
                return Some(vec![]);
            }
            if matches!(
                key,
                Key::Ctrl(_) | Key::CtrlShift(_) | Key::Function(_, _) | Key::Alt(_) | Key::CtrlTab
            ) {
                return None;
            }
        }
        if *key == Key::Esc {
            if modal {
                self.explorer.modal = None
            } else {
                self.explorer.focused = false
            }
            self.status.clear();
            return Some(vec![]);
        }
        if modal && matches!(key, Key::Ctrl('l') | Key::Char('/' | '~') | Key::Paste(_)) {
            let value = match key {
                Key::Char(c) => c.to_string(),
                Key::Paste(s) if s.len() > crate::dialog::PATH_PASTE_LIMIT => {
                    self.status = "Path too long".into();
                    return Some(vec![]);
                }
                Key::Paste(s) => s.clone(),
                _ => String::new(),
            };
            self.explorer.modal = None;
            let mut dialog = Dialog::new(Kind::Open, "Open File", "", &["Open", "Cancel"])
                .owned_field("Path:", value);
            dialog.fields[0].pristine = false;
            self.dialog = Some(dialog);
            return Some(vec![]);
        }
        let r = Tree::rect(self.rows, self.cols);
        let h = if modal {
            r.h.saturating_sub(4)
        } else {
            self.layout().body_height().saturating_sub(1)
        }
        .max(1);
        let tree = if modal {
            self.explorer.modal.as_mut()
        } else {
            self.explorer.panel.as_mut()
        }?;
        let target = tree.target;
        match key {
            Key::Nav(Nav::Up, _) => tree.step(-1, h),
            Key::Nav(Nav::Down, _) => tree.step(1, h),
            Key::Nav(Nav::PageUp, _) => tree.step(-(h as isize), h),
            Key::Nav(Nav::PageDown, _) => tree.step(h as isize, h),
            Key::Nav(Nav::Home, _) => tree.selected = 0,
            Key::Nav(Nav::End, _) => tree.selected = tree.rows.len().saturating_sub(1),
            Key::Char('.') => tree.toggle_hidden(),
            Key::Char(c) => tree.type_ahead(*c),
            Key::Mouse(m) if modal && m.pressed && !m.drag => {
                if !r.contains(m.x, m.y) {
                    self.explorer.modal = None;
                    return Some(vec![]);
                }
                match m.button {
                    Button::WheelDown => tree.step(3, h),
                    Button::WheelUp => tree.step(-3, h),
                    Button::Left if m.y >= r.y + 2 && m.y < r.y + 2 + h => {
                        let i = tree.top + m.y - r.y - 2;
                        if i < tree.rows.len() {
                            tree.selected = i;
                            return self.tree_dispatch(&Key::Enter);
                        }
                    }
                    _ => {}
                }
            }
            Key::Nav(Nav::Left, _) | Key::Backspace => {
                if modal && tree.node().is_none_or(|n| n.depth == 0 && !n.expanded) {
                    if let Some(parent) = tree.root.parent() {
                        return Some(vec![Effect::List(target, parent.into(), true)]);
                    }
                } else {
                    tree.collapse()
                }
            }
            Key::Nav(Nav::Right, _) | Key::Enter => {
                let Some(node) = tree.node().cloned() else {
                    return Some(vec![]);
                };
                let path = node.entry.path;
                if node.parent {
                    return Some(vec![Effect::List(target, path, true)]);
                }
                if !node.entry.dir {
                    if *key == Key::Enter && target != Target::Folder {
                        self.explorer.modal = None;
                        return Some(vec![Effect::Open(path)]);
                    }
                } else if target == Target::Folder && *key == Key::Enter {
                    self.explorer.modal = None;
                    return Some(vec![Effect::List(Target::Explorer, path, true)]);
                } else if node.expanded {
                    if *key == Key::Enter {
                        tree.collapse()
                    } else if tree
                        .rows
                        .get(tree.selected + 1)
                        .is_some_and(|n| n.depth > node.depth)
                    {
                        tree.step(1, h)
                    }
                } else if tree.expand(path.clone()) {
                    return Some(vec![Effect::List(target, path, false)]);
                } else {
                    self.status = "Folder expansion limit reached".into()
                }
            }
            _ => {}
        }
        tree.scroll(h);
        Some(vec![])
    }

    fn panel_mouse(&mut self, m: Mouse) -> Vec<Effect> {
        if !m.pressed || m.drag {
            return vec![];
        }
        let l = self.layout();
        if self.explorer.collapsed {
            self.explorer.collapsed = false;
            self.explorer.focused = true;
            self.ensure_visible();
            return vec![];
        }
        if m.x + 1 == l.sidebar {
            self.explorer.dragging = true;
            return vec![];
        }
        self.explorer.focused = true;
        if m.y == l.top {
            if m.x + 2 == l.sidebar {
                return self.file_action(FileAction::CloseFolder);
            }
            if m.x + 4 >= l.sidebar {
                self.explorer.collapsed = true;
                self.explorer.focused = false;
                self.ensure_visible()
            }
            return vec![];
        }
        let t = self.explorer.panel.as_mut().unwrap();
        let h = l.body_height().saturating_sub(1).max(1);
        if matches!(m.button, Button::WheelUp | Button::WheelDown) {
            t.step(if m.button == Button::WheelDown { 3 } else { -3 }, h);
            return vec![];
        }
        let i = t.top + m.y - l.top - 1;
        if i < t.rows.len() {
            t.selected = i;
            if m.button == Button::Right {
                self.tree_context(m.x, m.y)
            } else if m.button == Button::Left {
                return self.tree_dispatch(&Key::Enter).unwrap_or_default();
            }
        }
        vec![]
    }

    fn tree_context(&mut self, x: usize, y: usize) {
        use FileAction::*;
        let Some(node) = self.explorer.panel.as_ref().and_then(Tree::node) else {
            return;
        };
        let mut items = vec![];
        let mut add = |label, hint, a| items.push(Item::new(label, hint, Action::File(a)));
        add("&Open", "Enter", Open);
        if self
            .docs
            .iter()
            .any(|d| d.path.as_ref() == Some(&node.entry.path))
        {
            add("Reload from Disk", "", Reload)
        }
        if !node.parent {
            add("Cu&t", "Ctrl+X", Cut);
            add("&Copy", "Ctrl+C", Copy);
            if !node.entry.dir {
                add("D&uplicate", "", Duplicate);
            }
        }
        if self.explorer.clip.is_some() {
            add(
                if node.entry.dir {
                    "&Paste into Folder"
                } else {
                    "&Paste"
                },
                "Ctrl+V",
                Paste,
            )
        }
        add("&New…", "Ins", New);
        add("&Rename…", "F2", Rename);
        add("&Delete…", "Del", Delete);
        add("Copy Path", "", CopyPath);
        add("Copy Relative Path", "", Relative);
        if node.entry.dir && self.caps.pixels().is_some() {
            items.push(Item::new(
                "Open in Folder View",
                "",
                Action::Folder(crate::folder::Action::View),
            ))
        }
        if let Some(tree) = self.explorer.panel.as_ref() {
            self.transfer_menu(
                &mut items,
                vec![node.entry.path.clone()],
                tree.directory(),
                node.entry.dir,
            )
        }
        if self.file_work && !self.file_stopping {
            items.insert(
                0,
                Item::new("Cancel Move or Copy", "Esc", Action::StopFiles),
            )
        }
        self.menu = Some(Menu::popup(items, x, y));
    }

    pub(super) fn file_action(&mut self, action: FileAction) -> Vec<Effect> {
        use FileAction::*;
        if action == OpenFolder {
            return vec![Effect::List(Target::Folder, self.root.clone(), true)];
        }
        if action == CloseFolder {
            self.dialog = Some(Dialog::new(
                Kind::CloseFolder,
                "Close Folder",
                "Close this folder in the explorer?",
                &["Close", "Cancel"],
            ));
            return vec![];
        }
        let Some(tree) = self.explorer.panel.as_ref() else {
            return vec![];
        };
        if action == New {
            let target = tree.directory();
            self.dialog = Some(
                Dialog::new(
                    Kind::NewPath(target.clone()),
                    "New File or Folder",
                    &format!(
                        "In {} — end the name with / for a folder.",
                        target.display()
                    ),
                    &["Create", "Cancel"],
                )
                .field("Name:", ""),
            );
            return vec![];
        }
        let Some(node) = tree.node() else {
            return vec![];
        };
        let name = node.entry.name();
        let path = node.entry.path.clone();
        match action {
            Open => return self.tree_dispatch(&Key::Enter).unwrap_or_default(),
            Reload => {
                if let Some(i) = self
                    .docs
                    .iter()
                    .position(|d| d.path.as_ref() == Some(&path))
                {
                    self.switch(i);
                    return self.action(Action::Revert);
                }
            }
            Rename => {
                let mut d =
                    Dialog::new(Kind::RenamePath(path), "Rename", "", &["Rename", "Cancel"])
                        .field("Name:", &name);
                d.fields[0].pristine = false;
                self.dialog = Some(d);
            }
            Delete if node.parent => return vec![],
            Delete if node.entry.dir => {
                self.ask_delete(vec![path.clone()], [path].into());
            }
            Delete => {
                let mut d = Dialog::new(
                    Kind::DeletePath(path),
                    "Delete",
                    &format!("Delete {name}? This cannot be undone."),
                    &["Delete", "Cancel"],
                );
                d.focus = 1;
                self.dialog = Some(d)
            }
            Duplicate if !node.entry.dir && !node.parent => {
                return vec![Effect::FileOp(Operation::Duplicate(path))];
            }
            CopyPath | Relative => {
                let p = if action == Relative {
                    path.strip_prefix(&tree.root).unwrap_or(&path)
                } else {
                    &path
                };
                self.clipboard = p.to_string_lossy().into_owned();
                self.status = "Copied path".into();
                return vec![Effect::Copy];
            }
            Copy | Cut => {
                self.explorer.files = vec![path.clone()];
                self.explorer.clip = Some((path, action == Cut));
                self.status = format!("{name} {}", if action == Cut { "cut" } else { "copied" })
            }
            Paste => {
                if let Some((src, moving)) = self.explorer.clip.clone() {
                    let dir = tree.directory();
                    let paths = if self.explorer.files.is_empty() {
                        vec![src]
                    } else {
                        self.explorer.files.clone()
                    };
                    return self.place_files(paths, dir, moving);
                }
            }
            _ => {}
        }
        vec![]
    }

    pub(super) fn file_prompt(&mut self, mut d: Dialog) -> Vec<Effect> {
        let name = d.value(0);
        let folder = name.ends_with('/');
        let name = name.strip_suffix('/').unwrap_or(name);
        let p = Path::new(name);
        if p.file_name() != Some(name.as_ref())
            || name.is_empty()
            || name.contains(['\0', '\n', '\r'])
        {
            d.note = "Enter a single file or folder name".into();
            self.dialog = Some(d);
            return vec![];
        }
        let op = match &d.kind {
            Kind::NewPath(parent) => Operation::New(parent.join(name), folder),
            Kind::RenamePath(path) if path.file_name() == p.file_name() => return vec![],
            Kind::RenamePath(path) => Operation::Rename(path.clone(), path.with_file_name(name)),
            _ => return vec![],
        };
        vec![Effect::FileOp(op)]
    }
}

impl Editor {
    pub fn file_op_done(&mut self, op: Operation, path: PathBuf) -> Vec<Effect> {
        let mut refresh = vec![];
        let mut add_dir = |p: &Path| {
            if let Some(parent) = p.parent() {
                let list = Effect::List(Target::Explorer, parent.into(), false);
                if !refresh.contains(&list) {
                    refresh.push(list)
                }
            }
        };
        // A destination may have been opened or modified while the worker
        // was running. Never let a later save silently overwrite the new file.
        if let Operation::Replace(source, _, _, moving)
        | Operation::ReplaceTree { source, moving, .. } = &op
        {
            let mut claimed = *moving && self.docs.iter().any(|d| d.path.as_ref() == Some(source));
            for i in (0..self.docs.len()).rev() {
                let doc = &mut self.docs[i];
                if doc.path.as_ref() != Some(&path) {
                    continue;
                }
                if doc.modified() {
                    doc.path = None;
                    doc.stamp = None;
                    doc.disk_changed = false;
                } else if claimed {
                    self.remove_tab(i);
                    if i < self.active || self.active == self.docs.len() {
                        self.active = self.active.saturating_sub(1);
                    }
                } else {
                    doc.disk_changed = true;
                    claimed = true;
                }
            }
        }
        match op {
            Operation::Move(old, _)
            | Operation::Rename(old, _)
            | Operation::Replace(old, _, _, true)
            | Operation::ReplaceTree {
                source: old,
                moving: true,
                ..
            } => {
                add_dir(&old);
                let update = |p: &mut PathBuf| {
                    if let Ok(relative) = p.strip_prefix(&old) {
                        *p = if relative.as_os_str().is_empty() {
                            path.clone()
                        } else {
                            path.join(relative)
                        };
                    }
                };
                for d in &mut self.docs {
                    if let Some(p) = &mut d.path {
                        update(p)
                    }
                    if let Some(f) = &mut d.folder {
                        for (dir, sel) in f.back.iter_mut().chain(&mut f.forward) {
                            update(dir);
                            update(sel)
                        }
                        if f.dir.starts_with(&old) {
                            update(&mut f.dir);
                            d.label = f.dir.file_name().map(|s| s.to_string_lossy().into_owned());
                            for item in &mut f.entries {
                                if item.kind == crate::folder::Kind::Parent {
                                    item.path = f.dir.parent().unwrap_or(&f.dir).into()
                                } else {
                                    update(&mut item.path)
                                }
                            }
                            f.revision += 1;
                        } else if old.parent() == Some(&f.dir)
                            && path.parent() == Some(&f.dir)
                            && let Some(item) = f.entries.iter_mut().find(|i| i.path == old)
                        {
                            item.path = path.clone();
                            item.name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            item.kind = crate::folder::Kind::of(&path, item.dir());
                            item.thumb = None;
                            item.attempted = false;
                            f.sort();
                        }
                    }
                }
                update(&mut self.root);
                if let Some((p, _)) = &mut self.explorer.clip {
                    update(p)
                }
                for p in &mut self.explorer.files {
                    update(p)
                }
                for tree in [&mut self.explorer.panel, &mut self.explorer.modal]
                    .into_iter()
                    .flatten()
                {
                    tree.retarget(update);
                }
                for p in &mut self.recents {
                    update(p)
                }
                self.recent_positions = std::mem::take(&mut self.recent_positions)
                    .into_iter()
                    .map(|(mut p, pos)| {
                        update(&mut p);
                        (p, pos)
                    })
                    .collect();
            }
            Operation::Delete(_) | Operation::DeleteTree(_) => {
                self.recents.retain(|p| !p.starts_with(&path));
                self.recent_positions.retain(|p, _| !p.starts_with(&path));
                for d in &mut self.docs {
                    if let Some(f) = d.folder.as_mut() {
                        f.prune_search(&path);
                    }
                    if d.path.as_ref().is_some_and(|p| p.starts_with(&path)) {
                        d.stamp = None;
                        d.disk_changed = false;
                    }
                }
            }
            _ => {}
        }
        add_dir(&path);
        self.status = format!("Updated {}", path.display());
        refresh
    }
}
