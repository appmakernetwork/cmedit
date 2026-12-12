//! Fuzzy ranking and bounded result list for Go to File, Switch Documents and
//! command mode. Newly discovered files are scored just once for this query.
use crate::{
    dialog::{Field, Rect},
    menu::Action,
    workspace::MAX_FILES,
};
use std::{collections::HashSet, path::PathBuf};

const RESULTS: usize = 256;
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap()
}

pub fn fuzzy(query: &str, path: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let base = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let scan = |start: usize| {
        let mut prev = '/';
        let mut q = query.chars().map(lower).peekable();
        let mut score = 0;
        let mut last = None;
        let mut gap = 0;
        let mut first = 0;
        for (i, (byte, c)) in path[start..].char_indices().enumerate() {
            if Some(&lower(c)) == q.peek() {
                score += 10;
                if matches!(prev, '/' | '\\' | '_' | '-' | '.' | ' ')
                    || c.is_uppercase() && !prev.is_uppercase()
                {
                    score += 12
                }
                if let Some(j) = last {
                    if j + 1 == i {
                        score += 8
                    }
                    gap += i - j - 1;
                } else {
                    first = start + byte;
                    if first >= base {
                        score += 24
                    }
                    if first == base {
                        score += 8
                    }
                }
                last = Some(i);
                q.next();
                if q.peek().is_none() {
                    return Some((score - gap.min(40) as i64, first));
                }
            }
            prev = c;
        }
        None
    };
    let (score, first) = scan(0)?;
    Some(if first < base {
        score.max(scan(base).map_or(score, |x| x.0))
    } else {
        score
    })
}

#[derive(Clone, Debug)]
pub enum Choice {
    File(PathBuf),
    Definition(
        PathBuf,
        crate::buffer::Pos,
        usize,
        crate::search_panel::Version,
    ),
    Command(Action),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub label: String,
    pub hint: String,
    pub choice: Choice,
}

#[derive(Default)]
pub struct Picker {
    pub field: Field,
    pub root: PathBuf,
    pub switching: bool,
    pub walking: bool,
    pub definition: Option<String>,
    pub entries: Vec<Entry>,
    pub commands: Vec<Entry>,
    pub selected: usize,
    pub ranked: Vec<(i64, usize)>,
    pub total: usize,
    seen: HashSet<PathBuf>,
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
    pub fn add_files(&mut self, paths: Vec<PathBuf>) {
        let start = self.entries.len();
        for path in paths {
            if self.entries.len() >= MAX_FILES {
                break;
            }
            if !self.seen.insert(path.clone()) {
                continue;
            }
            let label = path
                .strip_prefix(&self.root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            self.entries.push(Entry {
                label,
                hint: String::new(),
                choice: Choice::File(path),
            });
        }
        if !self.command_mode() {
            self.score(start)
        }
    }
    pub fn add_definitions(&mut self, extra: Vec<Entry>) {
        if self.definition.is_none() {
            return;
        }
        let start = self.entries.len();
        self.entries.extend(extra);
        self.score(start);
    }
    pub fn rerank(&mut self) {
        self.ranked.clear();
        self.selected = 0;
        self.total = 0;
        self.score(0)
    }
    fn score(&mut self, start: usize) {
        let commands = self.command_mode();
        let entries = if commands {
            &self.commands
        } else {
            &self.entries
        };
        let query = if commands {
            self.field.text[1..].trim()
        } else {
            self.field.text.trim()
        };
        let ord = |a: &(i64, usize), b: &(i64, usize)| {
            if query.is_empty() {
                return a.1.cmp(&b.1);
            }
            b.0.cmp(&a.0).then_with(|| {
                let x = &entries[a.1].label;
                let y = &entries[b.1].label;
                x.chars()
                    .count()
                    .cmp(&y.chars().count())
                    .then_with(|| x.cmp(y))
            })
        };
        for (i, entry) in entries.iter().enumerate().skip(start) {
            if let Some(score) = fuzzy(query, &entry.label) {
                self.total += 1;
                let key = (score, i);
                if self.ranked.len() == RESULTS && ord(&key, self.ranked.last().unwrap()).is_ge() {
                    continue;
                }
                let pos = self.ranked.partition_point(|x| ord(x, &key).is_le());
                self.ranked.insert(pos, key);
                self.ranked.truncate(RESULTS);
            }
        }
        self.selected = self.selected.min(self.ranked.len().saturating_sub(1));
    }
    pub fn rect(&self, rows: usize, cols: usize) -> (Rect, usize) {
        let h = rows.saturating_sub(4).clamp(5, 20);
        let r = Rect::centered(rows, cols, h, cols.saturating_sub(8).clamp(16, 84));
        let size = r.h.saturating_sub(4);
        let first = (self.selected + 1).saturating_sub(size);
        (r, first)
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
}
