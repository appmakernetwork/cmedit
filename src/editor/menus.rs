use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Kind},
    document::Eol,
    input::{Button, Key, Nav},
    menu::{self, Action, Item, Menu},
};

mod entries;

impl Editor {
    pub(crate) fn file_menu_state(&self) -> Option<bool> {
        self.menu
            .as_ref()
            .filter(|m| m.bar == Some(0))
            .map(|m| m.open)
    }

    pub(crate) fn update_session_menu(&mut self) {
        let current = self.explorer.panel.as_ref().map(|tree| &tree.root);
        self.sessions = self
            .session_choices
            .iter()
            .filter(|(folder, _, _)| Some(folder) != current)
            .take(4)
            .map(|(_, file, label)| (file.clone(), label.clone()))
            .collect();
    }

    /// Refresh just before the dropdown appears. Background polling keeps
    /// the next menu current without moving rows under an existing pointer.
    pub(crate) fn menu_stamp(&mut self, actual: Option<crate::document::Stamp>) {
        let changed = actual.is_some() && actual != self.doc().stamp;
        if self.doc().disk_changed != changed {
            self.doc_mut().disk_changed = changed;
            let items = self.menu_items(0);
            if let Some(m) = self.menu.as_mut().filter(|m| m.bar == Some(0)) {
                m.selected = m
                    .items
                    .get(m.selected)
                    .and_then(|current| items.iter().position(|it| it.action == current.action))
                    .unwrap_or(0);
                m.items = items;
            }
        }
    }

    pub(super) fn open_menu(&mut self, index: usize, open: bool) {
        let Some((_, x, _)) = menu::slots(self.menu_count()).find(|&(i, _, _)| i == index) else {
            return;
        };
        self.menu = Some(Menu {
            bar: Some(index),
            open,
            items: self.menu_items(index),
            selected: 0,
            x: x - 1,
            y: 1,
        });
    }

    pub fn action(&mut self, action: Action) -> Vec<Effect> {
        let previous = self.doc().id;
        let mut effects = self.run_action(action);
        self.on_switch(previous, &mut effects);
        self.sync_terminal_focus(&mut effects);
        effects
    }
    fn run_action(&mut self, action: Action) -> Vec<Effect> {
        if action == Action::Separator {
            return vec![];
        }
        self.menu = None;
        if let Action::Terminal(a) = action {
            return self.terminal_action(a);
        }
        if self.terminal.focused
            && let Action::Key(Key::Ctrl(c @ ('c' | 'v'))) = action
        {
            return self.terminal_action(if c == 'c' {
                crate::terminal::Action::Copy
            } else {
                crate::terminal::Action::Paste
            });
        }
        self.terminal.focused = false;
        if self.doc().showing_vector()
            && matches!(
                action,
                Action::Eol | Action::Bom | Action::Filter | Action::Whitespace
            )
        {
            return vec![];
        }
        match action {
            Action::Archive => {
                let d = self.doc_mut();
                if let Some(r) = d.reader.as_mut().filter(|r| r.listing.is_some()) {
                    r.show_listing = !r.show_listing;
                    let part = if r.kind.sheet() { r.current } else { 0 };
                    d.show_source();
                    d.set_part(part);
                    self.ensure_visible()
                }
            }
            Action::Prose => {
                if self.can_prose() {
                    let mut cfg = self.config.clone();
                    cfg.prose = !cfg.prose;
                    cfg.graphics |= cfg.prose;
                    self.apply_view(cfg);
                    self.status = if self.config.prose {
                        "Prose view: on (proportional CMeDit Fine)"
                    } else {
                        "Prose view: off (monospace)"
                    }
                    .into();
                }
            }
            Action::Graphics => {
                if self.can_graphics() {
                    let mut cfg = self.config.clone();
                    cfg.graphics = !cfg.graphics;
                    self.apply_view(cfg);
                    self.doc_mut().scroll_px = 0;
                }
            }
            Action::Picture(a) => return self.picture_action(a),
            Action::Terminal(_) | Action::Separator => unreachable!(),
            // A configured terminal key can override a physical shortcut
            // without removing the corresponding editor menu command.
            Action::Key(k) => return self.dispatch(k, false),
            Action::Folder(a) => return self.folder_action(a),
            Action::CrumbNotice(_) => (),
            Action::Subfolder(path) => {
                if self.doc().folder.as_ref().is_some_and(|f| f.dir == path) {
                    return vec![];
                }
                return vec![Effect::Folder(path, crate::folder::Visit::Push)];
            }
            Action::File(a) => return self.file_action(a),
            Action::Switch(i) => self.switch(i),
            Action::Restore(path) => return vec![Effect::Restore(path)],
            Action::Recent(path) => return vec![Effect::Open(path)],
            Action::StopTransfer => return vec![Effect::CancelTransfer],
            Action::Download(paths) => self.transfer_dialog(Kind::Download(paths)),
            Action::Upload(here) => self.transfer_dialog(Kind::Upload(here)),
            Action::StopFiles => return vec![Effect::CancelFiles],
            Action::Filter => self.ask_filter(),
            Action::SaveAll => {
                let n = self.docs.iter().filter(|d| d.batch_dirty()).count();
                let pictures = self
                    .docs
                    .iter()
                    .any(|d| d.image.is_some() && d.needs_save());
                if n == 0 {
                    self.status = if pictures {
                        "Save pictures individually with Ctrl+S"
                    } else {
                        "No named files with unsaved changes"
                    }
                    .into()
                } else {
                    self.dialog = Some(Dialog::new(
                        Kind::SaveAll,
                        "Save All",
                        &format!(
                            "Save {n} file{} with unsaved changes?{}",
                            if n > 1 { "s" } else { "" },
                            if pictures {
                                "\nSave pictures separately with Ctrl+S."
                            } else {
                                ""
                            }
                        ),
                        &["Save All", "Cancel"],
                    ))
                }
            }
            Action::Revert
                if self.doc().source_document().reader.is_some() && !self.doc().is_word() =>
            {
                self.status = "This reading view is read-only".into()
            }
            Action::Revert
                if self.doc().pager.is_some()
                    || self.doc().image.is_some() && self.doc().stamp.is_none() =>
            {
                self.status = "Paged view is read-only".into()
            }
            Action::Revert => {
                if let Some(path) = self.doc().path.clone() {
                    if self.doc().needs_save() {
                        self.dialog = Some(Dialog::new(
                            Kind::Revert,
                            "Revert",
                            &format!("Discard unsaved changes and reload {}?", self.doc().name()),
                            &["Revert", "Cancel"],
                        ));
                    } else {
                        return vec![Effect::Reload(path)];
                    }
                } else {
                    self.status = "Nothing to revert".into()
                }
            }
            Action::Freeze => {
                self.config.freeze = !self.config.freeze;
                self.ensure_visible()
            }
            Action::Whitespace => self.config.whitespace = !self.config.whitespace,
            Action::Eol | Action::Bom if self.doc().readonly => {
                self.status = "File is read-only".into()
            }
            Action::Eol => {
                let eol = &mut self.doc_mut().format.eol;
                *eol = if *eol == Eol::Lf { Eol::CrLf } else { Eol::Lf };
                self.status = format!("Line endings: {} (written on save)", eol.name());
            }
            Action::Bom => {
                self.doc_mut().format.bom = !self.doc().format.bom;
                self.status = if self.doc().format.bom {
                    "UTF-8 BOM will be written on save"
                } else {
                    "UTF-8 BOM will be removed on save"
                }
                .into()
            }
            Action::Theme => {
                self.dialog = Some(Dialog::theme(&self.config.theme));
            }
            Action::Manual => self.open_manual(),
            Action::About => self.dialog = Some(Dialog::about()),
        }
        vec![]
    }

