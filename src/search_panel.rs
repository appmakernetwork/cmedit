//! Search request snapshots, globs, result selection, and matching. A panel
//! may be hidden while a generation is still filling its bounded results.
pub mod documents;
use crate::{
    buffer::{Buffer, Pos},
    dialog::Field,
    document::Stamp,
    regex::Regex,
    search::Pattern,
};
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub struct Query {
    pub root: PathBuf,
    pub term: String,
    pub include: String,
    pub exclude: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub docs: bool,
}
impl Query {
    pub fn compile(&self) -> Result<Matcher, &'static str> {
        if self.term.is_empty() {
            return Err("Enter a search term");
        }
        if self.term.len() > 8192 || self.include.len() + self.exclude.len() > 4096 {
            return Err("Search term or pattern too long");
        }
        if self.regex {
            Ok(Matcher::Regex(Regex::compile(&self.term, self.case)?))
        } else {
            Ok(Matcher::Literal(
                Pattern::new(&self.term, self.case, self.word),
                self.term.chars().count(),
            ))
        }
    }

    pub fn includes(&self, path: &Path) -> bool {
        if self.include.is_empty() && self.exclude.is_empty() {
            return true;
        }
        let relative = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let mut pattern = false;
        let mut ok = false;
        for item in self
            .include
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(exclude) = item.strip_prefix('!') {
                if glob(exclude, &relative) {
                    return false;
                }
            } else {
                pattern = true;
                ok |= glob(item, &relative)
            }
        }
        (!pattern || ok)
            && !self
                .exclude
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .any(|x| glob(x, &relative))
    }
}

// A wildcard transition either skips '*' or consumes one path character.
// Two rows bound memory even on hostile runs of alternating stars and literals.
pub fn glob(pattern: &str, path: &str) -> bool {
    let p = pattern.to_lowercase();
    let s = if p.contains('/') {
        path
    } else {
        path.rsplit('/').next().unwrap_or(path)
    };
    let s = s.chars().collect::<Vec<_>>();
    let mut row = vec![false; s.len() + 1];
    row[0] = true;
    let mut chars = p.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '*' {
            let double = chars.next_if_eq(&'*').is_some();
            if double && chars.next_if_eq(&'/').is_some() {
                let mut started = false;
                for i in 0..s.len() {
                    started |= row[i];
                    row[i + 1] |= started && s[i] == '/';
                }
            } else {
                for i in 0..s.len() {
                    row[i + 1] |= row[i] && (double || s[i] != '/')
                }
            }
        } else {
            for i in (0..s.len()).rev() {
                row[i + 1] = row[i] && (s[i] == c || (c == '?' && s[i] != '/'))
            }
            row[0] = false;
        }
    }
    row[s.len()]
}

pub enum Matcher {
    Literal(Pattern, usize),
    Regex(Regex),
}
impl Matcher {
    pub fn matches(&self, line: &str, limit: usize) -> Vec<(usize, usize)> {
        self.matches_checked(line, limit, &|| false)
    }
    pub(crate) fn matches_checked(
        &self,
        line: &str,
        limit: usize,
        stop: &dyn Fn() -> bool,
    ) -> Vec<(usize, usize)> {
        match self {
            Self::Literal(p, n) => p
                .indices(line.chars(), false)
                .take(limit)
                .map(|col| (col, *n))
                .collect(),
            Self::Regex(rx) => rx.matches_checked(line, limit, false, stop),
        }
    }

