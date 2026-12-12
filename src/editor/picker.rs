use super::{Editor, Effect};
use crate::{
    input::{Button, Key, Nav},
    menu::{Action, TITLES},
    picker::{Choice, Entry, Picker},
};

impl Editor {
    fn commands(&self) -> Vec<Entry> {
        let mut items = Vec::new();
        for (i, heading) in TITLES.iter().enumerate() {
            for item in self.menu_items(i) {
                items.push(Entry {
                    label: format!("{heading}: {}", item.label),
                    hint: item.hint,
                    choice: Choice::Command(item.action),
                });
            }
        }
        items
    }
    pub fn start_picker(&mut self, commands: bool, switching: bool) -> Vec<Effect> {
        let root = self
            .doc()
            .folder
            .as_ref()
            .map_or_else(|| self.root.clone(), |f| f.dir.clone());
        let mut picker = Picker::new(root.clone(), switching, self.commands());
        if switching {
            for (i, d) in self.docs.iter().enumerate() {
                picker.entries.push(Entry {
                    label: d.name(),
                    hint: if d.modified() {
                        "●".into()
                    } else {
                        String::new()
                    },
                    choice: Choice::Command(Action::Switch(i)),
                });
            }
            picker.rerank();
            picker.selected = self.last_active.min(picker.ranked.len().saturating_sub(1));
        } else {
            if commands {
                picker.field.insert(">")
            }
            picker.add_files(
                self.docs
                    .iter()
                    .filter_map(|d| d.path.clone())
                    .chain(self.recents.iter().cloned())
                    .collect(),
            );
            picker.rerank();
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
        match key {
            Key::Esc | Key::Ctrl('p') => return vec![Effect::CancelWalk],
            Key::Ctrl('v') => effects.push(Effect::Paste),
            Key::Nav(Nav::Down, _) | Key::Tab => picker.selected = (picker.selected + 1).min(max),
            Key::Nav(Nav::Up, _) | Key::BackTab => {
                picker.selected = picker.selected.saturating_sub(1)
            }
            Key::Nav(Nav::PageDown, _) => picker.selected = (picker.selected + step).min(max),
            Key::Nav(Nav::PageUp, _) => picker.selected = picker.selected.saturating_sub(step),
            Key::Enter => choose = true,
            Key::Mouse(m) if m.pressed && !m.drag => {
                if !rect.contains(m.x, m.y) {
                    return vec![Effect::CancelWalk];
                }
                match m.button {
                    Button::WheelUp => picker.selected = picker.selected.saturating_sub(3),
                    Button::WheelDown => picker.selected = (picker.selected + 3).min(max),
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
                    if is_command != picker.command_mode() {
                        picker.walking = is_command;
                        effects.push(if is_command {
                            Effect::Walk(picker.root.clone())
                        } else {
                            Effect::CancelWalk
                        });
                    }
                }
            }
        }
        if choose && let Some(entry) = picker.pick() {
            effects.push(Effect::CancelWalk);
            match entry.choice.clone() {
                Choice::File(path) => effects.push(Effect::Open(path)),
                Choice::Definition(path, pos, len, version) => {
                    self.push_navigation();
                    effects.push(Effect::DefinitionJump(path, pos, len, version))
                }
                Choice::Command(action) => effects.extend(self.action(action)),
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
        let (a, b) = doc.buffer.word_range(p);
        let word = doc.buffer.range(a, b);
        if word.len() > 512
            || word
                .chars()
                .next()
                .is_none_or(|c| c != '_' && !c.is_alphabetic())
        {
            self.status = "No identifier here to look up".into();
            return vec![];
        }
        let name = word.into_owned();
        let root = if self.explorer.panel.is_some() {
            self.root.clone()
        } else {
            doc.path
                .as_deref()
                .filter(|p| !p.starts_with(&self.root))
                .and_then(|p| p.parent())
                .map_or_else(|| self.root.clone(), Into::into)
        };
        let mut picker = Picker::new(root.clone(), false, vec![]);
        picker.definition = Some(name.clone());
        picker.walking = true;
        self.picker = Some(picker);
        self.status.clear();
        vec![Effect::Definitions(name, root)]
    }
}
