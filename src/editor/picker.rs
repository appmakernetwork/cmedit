use super::{Editor, Effect};
use crate::{
    input::{Button, Key, Mods, Nav},
    menu::{self, Action, Item},
    picker::{Choice, Entry, Picker},
};

impl Editor {
    fn commands(&self) -> Vec<Entry> {
        let mut items = Vec::new();
        for (i, _, heading) in menu::slots(self.menu_count()) {
            let mut commands = self.menu_items(i);
            // Some keyboard commands have no row in the original bar.
            // Keep them discoverable without duplicating the dropdown.
            match i {
                1 if self.can_filter() => {
                    commands.push(Item::key("Complete Word", "Ctrl+Space", Key::Ctrl(' ')))
                }
                3 if self.doc().folder.is_some() => commands.push(Item::new(
                    "Show Hidden Files",
                    ".",
                    Action::Folder(crate::folder::Action::Hidden),
                )),
                3 if self.doc().table.is_none() => {
                    let none = Mods::default();
                    commands.extend([
                        Item::key("Toggle Bookmark", "F2", Key::Function(2, none)),
                        Item::key(
                            "Next Bookmark",
                            "Shift+F2",
                            Key::Function(
                                2,
                                Mods {
                                    shift: true,
                                    ..none
                                },
                            ),
                        ),
                        Item::key(
                            "Previous Bookmark",
                            "Ctrl+F2",
                            Key::Function(2, Mods { ctrl: true, ..none }),
                        ),
                    ]);
                }
                4 => commands.extend([
                    Item::key("Next File", "Alt+.", Key::Alt('.')),
                    Item::key("Previous File", "Alt+,", Key::Alt(',')),
                ]),
                _ => {}
            }
            for item in commands {
                if !item.selectable()
                    || matches!(
                        item.action,
                        Action::Key(Key::Ctrl('p') | Key::CtrlShift('p'))
                    )
                {
                    continue;
                }
                let mut label = format!("{heading}: {}", item.label);
                if !item.hint.is_empty() {
                    label.push_str(&format!("  ({})", item.hint))
                }
                items.push(Entry {
                    label,
                    choice: Choice::Command(Box::new(item.action)),
                });
            }
        }
        items
    }
    pub(super) fn picker_root(&self) -> std::path::PathBuf {
        if let Some(folder) = &self.doc().folder {
            folder.dir.clone()
        } else if self.explorer.panel.is_some() {
            self.root.clone()
        } else {
            self.doc()
                .path
                .as_deref()
                .and_then(std::path::Path::parent)
                .filter(|s| !s.as_os_str().is_empty())
                .map_or_else(|| self.root.clone(), Into::into)
        }
    }

