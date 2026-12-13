//! Build the read-only directory tree from central records alone. Indices
//! into a flat arena keep construction, traversal and destruction off the
//! call stack. Each descendant contributes to its ancestors exactly once.
use super::{Entry, Result};
use crate::width;
use std::{borrow::Cow, collections::HashMap, fmt::Write};

const MAX_NODES: usize = 250_000;
const MAX_DEPTH: usize = 128;
const MAX_LISTING: usize = 32 * 1024 * 1024;
const MAX_PADDING: usize = 1024;

#[derive(Default)]
struct Node<'a> {
    name: &'a str,
    parent: usize,
    depth: usize,
    children: Vec<usize>,
    entry: Option<&'a Entry>,
    size: u128,
    files: usize,
}
impl Node<'_> {
    fn dir(&self) -> bool {
        !self.children.is_empty() || self.entry.is_some_and(|e| e.directory)
    }
    fn saved(&self) -> String {
        match self.entry {
            Some(e) if !self.dir() && e.size > e.compressed => {
                format!("{}%", saved(e.size.into(), e.compressed.into()))
            }
            _ => String::new(),
        }
    }
    fn date(&self) -> String {
        let Some(e) = self.entry.filter(|_| !self.dir()) else {
            return String::new();
        };
        let date = e.modified >> 16;
        let time = e.modified & 0xffff;
        let (year, month, day) = (1980 + (date >> 9), (date >> 5) & 15, date & 31);
        if month == 0 || day == 0 {
            return String::new();
        }
        format!(
            "{year:04}-{month:02}-{day:02} {:02}:{:02}",
            time >> 11,
            (time >> 5) & 63
        )
    }
    fn note(&self) -> String {
        if self.dir() {
            return plural(self.files, "file");
        }
        let Some(e) = self.entry else {
            return String::new();
        };
        let mut note = if e.encrypted {
            "encrypted".to_string()
        } else {
            String::new()
        };
        if !matches!(e.method, 0 | 8) {
            if !note.is_empty() {
                note.push_str(", ")
            }
            note.push_str(match e.method {
                1 => "shrunk",
                6 => "imploded",
                9 => "deflate64",
                12 => "bzip2",
                14 => "lzma",
                93 => "zstd",
                95 => "xz",
                96 => "jpeg",
                98 => "ppmd",
                99 => "aes",
                method => {
                    let _ = write!(note, "method {method}");
                    return note;
                }
            })
        }
        note
    }
}
fn clean(input: &str) -> Cow<'_, str> {
    if input.contains(char::is_control) {
        Cow::Owned(input.chars().filter(|c| !c.is_control()).collect())
    } else {
        Cow::Borrowed(input)
    }
}
fn saved(total: u128, packed: u128) -> u128 {
    100 - packed * 100 / total
}
fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}
fn size(n: u128) -> String {
    let (factor, unit) = match n {
        0..1024 => return format!("{n} B"),
        1024..1048576 => (1024, "KB"),
        1048576..1073741824 => (1048576, "MB"),
        _ => (1073741824, "GB"),
    };
    format!("{}.{} {unit}", n / factor, n * 10 / factor % 10)
}

struct Columns {
    name: usize,
    size: usize,
    date: usize,
}
impl Columns {
    fn row(&self, out: &mut String, name: &str, size: &str, saved: &str, date: &str, note: &str) {
        out.push_str(name);
        out.extend(std::iter::repeat_n(
            ' ',
            self.name.saturating_sub(width::cells(name)),
        ));
        let _ = write!(out, "  {size:>w$}", w = self.size);
        if !note.is_empty() || !date.is_empty() || !saved.is_empty() {
            let _ = write!(out, "  {saved:>5}");
        }
        if !note.is_empty() {
            let _ = write!(out, "  {date:<w$}  {note}", w = self.date);
        } else if !date.is_empty() {
            let _ = write!(out, "  {date}");
        }
        out.push('\n')
    }
}

