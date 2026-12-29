//! Compile workspace include and exclude rules once per scan. Directory
//! pruning and file filtering are distinct: an exclude can name the
//! directory itself, while an include negation applies to relative paths.
use super::Query;
use crate::{characters::lower, width::break_space, workspace};
use std::{
    borrow::Cow,
    path::{Component, Path, PathBuf},
};

fn lowered(s: &str) -> Cow<'_, str> {
    if s.bytes().all(|b| b.is_ascii() && !b.is_ascii_uppercase()) {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(s.chars().map(lower).collect())
    }
}

struct Glob {
    basename: bool,
    pattern: String,
}
impl Glob {
    fn new(s: &str) -> Self {
        Self {
            basename: !s.contains('/'),
            pattern: lowered(s.trim_start_matches('/')).into_owned(),
        }
    }
    fn matches(&self, path: &str) -> bool {
        let s = if self.basename {
            path.rsplit('/').next().unwrap_or(path)
        } else {
            path.trim_start_matches('/')
        };
        let p = self.pattern.as_str();
        if self.basename
            && let Some(suffix) = p.strip_prefix('*')
            && !suffix.contains(['*', '?'])
        {
            return s.ends_with(suffix);
        }
        if !p.contains(['*', '?']) {
            return s == p;
        }
        // row[j] means that the pattern so far matches the first j
        // scalars of the path. A literal consumes the previous row from
        // the right. A star can extend the current row from the left.
        let text: Vec<_> = s.chars().collect();
        let mut row = vec![false; text.len() + 1];
        row[0] = true;
        let mut chars = p.chars().peekable();
        let mut segment_start = true;
        while let Some(c) = chars.next() {
            if c == '*' {
                let double = chars.next_if_eq(&'*').is_some();
                if double {
                    while chars.next_if_eq(&'*').is_some() {}
                }
                if segment_start && double && chars.next_if_eq(&'/').is_some() {
                    // Only a complete **/ segment can omit its slash.
                    let mut reached = false;
                    for (i, &ch) in text.iter().enumerate() {
                        reached |= row[i];
                        row[i + 1] |= reached && ch == '/';
                    }
                    continue;
                }
                for (i, &ch) in text.iter().enumerate() {
                    row[i + 1] |= row[i] && (double || ch != '/');
                }
            } else {
                for i in (0..text.len()).rev() {
                    row[i + 1] = row[i] && (text[i] == c || c == '?' && text[i] != '/');
                }
                row[0] = false;
            }
            segment_start = c == '/';
        }
        row[text.len()]
    }
}

pub fn glob(pattern: &str, path: &str) -> bool {
    Glob::new(pattern).matches(&lowered(path))
}

pub(crate) fn patterns(field: &str) -> impl Iterator<Item = &str> {
    field
        .split([',', '\n'])
        .map(|p| p.trim_matches(break_space))
        .filter(|s| !s.is_empty())
}

pub struct Scope {
    root: PathBuf,
    include: Vec<Glob>,
    exclude: Vec<Glob>,
    negative: Vec<Glob>,
}

impl Query {
    pub fn scope(&self) -> Scope {
        let mut include = vec![];
        let mut negative = vec![];
        for p in patterns(&self.include) {
            if let Some(excl) = p.strip_prefix('!') {
                if !excl.is_empty() {
                    negative.push(Glob::new(excl))
                }
            } else {
                include.push(Glob::new(p));
            }
        }
        Scope {
            root: self.root.clone(),
            include,
            negative,
            exclude: patterns(&self.exclude).map(Glob::new).collect(),
        }
    }
    pub fn includes(&self, path: &Path) -> bool {
        self.scope().includes(path)
    }
}
impl Scope {
    pub fn includes(&self, path: &Path) -> bool {
        // Apply the same scope to open buffers and walked files. In
        // particular an empty include list never authorizes another root.
        let relative = match path.strip_prefix(&self.root) {
            Ok(rel) => rel,
            Err(_) if self.root == Path::new(".") && path.is_relative() => path,
            Err(_) => return false,
        };
        if relative
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return false;
        }
        let path = relative.to_string_lossy();
        #[cfg(windows)]
        let path = path.replace('\\', "/");
        let path = lowered(&path);
        !path.split('/').any(workspace::default_excluded)
            && (self.include.is_empty() || self.include.iter().any(|g| g.matches(&path)))
            && !self
                .exclude
                .iter()
                .chain(&self.negative)
                .any(|g| g.matches(&path))
    }
    pub fn pruned(&self, name: &str) -> bool {
        if workspace::pruned(name) {
            return true;
        }
        if self.exclude.is_empty() {
            return false;
        }
        let name = lowered(name);
        self.exclude.iter().any(|g| g.matches(&name))
    }
}