    pub fn start_picker(&mut self, commands: bool, switching: bool) -> Vec<Effect> {
        if switching && self.docs.len() < 2 {
            self.status = "No other open files".into();
            return vec![];
        }
        let root = self.picker_root();
        let items = if switching { vec![] } else { self.commands() };
        let mut picker = Picker::new(root.clone(), switching, items);
        if switching {
            for i in self.navigation.others(self.docs.len(), self.active) {
                let d = &self.docs[i];
                let icon = if d.folder.is_some() {
                    "▸"
                } else if d.table.is_some() {
                    "▦"
                } else if d.image.is_some() {
                    "◩"
                } else if d.reader.is_some() {
                    "¶"
                } else {
                    "≡"
                };
                let parent = d
                    .path
                    .as_deref()
                    .or_else(|| d.folder.as_ref().map(|f| f.dir.as_path()))
                    .and_then(std::path::Path::parent)
                    .map(|p| p.to_string_lossy())
                    .unwrap_or_default();
                let dirty = if d.modified() { "●" } else { " " };
                picker.entries.push(Entry {
                    label: format!("{dirty} {icon} {}  {parent}  #{}", d.name(), i + 1),
                    choice: Choice::Command(Box::new(Action::Switch(i))),
                });
            }
            picker.rerank();
        } else {
            if commands {
                picker.field.insert(">")
            }
            picker.seed(
                self.recents
                    .iter()
                    .chain(self.docs.iter().filter_map(|d| d.path.as_ref()))
                    .filter(|p| Some(*p) != self.doc().path.as_ref())
                    .cloned(),
            );
        }
        picker.walking = !switching && !commands;
        self.picker = Some(picker);
        if switching || commands {
            vec![]
        } else {
            vec![Effect::Walk(root)]
        }
    }
    pub(super) fn picker_key(&mut self, key: Key) -> Vec<Effect> {
        let mut picker = self.picker.take().unwrap();
        let (rect, first) = picker.rect(self.rows, self.cols);
        let mut effects = Vec::new();
        let mut choose = false;
        let is_command = picker.command_mode();
        let step = rect.h.saturating_sub(4);
        let max = picker.ranked.len().saturating_sub(1);
        let key = match key {
            Key::Paste(mut text) | Key::Truncated(mut text) => {
                text.retain(|ch| !matches!(ch, '\r' | '\n'));
                Key::Paste(text)
            }
            k => k,
        };
        match key {
            Key::Esc | Key::Ctrl('p') => return vec![Effect::CancelWalk],
            Key::Ctrl('v') => effects.push(Effect::Paste),
            Key::CtrlTab if picker.switching => {
                picker.select((picker.selected + 1) % (max + 1), step)
            }
            Key::Nav(Nav::Down, _) | Key::Tab => picker.select(picker.selected + 1, step),
            Key::Nav(Nav::Up, _) | Key::BackTab => {
                picker.select(picker.selected.saturating_sub(1), step)
            }
            Key::Nav(Nav::Home, _) if picker.definition.is_some() => picker.select(0, step),
            Key::Nav(Nav::End, _) if picker.definition.is_some() => picker.select(max, step),
            Key::Nav(Nav::PageDown, _) => picker.select(picker.selected + step, step),
            Key::Nav(Nav::PageUp, _) => picker.select(picker.selected.saturating_sub(step), step),
            Key::ModEnter => (),
            Key::Enter => choose = true,
            Key::Mouse(m) if m.pressed && !m.drag => {
                if !rect.contains(m.x, m.y) && m.button == Button::Left {
                    return vec![Effect::CancelWalk];
                }
                match m.button {
                    Button::WheelUp => picker.scroll(-3, step),
                    Button::WheelDown => picker.scroll(3, step),
                    Button::Left
                        if m.y >= rect.y + 2 && m.y < rect.y + rect.h.saturating_sub(2) =>
                    {
                        let i = first + (m.y - rect.y - 2);
                        if i < picker.ranked.len() {
                            picker.selected = i;
                            choose = true
                        }
                    }
                    _ => {}
                }
            }
            _ => {
                let old = picker.field.text.clone();
                if picker.field.edit(&key) && picker.field.text != old {
                    if picker.field.text.len() > 4096 {
                        picker.field.text = old;
                        picker.field.cursor = picker.field.text.chars().count();
                    }
                    picker.rerank();
                    if is_command && !picker.command_mode() && !picker.walking && !picker.finished {
                        picker.walking = true;
                        effects.push(Effect::Walk(picker.root.clone()));
                    }
                }
            }
        }
        if choose {
            effects.push(Effect::CancelWalk);
            let Some(entry) = picker.pick() else {
                return effects;
            };
            match entry.choice.clone() {
                Choice::File(path) => effects.push(Effect::Open(path.to_path_buf())),
                Choice::Definition(hit) => {
                    self.push_navigation();
                    effects.push(Effect::DefinitionJump(
                        hit.path,
                        hit.pos,
                        hit.len,
                        hit.version,
                    ))
                }
                Choice::Command(action) => effects.extend(self.action(*action)),
            }
            return effects;
        }
        self.picker = Some(picker);
        effects
    }
}