    pub(super) fn menu_key(&mut self, key: Key) -> Vec<Effect> {
        let mut m = self.menu.take().unwrap();
        let n = m.items.len();
        if n == 0 {
            return vec![];
        }
        match key {
            Key::Esc | Key::Function(10, _) => return vec![],
            Key::Ctrl(_) | Key::CtrlShift(_) | Key::Function(_, _) | Key::Alt(_) => {
                return self.update(key);
            }
            Key::Nav(nav @ (Nav::Left | Nav::Right), _) => {
                if let Some(parent) = match &m.items[0].action {
                    Action::Subfolder(p) => p.parent(),
                    Action::CrumbNotice(p) => Some(p.as_path()),
                    _ => None,
                } {
                    if let Some(effects) = self.next_crumb(parent, nav == Nav::Right) {
                        return effects;
                    }
                    self.menu = Some(m);
                    return vec![];
                }
                if let Some(i) = m.bar {
                    self.open_menu(
                        menu::adjacent(self.menu_count(), i, nav == Nav::Right),
                        m.open,
                    );
                    return vec![];
                }
            }
            Key::Nav(Nav::Home, _) => {
                m.open = true;
                m.selected = 0
            }
            Key::Nav(Nav::End, _) => {
                m.open = true;
                m.selected = n - 1
            }
            Key::Nav(Nav::Up, _) | Key::BackTab => {
                m.open = true;
                m.step(false, true)
            }
            Key::Nav(Nav::Down, _) | Key::Tab => {
                if m.open {
                    m.step(true, true)
                }
                m.open = true
            }
            Key::Enter if !m.open => m.open = true,
            Key::Enter => return self.action(m.items[m.selected].action.clone()),
            Key::Char(c) => {
                let c = c.to_ascii_lowercase();
                if !m.open {
                    if let Some(i) = menu::ACCELS.find(c).filter(|&i| i < self.menu_count()) {
                        self.open_menu(i, true);
                        return vec![];
                    }
                } else if m.bar == Some(4)
                    && let Some(i @ 1..=9) = c.to_digit(10)
                    && (i as usize) <= self.docs.len()
                {
                    return self.action(Action::Switch(i as usize - 1));
                } else if let Some(it) = m.items.iter().find(|it| it.mnemonic == Some(c)) {
                    return self.action(it.action.clone());
                } else if m.bar.is_some()
                    && let Some(it) = m.items.iter().find(|it| {
                        it.label
                            .chars()
                            .next()
                            .is_some_and(|ch| ch.to_ascii_lowercase() == c)
                    })
                {
                    return self.action(it.action.clone());
                } else if m.bar.is_none()
                    && let Some(i) = (1..=n)
                        .map(|j| (m.selected + j) % n)
                        .find(|&j| m.items[j].label.to_lowercase().starts_with(c))
                {
                    m.selected = i;
                }
            }
            Key::Mouse(mouse)
                if mouse.pressed && matches!(mouse.button, Button::WheelUp | Button::WheelDown) =>
            {
                for _ in 0..3 {
                    m.step(mouse.button == Button::WheelDown, false);
                }
            }
            Key::Mouse(mouse) if mouse.pressed && !mouse.drag => {
                if mouse.button == Button::Left {
                    if mouse.y == 0
                        && let Some(i) = menu::at(mouse.x, self.menu_count())
                    {
                        self.open_menu(i, true);
                        return vec![];
                    }
                    if let Some(i) = m.hit(self.rows, self.cols, mouse.x, mouse.y) {
                        if !m.items[i].selectable() {
                            self.menu = Some(m);
                            return vec![];
                        }
                        return self.action(m.items[i].action.clone());
                    }
                } else if m.bar.is_some() {
                    self.menu = Some(m);
                }
                return vec![];
            }
            _ => {}
        }
        self.menu = Some(m);
        vec![]
    }

