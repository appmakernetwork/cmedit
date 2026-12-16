//! A folder search borrows Quick Open's bounded ranking. The backing
//! listing is moved out while filtered, so all ordinary tile and file
//! operations still address the entries actually displayed.
use super::{Entry, Folder};
use crate::{
    dialog::{Field, Rect},
    editor::Layout,
    input::Key,
    picker::{Choice, Picker},
    workspace::Discovery,
};
use std::{collections::HashMap, path::PathBuf};

#[derive(Debug)]
pub struct Search {
    pub focused: bool,
    pub picker: Picker,
    pub generation: u64,
    pub(super) listing: Option<Vec<Entry>>,
    pub(super) restore: Option<PathBuf>,
}

impl Folder {
    pub fn search_field(&self, l: Layout) -> Option<Rect> {
        self.header(l).search
    }
    pub fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.listing.is_some())
    }
    pub fn search_focused(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.focused)
    }

    pub fn start_search(&mut self) {
        self.clear_marks();
        self.drag = None;
        self.typeahead.clear();
        self.location = None;
        self.drop_pending = false;
        if let Some(s) = &mut self.search {
            s.focused = true;
            s.restore = None;
            return;
        }
        self.revision += 1;
        let mut picker = Picker::new(self.dir.clone(), false, vec![]);
        picker.walking = true;
        self.search = Some(Box::new(Search {
            generation: self.revision,
            picker,
            focused: true,
            listing: None,
            restore: None,
        }));
    }
    pub(crate) fn cancel_reveal(&mut self) {
        if let Some(s) = &mut self.search {
            s.restore = None;
        }
    }

    pub fn close_search(&mut self) {
        let Some(mut s) = self.search.take() else {
            return;
        };
        self.clear_marks();
        self.drag = None;
        self.look = None;
        if let Some(list) = s.listing.take() {
            self.entries = list
        }
        self.selected = 0;
        self.top = 0;
        self.revision += 1;
    }

    /// Don't multiply the 50,000-path cap by the number of parked tabs.
    /// Keep the field and the visible matches. Resume with a fresh walk.
    pub fn park_search(&mut self) {
        let Some(s) = &mut self.search else { return };
        let field = std::mem::take(&mut s.picker.field);
        s.picker = Picker::new(self.dir.clone(), false, vec![]);
        s.picker.field = field;
        s.picker.walking = true;
        self.revision += 1;
        s.generation = self.revision;
        if s.listing.is_some() {
            s.restore = self.entries.get(self.selected).map(|e| e.path.clone());
        }
    }

    pub(crate) fn prune_search(&mut self, path: &std::path::Path) {
        let Some(s) = &mut self.search else {
            return;
        };
        if !path.starts_with(&self.dir) {
            return;
        }
        if let Some(list) = &mut s.listing {
            list.retain(|e| !e.path.starts_with(path));
        }
        let active = self.active_path();
        let marked = self.marked_paths();
        let anchor = self.anchor_path();
        self.clear_marks();
        self.entries.retain(|e| !e.path.starts_with(path));
        self.selected = self
            .entries
            .iter()
            .position(|e| e.path == active)
            .unwrap_or(self.selected)
            .min(self.entries.len().saturating_sub(1));
        self.restore_marks(&marked, anchor.as_deref());
        self.park_search();
    }
    pub fn edit_search(&mut self, key: &Key) {
        let Some(s) = &mut self.search else { return };
        let field = &mut s.picker.field;
        let old = field.clone();
        match key {
            Key::Ctrl('x' | 'u') => *field = Field::default(),
            Key::Paste(text) | Key::Truncated(text) => {
                let text: String = text
                    .chars()
                    .filter(|c| !matches!(c, '\r' | '\n'))
                    .take(4096)
                    .collect();
                field.insert(&text)
            }
            _ => {
                field.edit(key);
            }
        }
        // A '>' in a folder must never turn the rows into commands.
        if field.text.starts_with('>') {
            let n = field.text.len() - field.text.trim_start_matches('>').len();
            field.text.drain(..n);
            field.cursor = field.cursor.saturating_sub(n);
        }
        if field.text.len() > 4096 {
            *field = old;
            return;
        }
        if field.text == old.text {
            return;
        }
        s.restore = None;
        s.picker.rerank();
        self.clear_marks();
        self.selected = 0;
        self.top = 0;
        self.sync_results();
    }

    pub fn search_batch(&mut self, batch: Discovery) -> bool {
        let Some(s) = &mut self.search else {
            return false;
        };
        match batch {
            Discovery::Files(paths) => {
                let old = s.picker.total;
                s.picker.add_files(paths);
                if s.picker.field.text.trim().is_empty() {
                    return false;
                }
                let count_changed = old != s.picker.total;
                self.sync_results() || count_changed
            }
            Discovery::Done(capped) => {
                s.picker.truncated |= capped;
                s.picker.finished = true;
                s.picker.walking = false;
                self.sync_results();
                self.search.as_mut().unwrap().restore = None;
                true
            }
        }
    }

    pub(super) fn resume_search(&mut self, field: Field, focus: bool, restore: Option<PathBuf>) {
        self.start_search();
        let s = self.search.as_mut().unwrap();
        s.picker.field = field;
        s.picker.rerank();
        s.focused = focus;
        s.restore = restore;
        self.sync_results();
    }

    fn sync_results(&mut self) -> bool {
        let marked = self.marked_paths();
        let anchor = self.anchor_path();
        let Some(s) = &mut self.search else {
            return false;
        };
        if s.picker.field.text.trim().is_empty() {
            if let Some(base) = s.listing.take() {
                self.entries = base;
                self.revision += 1;
                return true;
            }
            return false;
        }
        let just_opened = s.listing.is_none();
        if just_opened {
            s.listing = Some(std::mem::take(&mut self.entries))
        }
        let paths = || {
            s.picker.ranked.iter().filter_map(|&(_, i)| {
                if let Choice::File(p) = &s.picker.entries[i].choice {
                    Some(p.as_ref())
                } else {
                    None
                }
            })
        };
        if !just_opened && paths().eq(self.entries.iter().map(|e| e.path.as_path())) {
            return false;
        }
        let focused = s.focused;
        let mut restore = s.restore.take();
        let selected = self.entries.get(self.selected).map(|e| e.path.clone());
        let mut old: HashMap<_, _> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|e| (e.path.clone(), e))
            .collect();
        let mut entries = Vec::with_capacity(s.picker.ranked.len());
        for path in paths() {
            let file = old.remove(path).unwrap_or_else(|| {
                let mut file = Entry::new(path.into(), false, 0, 0);
                file.search_hit = true;
                file
            });
            entries.push(file);
        }
        self.selected = if let Some(at) = restore
            .as_ref()
            .and_then(|p| entries.iter().position(|e| &e.path == p))
        {
            restore = None;
            at
        } else if focused {
            0
        } else {
            selected
                .and_then(|p| entries.iter().position(|e| e.path == p))
                .unwrap_or(self.selected)
                .min(entries.len().saturating_sub(1))
        };
        self.search.as_mut().unwrap().restore = restore;
        self.clear_marks();
        self.entries = entries;
        self.restore_marks(&marked, anchor.as_deref());
        self.revision += 1;
        true
    }
}