pub(super) fn render(
    title: &str,
    bytes: u64,
    entries: &[Entry],
    comment: &str,
    stop: &dyn Fn() -> bool,
) -> Result<String> {
    let mut files = 0;
    let mut encrypted = 0;
    let mut packed = 0u128;
    let mut total = 0u128;
    let mut cut = false;
    // Sanitising is strictly a display operation. The member lookup must
    // never mistake a similarly named entry for a package component.
    let mut names = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        names.push(clean(&e.name));
        if !e.directory {
            files += 1;
            total += e.size as u128;
            packed += e.compressed as u128;
            encrypted += usize::from(e.encrypted);
        }
    }
    let mut nodes = vec![Node::default()];
    let mut index = HashMap::new();
    'entry: for (i, (e, name)) in entries.iter().zip(&names).enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        let mut parent = 0;
        let components = || name.split('/').filter(|s| !s.is_empty());
        if components().nth(MAX_DEPTH).is_some() {
            cut = true;
            continue;
        }
        for part in components() {
            if let Some(&id) = index.get(&(parent, part)) {
                parent = id;
            } else {
                if nodes.len() >= MAX_NODES {
                    cut = true;
                    break 'entry;
                }
                let id = nodes.len();
                nodes[parent].children.push(id);
                nodes.push(Node {
                    name: part,
                    parent,
                    depth: nodes[parent].depth + 1,
                    ..Default::default()
                });
                index.insert((parent, part), id);
                parent = id;
            }
        }
        if parent != 0 {
            nodes[parent].entry.get_or_insert(e);
        }
    }
    drop(index);
    let mut columns = Columns {
        name: 7,
        size: 4,
        date: 8,
    };
    let mut dirs = 0;
    for i in (1..nodes.len()).rev() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        let node = &mut nodes[i];
        if node.dir() {
            dirs += 1
        } else if let Some(e) = node.entry {
            node.files = 1;
            node.size = e.size as u128;
            if !node.date().is_empty() {
                columns.date = 16
            }
        }
        // Avoid padding every short row out to one exceptional path.
        let width = 4 * node.depth + width::cells(node.name) + usize::from(node.dir());
        columns.name = columns.name.max(width.min(MAX_PADDING));
        columns.size = columns.size.max(size(node.size).len());
        let (p, n, b) = (node.parent, node.files, node.size);
        nodes[p].files += n;
        nodes[p].size += b;
    }
    let mut text = format!(
        "{}  —  {} archive\n{} in {}  ·  {} uncompressed",
        clean(title),
        size(bytes.into()),
        plural(files, "file"),
        plural(dirs, "folder"),
        size(total)
    );
    if total > packed {
        let _ = write!(text, "  ·  {}% saved", saved(total, packed));
    }
    text.push('\n');
    if encrypted > 0 {
        let noun = if encrypted == 1 { "entry" } else { "entries" };
        let _ = writeln!(
            text,
            "{encrypted} {noun} encrypted — names and sizes are listed, contents are not readable"
        );
    }
    if !comment.is_empty() {
        let _ = writeln!(text, "Comment: {}", clean(comment));
    }
    text.push('\n');
    if nodes.len() == 1 && !cut {
        text.push_str("(this archive is empty)\n");
        return Ok(text);
    }
    columns.row(&mut text, "Name", "Size", "Saved", "Modified", "");
    text.extend(std::iter::repeat_n(
        '─',
        columns.name + columns.size + 5 + columns.date + 6,
    ));
    text.push('\n');

    let mut todo = vec![(0usize, true)];
    let mut branches = Vec::new();
    let mut name = String::new();
    while let Some((i, last)) = todo.pop() {
        if i.is_multiple_of(512) && stop() {
            return Err("Listing cancelled");
        }
        let node = &nodes[i];
        if i > 0 {
            branches.truncate(node.depth - 1);
            name.clear();
            for &end in &branches {
                name.push_str(if end { "    " } else { "│   " })
            }
            name.push_str(if last { "└── " } else { "├── " });
            name.push_str(node.name);
            if node.dir() {
                name.push('/')
            }
            branches.push(last);
            let prev = text.len();
            columns.row(
                &mut text,
                &name,
                &size(node.size),
                &node.saved(),
                &node.date(),
                &node.note(),
            );
            if text.len() > MAX_LISTING {
                cut = true;
                text.truncate(prev);
                break;
            }
        }
        let mut kids = std::mem::take(&mut nodes[i].children);
        kids.sort_by_cached_key(|&k| {
            let child = &nodes[k];
            (!child.dir(), child.name.to_lowercase(), child.name)
        });
        for (j, k) in kids.into_iter().rev().enumerate() {
            todo.push((k, j == 0))
        }
    }
    if cut {
        text.push_str("Listing truncated\n")
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(name: &str, n: u64) -> Entry {
        Entry {
            name: name.to_string(),
            size: n,
            compressed: n / 2,
            method: 8,
            encrypted: false,
            directory: name.ends_with('/'),
            offset: 0,
            crc: 0,
            modified: 0,
        }
    }

    #[test]
    fn folders_aggregate_once_and_dates_and_methods_are_display_only() {
        let mut large = entry("文/lib/item", u64::MAX);
        large.modified = ((44 << 9 | 7 << 5 | 2) << 16) | 12 << 11 | 34 << 5;
        large.method = 93;
        large.encrypted = true;
        let items = [
            entry("file", u64::MAX),
            entry("empty/", 0),
            large,
            entry("ab", 1),
        ];
        let s = render("books.zip", 100, &items, "hello\n\u{1b}world", &|| false).unwrap();
        assert!(s.contains("3 files in 3 folders"));
        assert!(s.contains("34359738367.9 GB uncompressed"));
        assert!(s.contains("1 entry encrypted"));
        assert!(s.contains("Comment: helloworld"));
        assert!(s.contains("├── empty/"));
        assert!(s.contains("2024-07-02 12:34  encrypted, zstd"));
        assert!(s.contains("│   └── lib/"));
        assert!(s.contains("└── file"));
    }

    #[test]
    fn no_recursive_growth_on_untrusted_member_names() {
        let items = [entry(&"z/".repeat(30000), 0), entry("stay.txt", 8)];
        let list = render("x", 128, &items, "", &|| false).unwrap();
        assert!(list.contains("stay.txt"));
        assert!(list.ends_with("Listing truncated\n"));
        assert!(list.len() < 1024);
        assert!(render("x", 128, &items, "", &|| true).is_err());
    }
    #[test]
    fn one_giant_name_cannot_amplify_every_row() {
        let mut items = vec![entry(&"A".repeat(60000), 0)];
        items.extend((1..1000).map(|i| entry(&i.to_string(), 10)));
        let list = render("x", 1, &items, "", &|| false).unwrap();
        assert!(list.len() < 2 * 1024 * 1024);
        assert!(list.contains("1000 files in 0 folders"));
    }
}