    pub(super) fn menu_shortcuts(&mut self, key: &Key) -> bool {
        match key {
            Key::Function(1, _) => self.dialog = Some(Dialog::help()),
            Key::Function(10, m) if m.shift && self.editing_picture() => {
                let l = self.layout();
                self.picture_popup(l.left, l.top, false);
            }
            Key::Function(10, m)
                if m.shift && self.text_context() && self.doc().selection().is_some() =>
            {
                let l = self.layout();
                let (above, _, col) =
                    self.text_anchor(self.doc().cursor, l)
                        .unwrap_or((l.top, l.top + 1, l.left));
                self.text_menu(
                    col.clamp(l.left, l.left + l.body_width() - 1),
                    above.clamp(l.top, l.top + l.body_height() - 1),
                );
            }
            Key::Function(10, _) => self.open_menu(0, false),
            Key::Alt(c) if menu::ACCELS[..self.menu_count()].contains(c.to_ascii_lowercase()) => {
                self.open_menu(menu::ACCELS.find(c.to_ascii_lowercase()).unwrap(), true)
            }
            Key::Function(2, m) => self.bookmark(m.shift, m.ctrl),
            _ => return false,
        }
        true
    }

    pub(super) fn text_menu(&mut self, x: usize, y: usize) {
        let selected = self.doc().selection().is_some();
        let mut items = Vec::new();
        if selected && !self.doc().readonly {
            items.push(Item::key("Cu&t", "Ctrl+X", Key::Ctrl('x')))
        }
        if selected {
            items.push(Item::key("&Copy", "Ctrl+C", Key::Ctrl('c')))
        }
        if !self.doc().readonly {
            items.push(Item::key("&Paste", "Ctrl+V", Key::Ctrl('v')))
        }
        if !items.is_empty() {
            self.status.clear();
            self.hover_url = None;
            self.menu = Some(Menu::popup(items, x, y))
        }
    }
}

impl Editor {
    pub fn bookmark(&mut self, next: bool, prev: bool) {
        let v = self.layout().view;
        if next || prev {
            self.push_navigation()
        }
        let d = self.doc_mut();
        let line = d.reading_position();
        if next || prev {
            let target = if prev {
                d.bookmarks
                    .range(..line)
                    .next_back()
                    .or_else(|| d.bookmarks.last())
            } else {
                d.bookmarks
                    .range((std::ops::Bound::Excluded(line), std::ops::Bound::Unbounded))
                    .next()
                    .or_else(|| d.bookmarks.first())
            };
            if let Some(&line) = target {
                d.set_place(line);
                d.desired = 0;
                d.ensure_visible(v);
                self.status = format!("Bookmark at line {}", line.line.saturating_add(1));
            } else {
                self.status = "No bookmarks".into()
            }
        } else if d.bookmarks.remove(&line) {
            self.status = format!("Bookmark removed at line {}", line.line.saturating_add(1));
        } else {
            if d.bookmarks.len() >= 200 {
                d.bookmarks.pop_first();
            }
            d.bookmarks.insert(line);
            self.status = if d.reader.is_some() || d.image.is_some() || d.showing_vector() {
                "Bookmark added".into()
            } else {
                format!("Bookmark added at line {}", line.line.saturating_add(1))
            };
        }
    }
}
