//! The path editor stores the user's spelling, including relative prefixes.
//! Only the IO shell resolves paths and lists directories.
use crate::{
    dialog::{Field, Rect},
    editor::Layout,
    width,
};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

pub fn display(dir: &Path, home: Option<&Path>) -> String {
    let typed = home
        .filter(|p| !p.as_os_str().is_empty())
        .and_then(|p| dir.strip_prefix(p).ok())
        .map(|part| Path::new("~").join(part))
        .unwrap_or_else(|| dir.to_owned());
    let mut s = typed.display().to_string();
    if !s.ends_with(std::path::is_separator) {
        s.push(MAIN_SEPARATOR);
    }
    s
}
pub fn expand(home: Option<&Path>, dir: &Path, s: &str) -> PathBuf {
    let p = Path::new(s);
    if let Some(home) = home
        && let Ok(rest) = p.strip_prefix("~")
    {
        home.join(rest)
    } else {
        dir.join(p)
    }
}
fn split(s: &str) -> (&str, &str) {
    let end = s.rfind(std::path::is_separator).map_or(0, |i| i + 1);
    s.split_at(end)
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Request {
    Complete {
        dir: PathBuf,
        fragment: String,
        hidden: bool,
        folded: bool,
    },
    Visit(PathBuf),
    Children {
        dir: PathBuf,
        keep: Option<PathBuf>,
        hidden: bool,
    },
}
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Candidate {
    pub name: String,
    pub folder: bool,
}
impl Candidate {
    pub fn label(&self) -> String {
        let mut s = self.name.clone();
        if self.folder {
            s.push(MAIN_SEPARATOR);
        }
        s
    }
}
#[derive(Debug, Default)]
pub struct Matches {
    pub values: Vec<Candidate>,
    pub common: String,
    pub total: usize,
    pub folded: bool,
}
pub fn complete(entries: Vec<Candidate>, fragment: &str, hidden: bool) -> Matches {
    complete_fold(entries, fragment, hidden, false)
}
pub(crate) fn complete_fold(
    entries: Vec<Candidate>,
    fragment: &str,
    hidden: bool,
    fold_first: bool,
) -> Matches {
    let folded = fragment.to_lowercase();
    let mut partial = vec![];
    let mut exact = false;
    for entry in entries {
        if !hidden && !fragment.starts_with('.') && entry.name.starts_with('.') {
            continue;
        }
        if !fold_first && entry.name.starts_with(fragment) {
            if !exact {
                partial.clear();
                exact = true;
            }
        } else if exact || !entry.name.to_lowercase().starts_with(&folded) {
            continue;
        }
        partial.push(entry)
    }
    partial.sort_by(|a, b| super::natural(&a.name, &b.name));
    let mut common = partial.first().map_or_else(String::new, |e| e.name.clone());
    for candidate in partial.iter().skip(1) {
        if common.is_empty() {
            break;
        }
        let mut end = 0;
        for (a, b) in common.chars().zip(candidate.name.chars()) {
            if !a.to_lowercase().eq(b.to_lowercase()) {
                break;
            }
            end += a.len_utf8();
        }
        common.truncate(end);
    }
    let total = partial.len();
    partial.truncate(500);
    Matches {
        values: partial,
        common,
        total,
        folded: !exact,
    }
}
#[derive(Debug)]
pub struct Location {
    pub field: Field,
    pub pending: bool,
    pub matches: Matches,
    list_width: usize,
    prefix: String,
    pub open: bool,
    pub selected: Option<usize>,
    pub note: String,
}
impl Location {
    pub fn new(dir: &Path, home: Option<&Path>) -> Self {
        let mut field = Field::new("", &display(dir, home));
        field.pristine = false;
        Self {
            field,
            open: false,
            selected: None,
            matches: Matches::default(),
            list_width: 0,
            prefix: String::new(),
            pending: false,
            note: String::new(),
        }
    }
    pub fn clear(&mut self) {
        self.open = false;
        self.pending = false;
        self.selected = None;
        self.matches = Matches::default();
        self.note.clear();
    }
    pub fn set(&mut self, s: String) {
        self.field.cursor = s.chars().count();
        self.field.pristine = false;
        self.field.text = s;
    }
    pub fn request(&mut self, dir: &Path, home: Option<&Path>, hidden: bool, go: bool) -> Request {
        self.pending = true;
        if go {
            return Request::Visit(expand(home, dir, &self.field.text));
        }
        let (prefix, fragment) = split(&self.field.text);
        self.prefix = prefix.to_owned();
        Request::Complete {
            dir: expand(home, dir, prefix),
            fragment: fragment.into(),
            hidden,
            folded: self.matches.folded && self.matches.common == fragment,
        }
    }
    pub fn apply(&mut self, found: Matches) {
        self.clear();
        match found.total {
            0 => self.note = "No matches".into(),
            1 => self.set(format!("{}{}", self.prefix, found.values[0].label())),
            n => {
                self.set(format!("{}{}", self.prefix, found.common));
                self.note = format!("{n} matches: Tab again lists them");
                self.list_width = found
                    .values
                    .iter()
                    .map(|v| width::cells(&v.name) + usize::from(v.folder))
                    .max()
                    .unwrap_or(0)
                    .max(8)
                    + 2;
                self.matches = found;
            }
        }
    }
    pub fn choose(&mut self, index: usize) {
        if let Some(item) = self.matches.values.get(index) {
            let text = format!("{}{}", self.prefix, item.label());
            self.set(text);
            self.selected = Some(index);
        }
    }
    pub fn cycle(&mut self, delta: isize) {
        let n = self.matches.values.len();
        if n == 0 {
            return;
        }
        if !self.open {
            self.open = true;
            self.note.clear();
            return;
        }
        let start = self
            .selected
            .map_or(if delta > 0 { -1 } else { 0 }, |n| n as isize);
        self.choose((start + delta).rem_euclid(n as isize) as usize)
    }
    pub(crate) fn popup(&self, l: Layout) -> Option<Rect> {
        let path = super::header::Header::new(l).path;
        let h = self.rows(l);
        let w = path.w.min(self.list_width);
        (h > 0 && w > 0).then_some(Rect {
            x: path.x,
            y: path.y + 1,
            w,
            h,
        })
    }
    pub fn rows(&self, l: Layout) -> usize {
        if self.open {
            self.matches
                .values
                .len()
                .min(10)
                .min(l.terminal_top.saturating_sub(l.top + 1))
        } else {
            0
        }
    }
    pub fn first(&self, l: Layout) -> usize {
        (self.selected.unwrap_or(0) + 1).saturating_sub(self.rows(l))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn candidates(names: &[&str]) -> Vec<Candidate> {
        names
            .iter()
            .map(|n| Candidate {
                name: n.to_string(),
                folder: false,
            })
            .collect()
    }
    #[test]
    fn exact_or_folded_prefix_with_dotfiles_and_unicode() {
        let names = [".hidden", "Readme", "repo", "report", "草案", "草稿"];
        assert_eq!(complete(candidates(&names), "r", false).common, "repo");
        assert_eq!(
            complete(candidates(&names), "RE", false)
                .common
                .to_lowercase(),
            "re"
        );
        assert_eq!(complete(candidates(&names), "草", false).common, "草");
        assert_eq!(complete(candidates(&names), "", false).total, 5);
        assert_eq!(complete(candidates(&names), "", true).total, 6);
        assert_eq!(complete(candidates(&names), ".", false).total, 1);
        let m = complete(
            (0..501)
                .map(|i| Candidate {
                    name: format!("file{i}"),
                    folder: false,
                })
                .collect(),
            "fi",
            false,
        );
        assert_eq!((m.total, m.values.len()), (501, 500))
    }
    #[test]
    fn relative_prefix_is_preserved_and_tab_wraps() {
        let home = Path::new("/home/editor");
        let dir = home.join("proj");
        assert_eq!(
            display(&dir, Some(home)),
            format!("~{MAIN_SEPARATOR}proj{MAIN_SEPARATOR}")
        );
        assert_eq!(expand(Some(home), &dir, "~"), home);
        assert_eq!(expand(Some(home), &dir, "~user"), dir.join("~user"));
        let mut p = Location::new(&dir, Some(home));
        p.set("../ab".into());
        p.request(&dir, Some(home), false, false);
        p.apply(complete(candidates(&["abcd", "abcx"]), "ab", false));
        assert_eq!(p.field.text, "../abc");
        p.cycle(1);
        assert!(p.open && p.selected.is_none());
        p.cycle(-1);
        assert_eq!(p.field.text, "../abcx");
        p.cycle(1);
        assert_eq!(p.field.text, "../abcd");
    }
}

#[cfg(test)]
#[path = "../../tests/original/dir_nav.rs"]
pub(crate) mod original_dir_nav;
