use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Kind},
    document::Eol,
    input::{Button, Key, Nav},
    menu::{self, Action, Item, Menu},
};

const HELP: &str = "Ctrl+N   New document       Ctrl+O    Open file
Ctrl+S   Save               Ctrl+Q    Quit
Ctrl+W   Close              Alt+,/.   Switch document
Ctrl+Z   Undo               Ctrl+Y    Redo
Ctrl+X   Cut                Ctrl+C/V  Copy / Paste
Ctrl+A   Select all         Shift+↔   Select text
Ctrl+F   Find               Ctrl+R    Replace
F3       Find next          Shift+F3  Find previous
Ctrl+G   Go to line         Ctrl+]    Match bracket
Ctrl+D   Duplicate line     Alt+J     Join lines
Alt+↑/↓  Move lines         Alt+L     Line numbers
Alt+Z    Wrap               F2        Toggle bookmark
F12      Go to Definition   Alt+←/→   Jump back/forward
Ctrl+,   Settings           Ctrl+P    Quick open
Ctrl+`   Terminal           Ctrl+Shift+`  New terminal\nF10      Menu bar           Esc       Cancel";

impl Editor {
    pub fn menu_items(&self, index: usize) -> Vec<Item> {
        if index == 1 && self.naming().is_some() {
            return vec![
                Item::key("&Restore Original", "Ctrl+Z", Key::Ctrl('z')),
                Item::key("Cu&t", "Ctrl+X", Key::Ctrl('x')),
                Item::key("&Copy", "Ctrl+C", Key::Ctrl('c')),
                Item::key("&Paste", "Ctrl+V", Key::Ctrl('v')),
                Item::key("Select &All", "Ctrl+A", Key::Ctrl('a')),
            ];
        }
        if index == 6 {
            return self.terminal_items(false);
        }
        let mut items = menu::base_items(index);
        if let Some(item) = items
            .iter_mut()
            .find(|i| i.action == Action::Terminal(crate::terminal::Action::Open))
        {
            item.hint = self.config.terminal_key.label(false);
        }
        if index == 3 {
            items.push(Item::new(
                "Te&rminal",
                &self.config.terminal_key.label(false),
                Action::Terminal(crate::terminal::Action::Toggle),
            ));
            if !self.terminal.tabs.is_empty() {
                items.push(Item::new(
                    "Terminal Activit&y",
                    "F9",
                    Action::Terminal(crate::terminal::Action::Activity),
                ));
            }
        }
        if self.doc().folder.is_some() && index == 2 {
            for item in &mut items {
                if matches!(item.action, Action::Key(Key::Ctrl('g'))) {
                    *item = Item::new(
                        "&Go to Folder…",
                        "Ctrl+L",
                        Action::Folder(crate::folder::Action::Location),
                    );
                }
            }
        }
        if index == 3 && self.can_graphics() {
            let state = if self.config.graphics { "on" } else { "off" };
            items.push(Item::new(
                &format!("Full &Graphics Mode: {state}"),
                "",
                Action::Graphics,
            ));
            if self.can_prose() {
                let state = if self.config.prose { "on" } else { "off" };
                items.push(Item::new(
                    &format!("Prose &View: {state}"),
                    "",
                    Action::Prose,
                ));
            }
        }
        if index == 3 && self.caps.pixels().is_some() {
            use crate::folder::{Action as F, Order};
            items.insert(0, Item::new("&Folder View", "", Action::Folder(F::View)));
            if self.doc().folder.is_some() {
                for (label, a) in [
                    ("Icon View", F::Layout(false)),
                    ("Details View", F::Layout(true)),
                    ("Folders First", F::DirsFirst),
                    ("Sort by Name", F::Sort(Order::Name)),
                    ("Sort by Size", F::Sort(Order::Size)),
                    ("Sort by Date Modified", F::Sort(Order::Date)),
                    ("Sort by Type", F::Sort(Order::Type)),
                    ("Reverse Order", F::Reverse),
                    ("Show Hidden Files", F::Hidden),
                    (
                        if self.following() {
                            "Follow Terminal Folder: on"
                        } else {
                            "Follow Terminal Folder: off"
                        },
                        F::Follow,
                    ),
                ] {
                    items.push(Item::new(label, "", Action::Folder(a)))
                }
            }
        }
        match index {
            0 if self.explorer.panel.is_some() => items.insert(
                items.len() - 1,
                Item::new(
                    "Close Fol&der",
                    "",
                    Action::File(super::FileAction::CloseFolder),
                ),
            ),
            3 => {
                let d = self.doc();
                for item in &mut items {
                    match item.action {
                        Action::Theme => item.label = format!("Theme: {}…", self.config.theme),
                        Action::Eol => item.label.push_str(&format!(": {}", d.format.eol.name())),
                        Action::Bom => {
                            item.label
                                .push_str(if d.format.bom { ": on" } else { ": off" })
                        }
                        _ => {}
                    }
                }
            }
            4 => {
                for (i, d) in self.docs.iter().enumerate() {
                    let mut item = Item::new("", "", Action::Switch(i));
                    item.label = format!(
                        "{} {}{}",
                        if i == self.active { "✓" } else { " " },
                        d.name(),
                        if d.modified() { " ●" } else { "" }
                    );
                    if i < 9 {
                        item.hint = format!("Alt+{}", i + 1);
                        item.mnemonic = char::from_digit(i as u32 + 1, 10)
                    }
                    items.push(item)
                }
            }
            _ => {}
        }
        if index == 3
            && self
                .doc()
                .path
                .as_deref()
                .and_then(crate::csv::delimiter)
                .is_some()
        {
            items.insert(0, Item::key("&Table View (CSV)", "Alt+T", Key::Alt('t')));
            if self.doc().table.is_some() {
                items.insert(1, Item::new("&Freeze Header Row", "", Action::Freeze));
                if !self.doc().readonly {
                    items.insert(2, Item::key("S&ort by Column", "Alt+S", Key::Alt('s')));
                }
            }
        }
        if self.doc().table.is_some() {
            items.retain(|i| {
                !matches!(
                    i.action,
                    Action::Key(
                        Key::Ctrl('d' | '/' | ' ')
                            | Key::CtrlShift('k')
                            | Key::Alt('j' | 'l' | 'z')
                            | Key::Function(2, _)
                    ) | Action::Whitespace
                )
            });
        }
        if index == 1 && self.can_filter() {
            items.push(Item::new(
                "Filter Selection Through Command…",
                "",
                Action::Filter,
            ))
        }
        if index == 0 {
            let mut used: Vec<_> = items.iter().filter_map(|i| i.mnemonic).collect();
            for (path, label) in &self.sessions {
                let mut item = Item::new("", "", Action::Restore(path.clone()));
                item.label = label.clone();
                item.mnemonic = label
                    .chars()
                    .map(|c| c.to_ascii_lowercase())
                    .find(|c| c.is_ascii_alphabetic() && !used.contains(c));
                if let Some(c) = item.mnemonic {
                    used.push(c)
                }
                items.push(item)
            }
            for (i, path) in self.recents.iter().take(9).enumerate() {
                let mut item = Item::new("", "", Action::Recent(path.clone()));
                item.label = format!(
                    "{} {}",
                    i + 1,
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                item.mnemonic = char::from_digit(i as u32 + 1, 10);
                items.push(item)
            }
        }
        if self.doc().table.is_some()
            || self.doc().reader.is_some()
            || self.doc().pager.is_some()
            || self.doc().image.is_some()
        {
            items.retain(|i| !matches!(i.action, Action::Key(Key::Function(12, _))));
        }
        if self.doc().is_svg() {
            items.retain(|item| !matches!(item.action, Action::Key(Key::Alt('t'))));
            if index == 3 {
                let label = if self.doc().showing_vector() {
                    "SVG &Source"
                } else {
                    "SVG &Picture"
                };
                items.insert(0, Item::key(label, "Alt+T", Key::Alt('t')));
            }
            if self.doc().showing_vector() {
                items.retain(|item| {
                    !matches!(
                        item.action,
                        Action::Key(
                            Key::Ctrl(
                                'f' | 'r' | 'g' | 'a' | 'c' | 'x' | 'v' | 'd' | ' ' | '/' | ']'
                            ) | Key::CtrlShift('k')
                                | Key::Alt('l' | 'z' | 'j')
                                | Key::Function(2 | 3 | 12, _)
                                | Key::Nav(_, _)
                        ) | Action::Whitespace
                            | Action::Eol
                            | Action::Bom
                            | Action::Filter
                    )
                });
            }
        }
        if self.doc().reader.is_some() || self.doc().is_rtf() {
            if index == 3 {
                items.insert(
                    0,
                    Item::key("Toggle &Document View", "Alt+T", Key::Alt('t')),
                )
            }
            if self.doc().reader.is_some() {
                if index == 3
                    && let Some(r) = self
                        .doc()
                        .reader
                        .as_ref()
                        .filter(|r| r.kind == crate::formats::Kind::Docx && r.listing.is_some())
                {
                    items.insert(
                        1,
                        Item::new(
                            if r.show_listing {
                                "&Document Contents"
                            } else {
                                "&Archive Contents"
                            },
                            "",
                            Action::Archive,
                        ),
                    );
                }
                items.retain(|item| !matches!(item.action, Action::Revert));
            }
        }
        if let Some(p) = self.doc().pages()
            && index == 3
        {
            items.insert(
                0,
                Item::key(
                    if p.width { "Fit &Page" } else { "Fit &Width" },
                    "W",
                    Key::Char('w'),
                ),
            );
            items.insert(
                1,
                Item::key(
                    if p.select {
                        "&Zoom Tool"
                    } else {
                        "&Select Text"
                    },
                    "S",
                    Key::Char('s'),
                ),
            );
            items.insert(2, Item::key("Zoom &In", "+ ", Key::Char('+')));
            items.insert(3, Item::key("Zoom &Out", "- ", Key::Char('-')));
            items.retain(|i| {
                !matches!(
                    i.action,
                    Action::Whitespace | Action::Key(Key::Alt('l' | 'z') | Key::Function(2, _))
                )
            })
        }
        if self.doc().image.is_some() || self.doc().showing_vector() && self.doc().is_svg() {
            items.retain(|i| {
                !matches!(
                    i.action,
                    Action::Key(Key::Ctrl('g' | 'c' | ' ') | Key::Alt('l')) | Action::Whitespace
                )
            });
            if index == 3 {
                items.insert(0, Item::key("Fit &Width", "W", Key::Char('w')));
                items.insert(1, Item::key("&Fit Image", "0", Key::Char('0')));
                items.insert(2, Item::key("&Actual Size", "1", Key::Char('1')));
                items.insert(3, Item::key("Zoom &In", "+", Key::Char('+')));
                items.insert(4, Item::key("Zoom &Out", "-", Key::Char('-')));
            }
        }
        if self.doc().pager.is_some() || self.doc().image.is_some() {
            items.retain(|i| {
                if i.action == Action::Revert {
                    return self.doc().image.is_some() && self.doc().stamp.is_some();
                }
                !matches!(
                    i.action,
                    Action::Key(
                        Key::Ctrl('f' | 'r' | 'a')
                            | Key::CtrlShift('s')
                            | Key::Alt('t' | 'z')
                            | Key::Function(3, _)
                    )
                )
            });
        }
        items.retain(|i| {
            !self.doc().readonly
                || !matches!(
                    i.action,
                    Action::Key(
                        Key::Ctrl('x' | 'v' | 's' | 'z' | 'y' | 'd' | 'r')
                            | Key::CtrlShift('k')
                            | Key::Alt('j')
                            | Key::Nav(_, _)
                    ) | Action::Eol
                        | Action::Bom
                )
        });
        if self.doc().image.is_some() {
            use crate::picture::Action as P;
            let editable = self.image_protocol().is_some() && !self.config.readonly;
            if index == 1 {
                let mut actions =
                    vec![Item::new("&Copy Image", "Ctrl+C", Action::Picture(P::Copy))];
                if editable {
                    actions.push(if self.editing_picture() {
                        Item::new("&Done Editing", "Esc", Action::Picture(P::Done))
                    } else {
                        Item::new("&Edit Image", "E", Action::Picture(P::Edit))
                    });
                    actions.push(Item::new("&Undo", "Ctrl+Z", Action::Picture(P::Undo)));
                    actions.push(Item::new("&Redo", "Ctrl+Y", Action::Picture(P::Redo)));
                }
                return actions;
            }
            if index == 0 {
                items.insert(
                    1,
                    Item::new(
                        "Save Picture &As…",
                        "Ctrl+Shift+S",
                        Action::Picture(P::SaveAs),
                    ),
                );
                if editable {
                    items.insert(
                        1,
                        Item::new("&Save Picture", "Ctrl+S", Action::Picture(P::Save)),
                    )
                }
            }
        }
        items
    }

    pub(super) fn open_menu(&mut self, index: usize, open: bool) {
        let (x, _) = menu::positions().nth(index).unwrap();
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
        let mut effects = self.run_action(action);
        self.sync_terminal_focus(&mut effects);
        effects
    }
    fn run_action(&mut self, action: Action) -> Vec<Effect> {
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
        self.terminal.activity = None;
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
                    d.show_source();
                    d.set_part(0);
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
            Action::Terminal(_) => unreachable!(),
            // A configured terminal key can override a physical shortcut
            // without removing the corresponding editor menu command.
            Action::Key(k) => return self.dispatch(k, false),
            Action::Folder(a) => return self.folder_action(a),
            Action::Subfolder(path) => {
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
                let n = self
                    .docs
                    .iter()
                    .filter(|d| d.modified() && d.path.is_some() && !d.readonly)
                    .count();
                if n == 0 {
                    self.status = "No named files with unsaved changes".into()
                } else {
                    self.dialog = Some(Dialog::new(
                        Kind::SaveAll,
                        "Save All",
                        &format!(
                            "Save {n} file{} with unsaved changes?",
                            if n > 1 { "s" } else { "" }
                        ),
                        &["Save All", "Cancel"],
                    ))
                }
            }
            Action::Revert
                if self.doc().pager.is_some()
                    || self.doc().image.is_some() && self.doc().stamp.is_none() =>
            {
                self.status = "Paged view is read-only".into()
            }
            Action::Revert => {
                if let Some(path) = self.doc().path.clone() {
                    if self.doc().modified() {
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
            Action::About => {
                self.dialog = Some(Dialog::new(
                    Kind::Message,
                    "About CMeDit",
                    "CMeDit Rust 0.1.0\nModeless terminal editor\nGPL-3.0-only",
                    &["Close"],
                ))
            }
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
                if let Action::Subfolder(p) = &m.items[0].action
                    && let Some(parent) = p.parent()
                {
                    return self.next_crumb(parent, nav == Nav::Right);
                }
                if let Some(i) = m.bar {
                    let len = self.menu_count();
                    self.open_menu(
                        (i + if nav == Nav::Right { 1 } else { len - 1 }) % len,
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
                m.selected = (m.selected + n - 1) % n
            }
            Key::Nav(Nav::Down, _) | Key::Tab => {
                if m.open {
                    m.selected = (m.selected + 1) % n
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
                } else if let Some(it) = m.items.iter().find(|it| it.mnemonic == Some(c)) {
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
                m.selected = if mouse.button == Button::WheelDown {
                    (m.selected + 3).min(n - 1)
                } else {
                    m.selected.saturating_sub(3)
                };
            }
            Key::Mouse(mouse) if mouse.pressed && !mouse.drag => {
                if mouse.button == Button::Left {
                    if mouse.y == 0
                        && let Some(i) = menu::at(mouse.x).filter(|&i| i < self.menu_count())
                    {
                        if !m.open || m.bar != Some(i) {
                            self.open_menu(i, true)
                        }
                        return vec![];
                    }
                    if let Some(i) = m.hit(self.rows, self.cols, mouse.x, mouse.y) {
                        return self.action(m.items[i].action.clone());
                    }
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
            Key::Function(1, _) => {
                self.dialog = Some(Dialog::new(
                    Kind::Message,
                    "Keyboard Help",
                    &HELP.replacen("Ctrl+`", &self.config.terminal_key.label(false), 1),
                    &["Close"],
                ))
            }
            Key::Function(10, m) if m.shift && self.doc().selection().is_some() => self.text_menu(
                self.layout().left + self.doc().desired,
                self.layout().top + self.doc().cursor.line.saturating_sub(self.doc().top.line),
            ),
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
            self.status = format!("Bookmark added at line {}", line.line.saturating_add(1));
        }
    }
}