    pub fn replace(&self, b: &Buffer, replacement: &str) -> Result<(usize, Buffer), &'static str> {
        self.replace_checked(b, replacement, &|| false)
    }
    pub(crate) fn replace_checked(
        &self,
        b: &Buffer,
        replacement: &str,
        stop: &dyn Fn() -> bool,
    ) -> Result<(usize, Buffer), &'static str> {
        match self {
            Self::Literal(p, _) => Ok(match p.replace_checked(b, replacement, stop)? {
                Some(r) => (r.count, Buffer::new(&r.text)),
                None => (0, b.clone()),
            }),
            Self::Regex(rx) => {
                let mut total = 0;
                let mut out = String::new();
                for i in 0..b.lines() {
                    if i > 0 {
                        out.push('\n')
                    }
                    let (count, text) = rx.replace_checked(&b.line(i), replacement, stop)?;
                    out.push_str(&text);
                    if out.len() > 64 * 1024 * 1024 {
                        return Err("Replacement result too large");
                    }
                    total += count;
                }
                Ok((total, Buffer::new(&out)))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Open(u64, u64),
    Disk(Stamp),
    Document(crate::formats::Kind, Option<Stamp>),
}

#[derive(Debug)]
pub struct Hit {
    pub unit: Option<documents::Unit>,
    pub pos: Pos,
    pub len: usize,
    pub count: usize,
    pub snippet: String,
    pub offset: usize,
}

#[derive(Debug)]
pub struct ResultFile {
    pub path: PathBuf,
    pub version: Version,
    pub hits: Vec<Hit>,
    pub collapsed: bool,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    File(usize),
    Line(usize, usize),
}

#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    pub replace: bool,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub docs: bool,
    pub fields: [Field; 4],
    pub focus: usize,
    pub files: Vec<ResultFile>,
    pub rows: Vec<Row>,
    pub total: usize,
    pub selected: Option<usize>,
    pub top: usize,
    pub last: Option<usize>,
    pub running: bool,
    pub truncated: bool,
    pub snapshot: Option<Query>,
    pub note: String,
}

pub fn skip_note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => " (1 document skipped)".into(),
        _ => format!(" ({n} documents skipped)"),
    }
}

impl ResultFile {
    pub(crate) fn new(path: PathBuf, version: Version) -> Self {
        Self {
            path,
            version,
            hits: vec![],
            collapsed: false,
            count: 0,
        }
    }
    pub fn replaceable(&self) -> bool {
        !matches!(self.version, Version::Document(..)) && !documents::extension(&self.path)
    }
}

pub struct Control {
    pub left: usize,
    pub text: &'static str,
    pub hotkey: char,
    pub active: bool,
}

impl Panel {
    // Right-align complete controls, sharing all coordinates with the mouse.
    // On narrow terminals preserve room for typing and prefer the Doc toggle.
    pub fn controls(&self, width: usize) -> impl Iterator<Item = Control> + use<> {
        let mut end = width.saturating_sub(1);
        [
            ("[⇅R]", 'h', self.replace),
            ("[Doc]", 'd', self.docs),
            ("[.*]", 'x', self.regex),
            ("[W]", 'w', self.word),
            ("[Aa]", 'c', self.case),
        ]
        .into_iter()
        .filter_map(move |(text, hotkey, active)| {
            if hotkey == 'h' && width < 25 {
                return None;
            }
            let left = end.checked_sub(crate::width::cells(text))?;
            if left < 14 {
                return None;
            }
            end = left - 1;
            Some(Control {
                left,
                text,
                hotkey,
                active,
            })
        })
    }
    pub fn field_width(&self, width: usize, index: usize) -> usize {
        match index {
            0 => self
                .controls(width)
                .last()
                .map_or(width.saturating_sub(11), |ctrl| ctrl.left - 10),
            1 if width > 25 => width - 25,
            _ => width.saturating_sub(11),
        }
    }
    pub fn field_position(&self, width: usize, index: usize, x: usize) -> usize {
        let f = &self.fields[index];
        let w = self.field_width(width, index);
        let (off, _) = crate::width::input_window(&f.text, f.cursor, w);
        let mut n = 0;
        let count = f
            .text
            .chars()
            .skip(off)
            .take_while(|&c| {
                n += crate::width::ui_width(n, c);
                n <= x
            })
            .count();
        off + count
    }