impl Editor {
    pub(super) fn definition(&mut self, p: crate::buffer::Pos) -> Vec<Effect> {
        let doc = self.doc();
        if doc.image.is_some() || doc.table.is_some() || doc.reader.is_some() || doc.pager.is_some()
        {
            self.status = "Go to Definition works in text files".into();
            return vec![];
        }
        let Some(name) = crate::definition::identifier(&doc.buffer, p) else {
            self.status = "No identifier here to look up".into();
            return vec![];
        };
        let root = self.picker_root();
        let mut picker = Picker::new(root.clone(), false, vec![]);
        picker.definition = Some(name.clone());
        picker.walking = true;
        self.picker = Some(picker);
        self.status.clear();
        vec![Effect::Definitions(name, root)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer::{Buffer, Pos},
        config::Config,
        csv::Cell,
        document::Document,
        input::Mods,
    };

    fn editor() -> Editor {
        let mut e = Editor::new(22, 84, Config::default());
        e.root = "/w".into();
        for file in ["alpha.txt", "beta.txt", "gamma.csv", "delta.txt"] {
            let mut d = Document::new(Buffer::new("one,two\nthree,four"), Default::default());
            d.path = Some(format!("/w/{file}").into());
            e.loaded(d);
        }
        e
    }

    #[test]
    fn switcher_orders_other_documents_survives_close_and_cycles() {
        let mut e = editor();
        assert_eq!(e.docs.len(), 4);
        e.switch(1);
        e.switch(0);
        assert!(e.update(Key::CtrlTab).is_empty());
        let p = e.picker.as_ref().unwrap();
        assert_eq!(p.total, 3);
        assert!(p.pick().unwrap().label.contains("beta.txt"));
        e.update(Key::CtrlTab);
        assert!(
            e.picker
                .as_ref()
                .unwrap()
                .pick()
                .unwrap()
                .label
                .contains("delta.txt")
        );
        e.update(Key::Enter);
        assert_eq!(e.doc().name(), "delta.txt");
        e.update(Key::Alt('0'));
        assert_eq!(e.doc().name(), "alpha.txt");
        e.update(Key::Ctrl('w'));
        assert_eq!(e.doc().name(), "beta.txt");
        e.update(Key::Alt('0'));
        assert_eq!(e.doc().name(), "delta.txt");
        let mut one = Editor::new(22, 84, Config::default());
        one.update(Key::CtrlTab);
        assert!(one.picker.is_none());
    }

    #[test]
    fn history_restores_selection_direction_and_table_rectangle() {
        let mut e = editor();
        e.doc_mut().select(Pos::new(1, 2), Pos::new(0, 1));
        e.switch(2);
        let t = e.doc_mut().table.as_mut().unwrap();
        t.current = Cell::new(1, 1);
        t.anchor = Some(Cell::new(0, 0));
        let alt = Mods {
            alt: true,
            ..Default::default()
        };
        e.update(Key::Nav(Nav::Left, alt));
        assert_eq!(e.active, 3);
        assert_eq!(e.doc().anchor, Some(Pos::new(1, 2)));
        assert_eq!(e.doc().cursor, Pos::new(0, 1));
        e.update(Key::Nav(Nav::Right, alt));
        assert_eq!(e.active, 2);
        let t = e.doc().table.as_ref().unwrap();
        assert_eq!(t.current, Cell::new(1, 1));
        assert_eq!(t.anchor, Some(Cell::new(0, 0)));
        assert_eq!(e.doc().cursor, t.text_position(&e.doc().buffer));
    }

    #[test]
    fn recent_files_are_local_and_palette_starts_discovery_only_once() {
        let mut e = editor();
        e.recents = ["/elsewhere/out", "/w/first", "/w/delta.txt"]
            .into_iter()
            .map(Into::into)
            .collect();
        assert!(
            matches!(e.update(Key::Ctrl('p')).as_slice(),[Effect::Walk(root)] if root==std::path::Path::new("/w"))
        );
        let p = e.picker.as_ref().unwrap();
        assert_eq!(p.pick().unwrap().label, "first");
        assert_eq!(p.total, 4);
        e.update(Key::Esc);
        assert!(e.update(Key::CtrlShift('p')).is_empty());
        assert!(matches!(
            e.update(Key::Backspace).as_slice(),
            [Effect::Walk(_)]
        ));
        assert!(e.update(Key::Char('>')).is_empty());
        assert!(e.update(Key::Backspace).is_empty());
        e.update(Key::Paste("α\nβ\r\n".into()));
        assert_eq!(e.picker.as_ref().unwrap().field.text, "αβ");
        e.update(Key::Enter);
        assert!(e.picker.is_none());
    }
}
