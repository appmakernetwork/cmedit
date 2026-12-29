//! Fuzzy ranking and bounded result list for Go to File, Switch Documents and
//! command mode. Newly discovered files are scored just once for this query.
use crate::{
    dialog::{Field, Rect},
    menu::Action,
    workspace::MAX_FILES,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

const RESULTS: usize = 256;
const SUBSET: usize = 4096;
mod fuzzy;
use fuzzy::Prepared;
pub use fuzzy::{fuzzy, fuzzy_match};

#[derive(Clone, Debug)]
pub struct Definition {
    pub path: PathBuf,
    pub pos: crate::buffer::Pos,
    pub len: usize,
    /// Byte boundary before the separator. Paths may contain spaces.
    pub location_bytes: usize,
    pub version: crate::search_panel::Version,
}

// A file picker can hold 50,000 rows. Keep the large action and
// definition payloads out of the common case and share the real path
// with the deduplication index (including non-UTF-8 names).
#[derive(Clone, Debug)]
pub enum Choice {
    File(Arc<Path>),
    Definition(Box<Definition>),
    Command(Box<Action>),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub label: String,
    pub choice: Choice,
}

#[derive(Default, Debug)]
pub struct Picker {
    pub field: Field,
    pub root: PathBuf,
    pub switching: bool,
    pub walking: bool,
    pub(crate) finished: bool,
    pub definition: Option<String>,
    pub entries: Vec<Entry>,
    pub commands: Vec<Entry>,
    pub selected: usize,
    pub ranked: Vec<(i64, usize)>,
    pub total: usize,
    pub truncated: bool,
    top: usize,
    pinned: bool,
    recent: usize,
    prepared: Vec<Prepared>,
    packed: Vec<u8>,
    narrow: Option<(String, Vec<usize>)>,
    seen: HashMap<Arc<Path>, usize>,
}

impl Picker {
    pub fn new(root: PathBuf, switching: bool, commands: Vec<Entry>) -> Self {
        Self {
            root,
            switching,
            commands,
            ..Self::default()
        }
    }
    pub fn command_mode(&self) -> bool {
        self.definition.is_none() && !self.switching && self.field.text.starts_with('>')
    }
    pub fn title(&self) -> &'static str {
        if self.definition.is_some() {
            "Go to Definition"
        } else if self.command_mode() {
            "Command Palette"
        } else if self.switching {
            "Switch Documents"
        } else {
            "Go to File"
        }
    }
    pub fn choices(&self) -> &[Entry] {
        if self.command_mode() {
            &self.commands
        } else {
            &self.entries
        }
    }
    pub fn pick(&self) -> Option<&Entry> {
        self.choices().get(self.ranked.get(self.selected)?.1)
    }
    fn query(&self) -> &str {
        if self.command_mode() {
            self.field.text[1..].trim()
        } else if self.switching || self.definition.is_some() {
            self.field.text.trim()
        } else {
            &self.field.text
        }
    }
    pub fn positions(&self, i: usize) -> Vec<usize> {
        fuzzy_match(self.query(), &self.choices()[i].label).map_or_else(Vec::new, |v| v.1)
    }

    fn add(&mut self, path: PathBuf, discovered: bool) -> Option<usize> {
        let path: Arc<Path> = path.into();
        let vacant = match self.seen.entry(path.clone()) {
            std::collections::hash_map::Entry::Occupied(o) => {
                let i = *o.get();
                if !discovered || self.prepared[i].discovered {
                    return None;
                }
                self.prepared[i].discovered = true;
                return (!self.query().is_empty()).then_some(i);
            }
            std::collections::hash_map::Entry::Vacant(v) => v,
        };
        if self.entries.len() >= MAX_FILES + self.recent {
            self.truncated = true;
            return None;
        }
        let label = path
            .strip_prefix(&self.root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        #[cfg(windows)]
        let label = label.replace('\\', "/");
        let i = self.entries.len();
        vacant.insert(i);
        self.prepared
            .push(Prepared::new(&label, &mut self.packed, discovered));
        self.entries.push(Entry {
            label,
            choice: Choice::File(path),
        });
        Some(i)
    }
    /// Empty-query recents may include files the walker hasn't reached.
    /// Keep them separate from the searchable set until discovery.
    pub(crate) fn seed(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            if self.recent >= 20 {
                break;
            }
            if path.starts_with(&self.root) && self.add(path, false).is_some() {
                self.recent += 1;
            }
        }
        self.rerank()
    }

    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        let mut added = Vec::with_capacity(paths.len());
        for path in paths {
            if let Some(i) = self.add(path, true) {
                added.push(i)
            }
            if self.truncated {
                break;
            }
        }
        if !self.command_mode() && !added.is_empty() {
            self.narrow = None;
            self.score(added.into_iter(), false);
        }
    }
    pub fn add_definitions(&mut self, extra: Vec<Entry>) {
        if self.definition.is_none() {
            return;
        }
        let start = self.entries.len();
        let limit = crate::definition::MAX_RESULTS;
        self.entries
            .extend(extra.into_iter().take(limit.saturating_sub(start)));
        self.truncated |= self.entries.len() == limit;
        if self.query().is_empty() {
            // Definition sites are already in scan order. A full scan is
            // bounded separately from Quick Open's file ranking.
            self.ranked
                .extend((start..self.entries.len()).map(|i| (0, i)));
            self.total = self.entries.len();
        } else {
            self.score(start..self.entries.len(), false);
        }
    }

    pub fn rerank(&mut self) {
        self.ranked.clear();
        self.selected = 0;
        self.top = 0;
        self.pinned = false;
        self.total = 0;
        let use_subset = !self.command_mode()
            && !self.switching
            && self.definition.is_none()
            && !self.query().is_empty();
        let subset = self.narrow.take();
        if use_subset
            && let Some((prefix, ids)) = subset
            && self.query().starts_with(&prefix)
        {
            self.score(ids.into_iter(), true)
        } else {
            self.score(0..self.choices().len(), use_subset)
        }
    }

    /// Retain 256 ordered file winners, yet count every match. An extension
    /// may narrow from a complete small subset, never from the display list.
    fn score(&mut self, ids: impl Iterator<Item = usize>, narrow: bool) {
        let limit = if self.definition.is_some() {
            crate::definition::MAX_RESULTS
        } else {
            RESULTS
        };
        let selected = if self.pinned {
            self.ranked.get(self.selected).map(|v| v.1)
        } else {
            None
        };
        let files = !self.command_mode() && !self.switching && self.definition.is_none();
        let entries = if self.command_mode() {
            &self.commands
        } else {
            &self.entries
        };
        let q: Vec<_> = self.query().chars().map(crate::characters::lower).collect();
        let mut subset = narrow.then(Vec::new);
        let length = |i: usize| {
            self.prepared
                .get(i)
                .filter(|_| files)
                .map_or_else(|| entries[i].label.chars().count(), |p| p.len)
        };
        let ord = |a: &(i64, usize), b: &(i64, usize)| {
            if q.is_empty() && !files {
                return a.1.cmp(&b.1);
            }
            b.0.cmp(&a.0)
                .then_with(|| length(a.1).cmp(&length(b.1)))
                .then_with(|| entries[a.1].label.cmp(&entries[b.1].label))
                .then_with(|| a.1.cmp(&b.1))
        };
        for i in ids {
            let score = if q.is_empty() {
                if files && i < self.recent {
                    1_000_000 - i as i64
                } else {
                    0
                }
            } else {
                let label = &entries[i].label;
                let value = if files && let Some(p) = self.prepared.get(i) {
                    if !p.discovered {
                        continue;
                    }
                    p.score(&q, label, &self.packed)
                } else {
                    fuzzy::score(&q, label)
                };
                let Some(score) = value else { continue };
                score
            };
            self.total += 1;
            if let Some(v) = &mut subset {
                if v.len() >= SUBSET {
                    subset = None
                } else {
                    v.push(i)
                }
            }
            let key = (score, i);
            if self.ranked.len() == limit && ord(&key, self.ranked.last().unwrap()).is_ge() {
                continue;
            }
            let pos = self.ranked.partition_point(|x| ord(x, &key).is_le());
            self.ranked.insert(pos, key);
            self.ranked.truncate(limit);
        }
        self.narrow = subset.map(|ids| (self.query().to_owned(), ids));
        if let Some(i) = selected
            && let Some(at) = self.ranked.iter().position(|x| x.1 == i)
        {
            self.top = self.top.saturating_add(at).saturating_sub(self.selected);
            self.selected = at;
        }
        self.selected = self.selected.min(self.ranked.len().saturating_sub(1));
    }

    pub fn select(&mut self, index: usize, height: usize) {
        self.pinned = true;
        self.selected = index.min(self.ranked.len().saturating_sub(1));
        self.top = self
            .top
            .min(self.selected)
            .max((self.selected + 1).saturating_sub(height.max(1)));
        self.top = self.top.min(self.ranked.len().saturating_sub(height));
    }
    pub(crate) fn scroll(&mut self, amount: isize, height: usize) {
        self.top = self
            .top
            .saturating_add_signed(amount)
            .min(self.ranked.len().saturating_sub(height));
    }
    pub fn rect(&self, rows: usize, cols: usize) -> (Rect, usize) {
        let n = self.ranked.len();
        let h = (n.clamp(1, rows.saturating_sub(9).max(3)) + 4).min(rows);
        let max_width = if self.definition.is_some() { 96 } else { 76 };
        let w = cols.saturating_sub(4).clamp(40, max_width).min(cols);
        let r = Rect {
            x: (cols - w) / 2,
            y: ((rows - h) / 3).max(1).min(rows - h),
            h,
            w,
        };
        (r, self.top.min(n.saturating_sub(h.saturating_sub(4))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_fuzzy() {
        assert!(fuzzy("edi", "src/Editor.hs").is_some());
        assert!(fuzzy("zzz", "src/Editor.hs").is_none());
        assert!(fuzzy("EDI", "src/editor.hs").is_some());
        assert!(fuzzy("edit", "src/Editor.hs") > fuzzy("edit", "extra/dir/notes.txt"));
        assert!(fuzzy("app", "src/App.hs") > fuzzy("app", "a/p/p/x.txt"));
        assert!(fuzzy("cfg", "src/ConfigFile.hs").is_some());
    }

    #[test]
    fn selective_prefix_uses_every_match_and_invalidates_on_batches() {
        let mut p = Picker::new("/w".into(), false, vec![]);
        p.add_files((1..=500).map(|i| format!("/w/a{i}").into()).collect());
        p.field.text = "a".into();
        p.rerank();
        assert_eq!((p.total, p.ranked.len()), (500, 256));
        assert_eq!(p.narrow.as_ref().unwrap().1.len(), 500);
        p.field.text = "a499".into();
        p.rerank();
        assert_eq!(p.total, 1);
        assert_eq!(p.pick().unwrap().label, "a499");
        p.add_files(vec!["/w/a499x".into()]);
        p.field.text.push('x');
        p.rerank();
        assert_eq!(p.pick().unwrap().label, "a499x");
        p.field.text = "a".into();
        p.rerank();
        assert_eq!(p.total, 501);
    }
    #[test]
    fn rank_preserves_deliberate_selection_and_recents() {
        let mut p = Picker::new("/w".into(), false, vec![]);
        p.seed(
            ["/w/z.rs", "/w/z.rs", "/outside.rs"]
                .into_iter()
                .map(Into::into),
        );
        p.add_files(vec!["/w/long.txt".into(), "/w/longer.txt".into()]);
        assert_eq!(p.pick().unwrap().label, "z.rs");
        p.select(2, 2);
        p.add_files(vec!["/w/a".into(), "/w/z.rs".into()]);
        assert_eq!(p.total, 4);
        assert_eq!(p.pick().unwrap().label, "longer.txt");
        assert_eq!(p.selected, 3);
        p.field.text = "z".into();
        p.rerank();
        assert_eq!(p.total, 1);
        assert_eq!(p.pick().unwrap().label, "z.rs");
        p.add_files(vec!["/w/z.rs".into()]);
        assert_eq!(p.total, 1);
    }
    #[test]
    fn basename_highlights_and_cached_scoring_agree() {
        let mut p = Picker::new("/w".into(), false, vec![]);
        let paths = [
            "cfg/ConfigFile.hs",
            "Σ/Editor.hs",
            "a.B-c",
            "A/B/a-b",
            "界/éÇc",
            "xxxx/İnfo",
            "a/B-F",
            "a/ǅx",
        ];
        p.add_files(paths.iter().map(|s| format!("/w/{s}").into()).collect());
        for query in [
            "cfg", "Σ", "éç", "abc", "ab", "bf", "ed", "İ", "i", "unknown", "ǆx", "eD",
        ] {
            p.field.text = query.into();
            p.rerank();
            let expected = paths.iter().filter(|s| fuzzy(query, s).is_some()).count();
            assert_eq!(p.total, expected);
            for &(score, i) in &p.ranked {
                assert_eq!(
                    fuzzy_match(query, &p.entries[i].label),
                    Some((score, p.positions(i)))
                );
            }
        }
        assert_eq!(
            fuzzy_match("cfg", "c/f/g/ConfigFile.hs").unwrap().1,
            vec![6, 9, 11]
        );
    }
}
