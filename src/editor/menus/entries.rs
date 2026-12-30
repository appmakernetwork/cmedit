//! Actions are filtered against the document that owns the active
//! surface. The command picker and the mouse use this same list.
use super::{Action, Editor, Item, Key, Nav, menu};
use crate::{
    browser::FileAction,
    folder::{Action as Folder, Order},
    input::Mods,
    picture::{Action as Picture, Tool, Turn},
    terminal::{Action as Terminal, SPLIT},
};

fn on(b: bool) -> &'static str {
    if b { "on" } else { "off" }
}

impl Editor {
    pub fn menu_items(&self, index: usize) -> Vec<Item> {
        let mut items = match index {
            0 => self.file_items(),
            1 => self.edit_items(),
            2 => self.find_items(),
            3 => self.view_items(),
            4 => self.window_items(),
            6 => self.terminal_items(false),
            _ => menu::base_items(index),
        };
        menu::tidy(&mut items);
        items
    }

    fn file_items(&self) -> Vec<Item> {
        let d = self.doc();
        let mut items = menu::base_items(0);
        if self.split_host.is_some()
            && let Some(i) = items
                .iter()
                .position(|i| i.action == Action::Terminal(Terminal::Open))
        {
            let action = Action::Terminal(Terminal::HostSplit);
            items.insert(i + 1, Item::new(SPLIT, "", action))
        }
        items.retain_mut(|item| {
            match item.action {
                Action::Terminal(Terminal::Open) if self.terminal.unsupported => return false,
                Action::Terminal(Terminal::Open) => {
                    item.hint = self.config.terminal_key.label(false)
                }
                Action::File(FileAction::CloseFolder) => return self.explorer.panel.is_some(),
                Action::SaveAll => {
                    return self.docs.len() > 1 && self.docs.iter().any(|doc| doc.batch_dirty());
                }
                Action::Revert if d.is_word() => return d.path.is_some(),
                Action::Revert => {
                    return d.path.is_some()
                        && d.source_document().reader.is_none()
                        && d.pager.is_none()
                        && (d.modified() || d.disk_changed)
                        && (d.image.is_none() || d.stamp.is_some());
                }
                Action::Key(Key::Ctrl('s') | Key::CtrlShift('s')) => {
                    if d.folder.is_some() || d.pager.is_some() {
                        return false;
                    }
                    let copy = matches!(item.action, Action::Key(Key::CtrlShift(_)));
                    if d.image.is_some() {
                        if !copy && (self.image_protocol().is_none() || self.config.readonly) {
                            return false;
                        }
                        *item = if copy {
                            Item::new(
                                "Save Picture &As…",
                                "Ctrl+Shift+S",
                                Action::Picture(Picture::SaveAs),
                            )
                        } else {
                            Item::new("&Save Picture", "Ctrl+S", Action::Picture(Picture::Save))
                        };
                    } else if !copy && d.source_document().readonly {
                        return false;
                    } else if copy && d.is_activity() {
                        *item = Item::key("Save a Cop&y…", "Ctrl+Shift+S", Key::CtrlShift('s'));
                    } else if copy && let Some(r) = &d.source_document().reader {
                        *item = Item::key(
                            if r.sheet() {
                                "&Export Sheet as CSV…"
                            } else {
                                "&Export as Text…"
                            },
                            "Ctrl+Shift+S",
                            Key::CtrlShift('s'),
                        );
                    }
                }
                _ => {}
            }
            true
        });
        let Some(tail) = items
            .iter()
            .position(|item| item.action == Action::Key(Key::Ctrl(',')))
        else {
            return items;
        };
        let bottom = items.split_off(tail);
        if !self.sessions.is_empty() {
            let mut taken: Vec<_> = items
                .iter()
                .chain(&bottom)
                .filter_map(|it| it.mnemonic)
                .collect();
            for (path, label) in &self.sessions {
                let mut item = Item::new("", "", Action::Restore(path.clone()));
                item.label = label.clone();
                item.mnemonic = label
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_lowercase())
                    .filter(|c| c.is_ascii_alphabetic() && !taken.contains(c));
                if let Some(c) = item.mnemonic {
                    taken.push(c)
                }
                items.push(item);
            }
            items.push(Item::separator());
        }
        for (i, path) in self
            .recents
            .iter()
            .filter(|p| !self.docs.iter().any(|d| d.path.as_ref() == Some(*p)))
            .take(6)
            .enumerate()
        {
            let mut item = Item::new("", "", Action::Recent(path.clone()));
            let text = path.to_string_lossy();
            let label = if let Some((offset, c)) = text
                .char_indices()
                .rev()
                .nth(43)
                .filter(|&(offset, _)| offset > 0)
            {
                format!("…{}", &text[offset + c.len_utf8()..])
            } else {
                text.into_owned()
            };
            item.label = format!("{} {label}", i + 1);
            item.mnemonic = char::from_digit(i as u32 + 1, 10);
            items.push(item)
        }
        items.push(Item::separator());
        items.extend(bottom);
        items
    }

    fn edit_items(&self) -> Vec<Item> {
        let d = self.doc();
        if d.folder.as_ref().is_some_and(|f| f.search_focused()) {
            return vec![
                Item::key("Cu&t Query", "Ctrl+X", Key::Ctrl('x')),
                Item::key("&Copy Query", "Ctrl+C", Key::Ctrl('c')),
                Item::key("&Paste Text", "Ctrl+V", Key::Ctrl('v')),
            ];
        }
        if self.naming().is_some() {
            return vec![
                Item::key("&Restore Original", "Ctrl+Z", Key::Ctrl('z')),
                Item::key("Cu&t", "Ctrl+X", Key::Ctrl('x')),
                Item::key("&Copy", "Ctrl+C", Key::Ctrl('c')),
                Item::key("&Paste", "Ctrl+V", Key::Ctrl('v')),
                Item::key("Select &All", "Ctrl+A", Key::Ctrl('a')),
            ];
        }
        if d.folder.is_some() {
            return vec![
                Item::key("Cu&t Files", "Ctrl+X", Key::Ctrl('x')),
                Item::key("&Copy Files", "Ctrl+C", Key::Ctrl('c')),
                Item::key("&Paste Files", "Ctrl+V", Key::Ctrl('v')),
                Item::separator(),
                Item::key("Select &All", "Ctrl+A", Key::Ctrl('a')),
            ];
        }
        if d.image.is_some() {
            return self.picture_items();
        }
        let mut items = menu::base_items(1);
        items.retain(|item| match item.action {
            Action::Filter => self.can_filter(),
            Action::Key(Key::Ctrl('c')) => !d.showing_vector() || d.pages().is_some(),
            Action::Key(Key::Ctrl('a')) => {
                d.pager.is_none() && (!d.showing_vector() || d.pages().is_some())
            }
            Action::Key(Key::Ctrl('x' | 'v')) => !d.readonly && !d.showing_vector(),
            Action::Key(Key::Ctrl('z' | 'y')) => {
                !d.source_document().readonly && !d.showing_vector()
            }
            Action::Key(Key::Nav(Nav::Delete, _)) => {
                !d.readonly
                    && !d.showing_vector()
                    && (d.table.as_ref().is_some_and(|t| t.anchor.is_some())
                        || d.table.is_none() && d.selection().is_some())
            }
            Action::Key(_) => self.can_filter(),
            _ => true,
        });
        items
    }

    fn picture_items(&self) -> Vec<Item> {
        let command = |label: &str, hint: &str, a| Item::new(label, hint, Action::Picture(a));
        let mut items = vec![command("&Copy Image", "Ctrl+C", Picture::Copy)];
        if self.image_protocol().is_none() || self.config.readonly {
            return items;
        }
        let editing = self.editing_picture();
        if editing || self.doc().picture.as_ref().is_some_and(|p| p.modified()) {
            items.splice(
                ..0,
                [
                    command("&Undo", "Ctrl+Z", Picture::Undo),
                    command("&Redo", "Ctrl+Y", Picture::Redo),
                    Item::separator(),
                ],
            );
        }
        if editing {
            items.push(Item::separator());
            items.push(command(
                "Cr&op / Straighten…",
                "X",
                Picture::Pick(Tool::Crop),
            ));
            for (label, turn) in [
                ("Rotate &Left 90°", Turn::Left),
                ("Rotate Ri&ght 90°", Turn::Right),
                ("Rotate &180°", Turn::Half),
                ("Flip &Horizontal", Turn::Horizontal),
                ("Flip &Vertical", Turn::Vertical),
            ] {
                items.push(command(label, "", Picture::Turn(turn)));
            }
            items.push(command("Resi&ze Image…", "", Picture::Resize));
        }
        items.push(Item::separator());
        items.push(if editing {
            command("Done Ed&iting", "E", Picture::Done)
        } else {
            command("Edit &Image", "E", Picture::Edit)
        });
        items
    }

    fn find_items(&self) -> Vec<Item> {
        let d = self.doc();
        let picture = d.image.is_some() || d.showing_vector() && d.is_svg();
        let searchable = !picture && d.pager.is_none();
        let source = d.folder.is_none() && d.reader.is_none() && d.table.is_none() && searchable;
        let mut items = menu::base_items(2);
        items.retain_mut(|item| {
            let Action::Key(key) = &item.action else {
                return true;
            };
            match key {
                Key::Ctrl('f') => searchable,
                Key::Function(3, _) => searchable && d.folder.is_none(),
                Key::Ctrl('r') => searchable && !d.readonly && d.reader.is_none(),
                Key::Ctrl(']') | Key::Function(12, _) => source,
                Key::Ctrl('g') if d.folder.is_some() => {
                    *item = Item::new("&Go to Folder…", "Ctrl+L", Action::Folder(Folder::Location));
                    true
                }
                Key::Ctrl('g') => {
                    if let Some(unit) = d.unit() {
                        *item = Item::key(&format!("&Go to {unit}…"), "Ctrl+G", Key::Ctrl('g'));
                    }
                    !picture && (d.reader.is_none() || d.unit().is_some())
                }
                Key::Function(8, _) => {
                    source
                        && (!self.issues.terminal.is_empty()
                            || !self.issues.attached.is_empty()
                            || self.config.lint
                                && d.path.as_deref().is_some_and(|path| {
                                    crate::lint::TOOLS.iter().any(|&tool| {
                                        self.config.lint_tools[tool as usize] && tool.matches(path)
                                    })
                                }))
                }
                _ => true,
            }
        });
        if self.panel.total > 0 {
            let plain = Mods::default();
            let shift = Mods {
                shift: true,
                ..plain
            };
            items.extend([
                Item::key("Return to Results", "F7", Key::Function(7, plain)),
                Item::key("Next Result", "F11", Key::Function(11, plain)),
                Item::key("Previous Result", "Shift+F11", Key::Function(11, shift)),
            ]);
        }
        items
    }

    fn view_items(&self) -> Vec<Item> {
        let d = self.doc();
        let mut items = Vec::new();
        let toggle = |label: &str| Item::key(label, "Alt+T", Key::Alt('t'));
        let csv = d.path.as_deref().and_then(crate::csv::delimiter).is_some();
        if csv && d.reader.is_none() && d.pager.is_none() && d.image.is_none() {
            items.push(toggle("&Table View (CSV)"));
        }
        if d.table.is_some() || csv && d.reader.is_none() && d.pager.is_none() && d.image.is_none()
        {
            items.push(Item::new("&Freeze Header Row", "", Action::Freeze));
            if d.table.is_some() && !d.readonly {
                items.push(Item::key("S&ort by Column", "Alt+S", Key::Alt('s')));
            }
        }
        if d.is_svg() {
            items.push(toggle(if d.showing_vector() {
                "SVG &Source"
            } else {
                "SVG &Picture"
            }));
        } else if d.is_rtf() {
            items.push(toggle("For&matted View (RTF)"));
        }
        if let Some(r) = &d.reader {
            if r.pages.is_some() {
                items.push(toggle(if d.pages().is_some() {
                    "&Reflow View"
                } else {
                    "&Page View"
                }));
            }
            if let Some(p) = d.pages() {
                items.push(Item::key(
                    if p.width { "Fit Pa&ge" } else { "F&it Width" },
                    "W",
                    Key::Char('w'),
                ));
                items.push(Item::key(
                    if p.select {
                        "Drag &Zooms"
                    } else {
                        "Drag Selects Te&xt"
                    },
                    "S",
                    Key::Char('s'),
                ));
            }
            if r.listing.is_some() {
                let title = if r.show_listing {
                    "&Document View"
                } else {
                    "&Archive Contents"
                };
                items.push(if r.pages.is_some() {
                    Item::new(title, "", Action::Archive)
                } else {
                    toggle(title)
                });
            }
        }
        items.push(Item::separator());
        let text = d.table.is_none()
            && d.reader.is_none()
            && d.folder.is_none()
            && d.image.is_none()
            && !d.showing_vector()
            && d.pager.is_none();
        items.extend(
            menu::base_items(3)
                .into_iter()
                .filter(|item| text || item.action == Action::Key(Key::Ctrl('b'))),
        );
        if self.caps.pixels().is_some() {
            items.push(Item::new("Fol&der View", "", Action::Folder(Folder::View)));
            if d.folder.is_some() {
                self.folder_view_items(&mut items);
            }
        }
        if self.can_graphics() {
            items.push(Item::new(
                &format!("Full &Graphics Mode: {}", on(self.config.graphics)),
                "",
                Action::Graphics,
            ));
            if self.can_prose() {
                items.push(Item::new(
                    &format!("Prose &View: {}", on(self.config.prose)),
                    "",
                    Action::Prose,
                ));
            }
        }
        items.push(Item::new(
            "Te&rminal",
            &self.config.terminal_key.label(false),
            Action::Terminal(Terminal::Toggle),
        ));
        items.push(Item::new(
            "Terminal Activit&y",
            if self.terminal.focused {
                "Shift+F9"
            } else {
                "F9"
            },
            Action::Terminal(Terminal::Activity),
        ));
        items.push(Item::separator());
        if !d.readonly && (text || d.table.is_some()) {
            items.push(Item::new(
                &format!("Line E&ndings: {}", d.format.eol.name()),
                "",
                Action::Eol,
            ));
            items.push(Item::new(
                &format!("&UTF-8 BOM: {}", on(d.format.bom)),
                "",
                Action::Bom,
            ));
        }
        items.push(Item::new(
            &format!("The&me: {}…", self.config.theme),
            "",
            Action::Theme,
        ));

        if d.image.is_some() || d.showing_vector() {
            items.push(Item::separator());
            if d.pages().is_none() {
                items.push(Item::key("Fit Width", "W", Key::Char('w')));
                items.push(Item::key("Actual Size", "1", Key::Char('1')));
            }
            items.push(Item::key("Zoom In", "+", Key::Char('+')));
            items.push(Item::key("Zoom Out", "-", Key::Char('-')));
            items.push(Item::key("Reset Zoom", "0", Key::Char('0')));
        }
        items
    }

    fn folder_view_items(&self, items: &mut Vec<Item>) {
        let f = self.doc().folder.as_ref().unwrap();
        let mut add =
            |label: &str, hint: &str, a| items.push(Item::new(label, hint, Action::Folder(a)));
        add(
            &format!("Fo&llow Terminal Folder: {}", on(self.following())),
            "",
            Folder::Follow,
        );
        let (label, key) = if f.details {
            ("&Grid View", "Ctrl+1")
        } else {
            ("Deta&ils View", "Ctrl+2")
        };
        add(
            label,
            if self.caps.extended_keys { key } else { "" },
            Folder::Layout(!f.details),
        );
        if !f.searching() {
            for (name, order) in [
                ("Sort by &Name", Order::Name),
                ("Sort by D&ate Modified", Order::Date),
                ("Sort by Si&ze", Order::Size),
                ("Sort by Ty&pe", Order::Type),
            ] {
                let hint = if order != f.order {
                    ""
                } else if order.descending(f.reverse) {
                    "↓"
                } else {
                    "↑"
                };
                add(name, hint, Folder::Sort(order));
            }
            add("Re&verse Order", "Alt+Shift+S", Folder::Reverse);
            add(
                &format!("Folders &First: {}", on(f.dirs_first)),
                "",
                Folder::DirsFirst,
            );
        }
    }

    fn window_items(&self) -> Vec<Item> {
        let mut items = Vec::with_capacity(self.docs.len() + 2);
        for (i, d) in self.docs.iter().enumerate() {
            let mut item = Item::new("", "", Action::Switch(i));
            let mark = if i == self.active { "✓" } else { " " };
            let dirty = if d.modified() { "●" } else { " " };
            item.label = format!("{mark} {} {dirty} {}", i + 1, d.name());
            items.push(item);
        }
        items.extend(menu::base_items(4));
        items
    }
}