    pub fn replaceable_files(&self, which: Option<usize>) -> impl Iterator<Item = &ResultFile> {
        self.files
            .iter()
            .enumerate()
            .filter(move |(i, f)| which.is_none_or(|v| *i == v) && f.replaceable())
            .map(|(_, f)| f)
    }
    pub fn skipped_documents(&self) -> usize {
        self.files.iter().filter(|f| !f.replaceable()).count()
    }

    pub fn query(&self, root: &Path) -> Query {
        Query {
            root: root.into(),
            term: self.fields[0].text.clone(),
            include: self.fields[2].text.clone(),
            exclude: self.fields[3].text.clone(),
            case: self.case,
            word: self.word,
            regex: self.regex,
            docs: self.docs,
        }
    }
    pub fn fresh(&self, root: &Path) -> bool {
        !self.running && !self.truncated && self.snapshot.as_ref() == Some(&self.query(root))
    }
    pub fn summary(&self, root: &Path) -> String {
        if self.running {
            return format!("Searching…  {} results", self.total);
        }
        if self.snapshot.is_some() && self.snapshot.as_ref() != Some(&self.query(root)) {
            return "Search changed — press Enter in Find to refresh before replacing".into();
        }
        if self.snapshot.is_none() {
            return "Enter to search".into();
        }
        format!(
            "{} result{} in {} file{}{}",
            self.total,
            if self.total == 1 { "" } else { "s" },
            self.files.len(),
            if self.files.len() == 1 { "" } else { "s" },
            if self.truncated { " (truncated)" } else { "" }
        )
    }
    pub fn header(&self) -> usize {
        6 + usize::from(self.replace)
    }
    pub fn height(&self, rows: usize) -> usize {
        rows.saturating_sub(3 + self.header()).max(1)
    }
    pub fn add(&mut self, f: ResultFile) {
        let i = self.files.len();
        self.total += f.count;
        self.rows.push(Row::File(i));
        self.rows.extend((0..f.hits.len()).map(|k| Row::Line(i, k)));
        self.files.push(f)
    }
    pub fn rebuild(&mut self) {
        self.rows.clear();
        self.total = 0;
        for (i, file) in self.files.iter().enumerate() {
            self.rows.push(Row::File(i));
            if !file.collapsed {
                self.rows
                    .extend((0..file.hits.len()).map(|k| Row::Line(i, k)))
            }
            self.total += file.count;
        }
        self.selected = self
            .selected
            .map(|j| j.min(self.rows.len().saturating_sub(1)))
            .filter(|_| !self.rows.is_empty());
        self.last = None;
    }
    pub fn scroll(&mut self, height: usize) {
        if let Some(i) = self.selected {
            self.top = self.top.clamp((i + 1).saturating_sub(height), i)
        }
        self.top = self.top.min(self.rows.len().saturating_sub(height));
    }
    pub fn next_hit(&self, prev: bool) -> Option<usize> {
        let n = self.rows.len();
        for j in 0..n {
            let i = if prev {
                (self.last.unwrap_or(0) + n - 1 - j) % n
            } else {
                (self.last.map_or(0, |i| i + 1) + j) % n
            };
            if matches!(self.rows[i], Row::Line(_, _)) {
                return Some(i);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_globs_and_filters() {
        assert!(glob("src/**/*.rs", "src/a.rs"));
        assert!(glob("src/**/*.rs", "src/nested/a.rs"));
        assert!(!glob("src/*.rs", "src/nested/a.rs"));
        assert!(glob("*.rs", "src/nested/a.rs"));
        assert!(!glob("*a*a*a*a*b", &"a".repeat(20000)));
        let q = Query {
            root: "test".into(),
            include: "*.rs,!build/**".into(),
            ..Default::default()
        };
        assert!(q.includes(Path::new("test/dir/file.rs")));
        assert!(!q.includes(Path::new("test/build/file.rs")));
    }
}
