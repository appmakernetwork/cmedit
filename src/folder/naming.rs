//! In-place naming in the grid and details list. The placeholder path is
//! impossible on disk, even if another process creates the suggested name.
use super::{Entry, Folder, Grid, Order, details::columns};
use crate::{
    buffer::byte_at,
    dialog::Rect,
    input::{Key, Nav},
    width,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Naming {
    pub path: PathBuf,
    /// Position of a synthetic new entry, refreshed on sort.
    pub(crate) index: Option<usize>,
    pub folder: bool,
    pub restore: Option<PathBuf>,
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
    pub busy: bool,
    pub note: String,
    original: String,
}

fn stem(name: &str) -> usize {
    let stem = name
        .rsplit_once('.')
        .filter(|(s, ext)| !s.is_empty() && !ext.is_empty())
        .map_or(name, |(s, _)| s);
    stem.chars().count()
}
fn validate(text: &str, windows: bool) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("A name cannot be empty");
    }
    if text == "." || text == ".." {
        return Err("Choose a different name");
    }
    if text.chars().any(char::is_control) {
        return Err("A name cannot contain control characters");
    }
    if text.contains('/') {
        return Err("A name cannot contain /");
    }
    if windows {
        if text.contains(['\\', ':', '*', '?', '"', '<', '>', '|']) {
            return Err("A name contains a character Windows does not allow");
        }
        if text.ends_with(['.', ' ']) || text.trim().is_empty() {
            return Err("A name cannot end in a dot or space");
        }
        let base = text
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || matches!(
            base.strip_prefix("COM")
                .or_else(|| base.strip_prefix("LPT")),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        ) {
            return Err("Windows reserves that name");
        }
    }
    if if windows {
        text.encode_utf16().count()
    } else {
        text.len()
    } > 255
    {
        return Err("The name is too long");
    }
    Ok(())
}
fn suggested(entries: &[Entry], folder: bool) -> String {
    let set: HashSet<_> = entries.iter().map(|e| e.name.to_lowercase()).collect();
    for n in 1..=entries.len() + 1 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let s = if folder {
            format!("New Folder{suffix}")
        } else {
            format!("untitled{suffix}.txt")
        };
        if !set.contains(&s.to_ascii_lowercase()) {
            return s;
        }
    }
    unreachable!()
}
impl Naming {
    fn new(path: PathBuf, folder: bool, restore: Option<PathBuf>) -> Self {
        let original = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut field = Self {
            path,
            index: None,
            folder,
            restore,
            text: String::new(),
            cursor: 0,
            anchor: 0,
            busy: false,
            note: String::new(),
            original,
        };
        if field.creating() {
            field.path.as_mut_os_string().push("\0")
        }
        field.reset();
        field
    }
    pub fn placeholder(&self) -> Entry {
        let mut entry = Entry::new(self.path.clone(), self.folder, 0, 0);
        // A pending new item sorts as the newest entry until the worker
        // supplies its real creation time. Leave the displayed date blank.
        entry.mtime = u64::MAX;
        entry.name = self.original.clone();
        entry.icon = crate::icons::Icon::for_name(&entry.name, self.folder);
        entry.kind = super::Kind::of(Path::new(&self.original), self.folder);
        entry.attempted = true;
        entry
    }
    fn reset(&mut self) {
        self.text.clone_from(&self.original);
        self.anchor = 0;
        self.cursor = if self.folder {
            self.text.chars().count()
        } else {
            stem(&self.text)
        };
        self.note.clear()
    }
    pub fn creating(&self) -> bool {
        self.restore.is_some()
    }
    pub fn unchanged(&self) -> bool {
        !self.creating() && self.text == self.original
    }
    pub fn valid(&self) -> Result<(), &'static str> {
        validate(&self.text, cfg!(windows))
    }
    pub fn status(&self) -> &str {
        if !self.note.is_empty() {
            &self.note
        } else if self.busy {
            "Working…"
        } else if self.creating() {
            "Enter creates · Esc cancels"
        } else {
            "Enter renames · Esc cancels"
        }
    }
    pub fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
    pub fn selected(&self) -> &str {
        let (lo, hi) = self.selection();
        &self.text[byte_at(&self.text, lo)..byte_at(&self.text, hi)]
    }
    fn word(&self, forward: bool) -> usize {
        fn count(mut s: impl Iterator<Item = char>) -> usize {
            let mut n = 0;
            for c in s.by_ref() {
                n += 1;
                if c.is_alphanumeric() {
                    n += s.take_while(|c| c.is_alphanumeric()).count();
                    break;
                }
            }
            n
        }
        let i = byte_at(&self.text, self.cursor);
        if forward {
            self.cursor + count(self.text[i..].chars())
        } else {
            self.cursor - count(self.text[..i].chars().rev())
        }
    }
    fn replace(&mut self, replacement: &str) {
        let (lo, hi) = self.selection();
        let s: String = replacement
            .chars()
            .filter(|ch| !ch.is_control())
            .take(1025)
            .collect();
        if self.text.chars().count() - (hi - lo) + s.chars().count() > 1024 {
            self.note = "The name is too long".into();
            return;
        }
        self.text
            .replace_range(byte_at(&self.text, lo)..byte_at(&self.text, hi), &s);
        self.cursor = lo + s.chars().count();
        self.anchor = self.cursor;
    }
    fn move_to(&mut self, c: usize, extend: bool) {
        self.cursor = c.min(self.text.chars().count());
        if !extend {
            self.anchor = self.cursor
        }
    }
    pub fn click(&mut self, x: usize, w: usize, extend: bool) {
        let (first, _) = width::input_window(&self.text, self.cursor, w);
        let off = width::column(&self.text[byte_at(&self.text, first)..], x, 4);
        self.move_to(first + off, extend)
    }
    pub fn edit(&mut self, key: &Key) {
        self.note.clear();
        let n = self.text.chars().count();
        let (lo, hi) = self.selection();
        match key {
            Key::Char(c) if !c.is_control() => self.replace(&c.to_string()),
            Key::Paste(s) | Key::Truncated(s) => self.replace(s),
            Key::Ctrl('a') | Key::Function(2, _) => {
                self.anchor = 0;
                self.cursor = n
            }
            Key::Ctrl('z') => self.reset(),
            Key::Nav(nav, m) if !matches!(nav, Nav::Delete) => {
                let p = match nav {
                    Nav::Home => 0,
                    Nav::End => n,
                    Nav::Left if m.ctrl => self.word(false),
                    Nav::Right if m.ctrl => self.word(true),
                    Nav::Left if !m.shift && hi > lo => lo,
                    Nav::Right if !m.shift && hi > lo => hi,
                    Nav::Left => self.cursor.saturating_sub(1),
                    Nav::Right => self.cursor + 1,
                    _ => return,
                };
                self.move_to(p, m.shift)
            }
            Key::Ctrl('x' | 'w' | 'u' | 'k' | 'h') | Key::Backspace | Key::Nav(Nav::Delete, _) => {
                if lo == hi {
                    self.anchor = match key {
                        Key::Ctrl('u') => 0,
                        Key::Ctrl('k') => n,
                        Key::Ctrl('w' | 'h') => self.word(false),
                        Key::Nav(Nav::Delete, m) if m.ctrl => self.word(true),
                        Key::Nav(Nav::Delete, _) => (hi + 1).min(n),
                        Key::Backspace => lo.saturating_sub(1),
                        _ => lo,
                    };
                }
                self.replace("")
            }
            _ => {}
        }
    }
}
impl Folder {
    pub fn begin_name(&mut self, new: Option<bool>) {
        if self.naming.is_some() {
            return;
        }
        self.look = None;
        self.drag = None;
        self.typeahead.clear();
        self.clear_marks();
        let old = self.active_path();
        if let Some(dir) = new {
            let path = self.dir.join(suggested(&self.entries, dir));
            let field = Naming::new(path, dir, Some(old));
            self.selected = self.entries.len();
            self.entries.push(field.placeholder());
            self.naming = Some(field);
            self.sort();
        } else if let Some(e) = self.active().filter(|e| e.kind != super::Kind::Parent) {
            self.naming = Some(Naming::new(old, e.dir(), None))
        }
    }
    pub fn end_name(&mut self) {
        if let Some(field) = self.naming.take()
            && let Some(p) = field.restore
        {
            self.entries.retain(|e| e.path != field.path);
            self.revision += 1;
            self.reveal(&p);
        }
    }
    pub fn name_rect(&self, g: Grid) -> Option<Rect> {
        self.naming.as_ref()?;
        let tile = g.rect(self.top, self.selected)?;
        if g.details {
            let mut r = columns(g.x, g.w)
                .into_iter()
                .find(|(order, _)| *order == Order::Name)?
                .1;
            r.y = tile.y;
            r.w = r.w.saturating_sub(1).max(1);
            Some(r)
        } else {
            Some(Rect {
                x: tile.x,
                y: g.label_y(tile),
                w: tile.w,
                h: 1,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;
    #[test]
    fn rules_for_components_use_platform_lengths_and_reservations() {
        for s in ["", ".", "..", "a/b", "a\nb", "x\0"] {
            assert!(validate(s, false).is_err() && validate(s, true).is_err())
        }
        for s in [
            " ",
            "con.txt",
            "CONIN$",
            "conout$.bin",
            "COM1.txt",
            "Lpt²",
            "trailing.",
            "x:y",
            "a\\b",
        ] {
            assert!(
                validate(s, false).is_ok() && validate(s, true).is_err(),
                "{s}"
            )
        }
        assert!(validate(&"中".repeat(85), false).is_ok());
        assert!(validate(&"中".repeat(86), false).is_err());
        assert!(validate(&"🦀".repeat(127), true).is_ok());
        assert!(validate(&"🦀".repeat(128), true).is_err());
        assert_eq!(
            suggested(&[Entry::new("UNTITLED.txt".into(), false, 0, 0)], false),
            "untitled 2.txt"
        );
    }
    #[test]
    fn name_fields_keep_last_extension_and_count_characters() {
        for (name, n) in [
            (".vimrc", 6),
            ("foo.", 4),
            ("a.tar.gz", 5),
            ("Makefile", 8),
            ("中文名.rs", 3),
        ] {
            assert_eq!(stem(name), n)
        }
        let mut f = Naming::new("/w/report.final.txt".into(), false, None);
        assert_eq!(f.selected(), "report.final");
        f.edit(&Key::Paste("abc\t d\nz".into()));
        assert_eq!(f.text, "abc dz.txt");
        f.edit(&Key::Nav(
            Nav::Left,
            Mods {
                ctrl: true,
                ..Default::default()
            },
        ));
        assert_eq!(f.cursor, 4);
        f.edit(&Key::Ctrl('w'));
        assert_eq!(f.text, "dz.txt");
        f.edit(&Key::Ctrl('z'));
        assert_eq!(f.selected(), "report.final");
        f.edit(&Key::Nav(Nav::End, Default::default()));
        f.edit(&Key::Nav(
            Nav::Home,
            Mods {
                shift: true,
                ..Default::default()
            },
        ));
        assert_eq!(f.selected(), f.text);
        f.edit(&Key::Ctrl('x'));
        assert!(f.text.is_empty());
    }
}

#[cfg(test)]
#[path = "../../tests/original/naming.rs"]
pub(crate) mod original_naming;
