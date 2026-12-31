//! Build the read-only directory tree from central records alone. Indices
//! into a flat arena keep construction, traversal and destruction off the
//! call stack. Each descendant contributes to its ancestors exactly once.
use super::{Entry, MEMORY, Result};
use crate::width;
use std::{
    borrow::Cow,
    collections::hash_map::RandomState,
    fmt::Write,
    hash::{BuildHasher, Hasher},
};

const MAX_NODES: usize = 250_000;
const MAX_DEPTH: usize = 128;
const MAX_LISTING: usize = 32 * 1024 * 1024;
const MAX_PADDING: usize = 1024;
const NONE: u32 = u32::MAX;

struct Node<'a> {
    name: &'a str,
    size: u128,
    entry: Option<&'a Entry>,
    parent: u32,
    depth: u32,
    files: u32,
    first_child: u32,
    next_sibling: u32,
}

impl Default for Node<'_> {
    fn default() -> Self {
        Self {
            name: "",
            size: 0,
            entry: None,
            parent: 0,
            depth: 0,
            files: 0,
            first_child: NONE,
            next_sibling: NONE,
        }
    }
}

impl Node<'_> {
    #[inline]
    fn dir(&self) -> bool {
        self.first_child != NONE || self.entry.is_some_and(|e| e.directory)
    }

    fn write_saved(&self, out: &mut String) {
        out.clear();
        if let Some(e) = self.entry
            && !self.dir()
            && e.size > e.compressed
        {
            push_u128(out, saved(e.size.into(), e.compressed.into()));
            out.push('%');
        }
    }

    #[inline]
    fn has_date(&self) -> bool {
        let Some(e) = self.entry.filter(|_| !self.dir()) else {
            return false;
        };
        let date = e.modified >> 16;
        ((date >> 5) & 15) != 0 && (date & 31) != 0
    }

    fn write_date(&self, out: &mut String) {
        out.clear();
        let Some(e) = self.entry.filter(|_| !self.dir()) else {
            return;
        };
        let date = e.modified >> 16;
        let time = e.modified & 0xffff;
        let (year, month, day) = (1980 + (date >> 9), (date >> 5) & 15, date & 31);
        if month == 0 || day == 0 {
            return;
        }
        let hour = time >> 11;
        let min = (time >> 5) & 63;
        let buf = [
            b'0' + ((year / 1000) % 10) as u8,
            b'0' + ((year / 100) % 10) as u8,
            b'0' + ((year / 10) % 10) as u8,
            b'0' + (year % 10) as u8,
            b'-',
            b'0' + (month / 10) as u8,
            b'0' + (month % 10) as u8,
            b'-',
            b'0' + (day / 10) as u8,
            b'0' + (day % 10) as u8,
            b' ',
            b'0' + (hour / 10) as u8,
            b'0' + (hour % 10) as u8,
            b':',
            b'0' + (min / 10) as u8,
            b'0' + (min % 10) as u8,
        ];
        out.push_str(std::str::from_utf8(&buf).expect("ascii date"));
    }

    fn write_note(&self, out: &mut String) {
        out.clear();
        if self.dir() {
            write_plural(out, self.files as usize, "file");
            return;
        }
        let Some(e) = self.entry else {
            return;
        };
        if e.encrypted {
            out.push_str("encrypted");
        }
        if !matches!(e.method, 0 | 8) {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(match e.method {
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
                    let _ = write!(out, "method {method}");
                    return;
                }
            });
        }
    }
}

/// Compact open-addressed table mapping `(parent, name)` to node index in
/// `nodes`. Avoids duplicating key pairs in a `HashMap` while using a per-call
/// random seed against hash-collision DoS.
struct NodeIndex {
    hasher: RandomState,
    slots: Vec<u32>,
    count: usize,
}

impl NodeIndex {
    fn slots(count: usize) -> Result<Vec<u32>> {
        let mut slots = Vec::new();
        slots.try_reserve_exact(count).map_err(|_| MEMORY)?;
        slots.resize(count, NONE);
        Ok(slots)
    }
    fn with_capacity(expected: usize) -> Result<Self> {
        let cap = expected.saturating_mul(2).next_power_of_two().max(16);
        Ok(Self {
            hasher: RandomState::new(),
            slots: Self::slots(cap)?,
            count: 0,
        })
    }

    #[inline]
    fn hash(&self, parent: u32, part: &str) -> usize {
        let mut h = self.hasher.build_hasher();
        h.write_u32(parent);
        h.write(part.as_bytes());
        h.finish() as usize
    }

    fn grow(&mut self, nodes: &[Node<'_>]) -> Result<()> {
        let new_cap = (self.slots.len() * 2).max(16);
        let mask = new_cap - 1;
        let mut slots = Self::slots(new_cap)?;
        for &id in &self.slots {
            if id == NONE {
                continue;
            }
            let node = &nodes[id as usize];
            let mut pos = self.hash(node.parent, node.name) & mask;
            while slots[pos] != NONE {
                pos = (pos + 1) & mask;
            }
            slots[pos] = id;
        }
        self.slots = slots;
        Ok(())
    }

    #[inline]
    fn get_or_insert<'a>(
        &mut self,
        nodes: &mut Vec<Node<'a>>,
        parent: u32,
        part: &'a str,
    ) -> Result<Option<u32>> {
        let h = self.hash(parent, part);
        let mask = self.slots.len() - 1;
        let mut pos = h & mask;
        loop {
            let cur = self.slots[pos];
            if cur == NONE {
                break;
            }
            let node = &nodes[cur as usize];
            if node.parent == parent && node.name == part {
                return Ok(Some(cur));
            }
            pos = (pos + 1) & mask;
        }
        if nodes.len() >= MAX_NODES {
            return Ok(None);
        }
        if nodes.len() == nodes.capacity() {
            // Archives often omit the parent directory entries. Adding a
            // few inferred folders shouldn't double a large node array.
            let more = (nodes.len() / 8).max(64).min(MAX_NODES - nodes.len());
            nodes.try_reserve_exact(more).map_err(|_| MEMORY)?;
        }
        let id = nodes.len() as u32;
        let depth = nodes[parent as usize].depth + 1;
        let next_sibling = nodes[parent as usize].first_child;
        nodes[parent as usize].first_child = id;
        nodes.push(Node {
            name: part,
            size: 0,
            entry: None,
            parent,
            depth,
            files: 0,
            first_child: NONE,
            next_sibling,
        });
        if self.count * 3 >= self.slots.len() * 2 {
            self.grow(nodes)?;
            let mask = self.slots.len() - 1;
            pos = h & mask;
            while self.slots[pos] != NONE {
                pos = (pos + 1) & mask;
            }
        }
        self.slots[pos] = id;
        self.count += 1;
        Ok(Some(id))
    }
}

#[inline]
fn has_control(input: &str) -> bool {
    if input.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return false;
    }
    input.contains(char::is_control)
}

fn clean(input: &str) -> Cow<'_, str> {
    if has_control(input) {
        Cow::Owned(input.chars().filter(|c| !c.is_control()).collect())
    } else {
        Cow::Borrowed(input)
    }
}

#[inline]
fn saved(total: u128, packed: u128) -> u128 {
    100 - packed * 100 / total
}

#[inline]
fn push_u128(out: &mut String, mut n: u128) {
    let mut buf = [0u8; 40];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_str(std::str::from_utf8(&buf[i..]).expect("ascii digits"));
}

fn write_plural(out: &mut String, n: usize, what: &str) {
    push_u128(out, n as u128);
    out.push(' ');
    out.push_str(what);
    if n != 1 {
        out.push('s');
    }
}

fn plural(n: usize, what: &str) -> String {
    let mut s = String::with_capacity(16);
    write_plural(&mut s, n, what);
    s
}

#[inline]
fn digits_u128(mut n: u128) -> usize {
    let mut d = 1;
    while n >= 10 {
        n /= 10;
        d += 1;
    }
    d
}

#[inline]
fn size_len(n: u128) -> usize {
    match n {
        0..1024 => digits_u128(n) + 2,
        1024..1048576 => digits_u128(n / 1024) + 5,
        1048576..1073741824 => digits_u128(n / 1048576) + 5,
        _ => digits_u128(n / 1073741824) + 5,
    }
}

fn write_size(out: &mut String, n: u128) {
    out.clear();
    let (factor, suffix) = match n {
        0..1024 => {
            push_u128(out, n);
            out.push_str(" B");
            return;
        }
        1024..1048576 => (1024, " KB"),
        1048576..1073741824 => (1048576, " MB"),
        _ => (1073741824, " GB"),
    };
    push_u128(out, n / factor);
    out.push('.');
    out.push((b'0' + (n * 10 / factor % 10) as u8) as char);
    out.push_str(suffix);
}

fn size(n: u128) -> String {
    let mut s = String::with_capacity(24);
    write_size(&mut s, n);
    s
}

#[inline]
fn push_spaces(out: &mut String, mut n: usize) {
    const SPACES: &str = "                                ";
    while n >= SPACES.len() {
        out.push_str(SPACES);
        n -= SPACES.len();
    }
    if n > 0 {
        out.push_str(&SPACES[..n]);
    }
}

#[inline]
fn ascii_name_cells(name: &str) -> Option<usize> {
    name.bytes()
        .all(|b| (0x20..0x7f).contains(&b))
        .then_some(name.len())
}

struct Columns {
    name: usize,
    size: usize,
    date: usize,
}
impl Columns {
    fn finish_row(
        &self,
        out: &mut String,
        name_cells: usize,
        size: &str,
        saved: &str,
        date: &str,
        note: &str,
    ) {
        push_spaces(
            out,
            self.name.saturating_sub(name_cells) + 2 + self.size.saturating_sub(size.len()),
        );
        out.push_str(size);
        if !note.is_empty() || !date.is_empty() || !saved.is_empty() {
            push_spaces(out, 2 + 5usize.saturating_sub(saved.len()));
            out.push_str(saved);
        }
        if !note.is_empty() {
            out.push_str("  ");
            out.push_str(date);
            push_spaces(out, self.date.saturating_sub(date.len()) + 2);
            out.push_str(note);
        } else if !date.is_empty() {
            out.push_str("  ");
            out.push_str(date);
        }
        out.push('\n')
    }
}

#[inline]
fn cmp_ascii_fold(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ab = a.bytes();
    let mut bb = b.bytes();
    loop {
        match (ab.next(), bb.next()) {
            (Some(x), Some(y)) => {
                let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
        }
    }
}

// Lowercasing a name per comparison is expensive. Keep the sort keys
// in one fallibly allocated buffer, referenced by compact byte ranges.
// The central directory is capped at 64 MiB, including every file name.
fn sort_unicode(kids: &mut [u32], nodes: &[Node<'_>], stop: &dyn Fn() -> bool) -> Result<()> {
    let name = |i: u32| nodes[i as usize].name;
    if kids
        .iter()
        .all(|&i| name(i).chars().all(|c| c.to_lowercase().eq([c])))
    {
        kids.sort_unstable_by_key(|&i| (!nodes[i as usize].dir(), name(i)));
        return Ok(());
    }
    let mut keys = Vec::new();
    keys.try_reserve_exact(kids.len()).map_err(|_| MEMORY)?;
    let mut folded = String::new();
    folded
        .try_reserve_exact(kids.iter().map(|&i| name(i).len()).sum())
        .map_err(|_| MEMORY)?;
    for (n, &i) in kids.iter().enumerate() {
        if n.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        let start = folded.len() as u32;
        let s = name(i);
        if s.contains('Σ') {
            // Only str's lowercase conversion knows the context of
            // Greek final sigma. Keep that temporary to a single name.
            let lower = s.to_lowercase();
            folded.try_reserve(lower.len()).map_err(|_| MEMORY)?;
            folded.push_str(&lower);
        } else {
            for c in s.chars().flat_map(char::to_lowercase) {
                folded.try_reserve(c.len_utf8()).map_err(|_| MEMORY)?;
                folded.push(c);
            }
        }
        keys.push((i, start, folded.len() as u32));
    }
    keys.sort_unstable_by_key(|&(i, lo, hi)| {
        (
            !nodes[i as usize].dir(),
            &folded[lo as usize..hi as usize],
            name(i),
        )
    });
    for (dst, (i, _, _)) in kids.iter_mut().zip(keys) {
        *dst = i;
    }
    Ok(())
}

// Sort siblings before allocating the output. Reuse the tree links for
// display order so a wide directory needs no second stack of pending rows.
fn sort_children(nodes: &mut [Node<'_>], stop: &dyn Fn() -> bool) -> Result<()> {
    let mut kids = Vec::new();
    for parent in 0..nodes.len() {
        let mut child = nodes[parent].first_child;
        if child == NONE || nodes[child as usize].next_sibling == NONE {
            continue;
        }
        if stop() {
            return Err("Listing cancelled");
        }
        kids.clear();
        while child != NONE {
            kids.try_reserve(1).map_err(|_| MEMORY)?;
            kids.push(child);
            child = nodes[child as usize].next_sibling;
        }
        if kids.iter().all(|&k| nodes[k as usize].name.is_ascii()) {
            let folded = kids.iter().all(|&k| {
                !nodes[k as usize]
                    .name
                    .bytes()
                    .any(|c| c.is_ascii_uppercase())
            });
            kids.sort_unstable_by(|&a, &b| {
                let na = &nodes[a as usize];
                let nb = &nodes[b as usize];
                (!na.dir()).cmp(&(!nb.dir())).then_with(|| {
                    if folded {
                        na.name.cmp(nb.name)
                    } else {
                        cmp_ascii_fold(na.name, nb.name)
                    }
                })
            });
        } else {
            sort_unicode(&mut kids, nodes, stop)?;
        }
        let mut next = NONE;
        for &id in kids.iter().rev() {
            nodes[id as usize].next_sibling = next;
            next = id;
        }
        nodes[parent].first_child = next;
    }
    Ok(())
}

pub(super) fn render(
    title: &str,
    bytes: u64,
    entries: &[Entry],
    comment: &str,
    stop: &dyn Fn() -> bool,
) -> Result<String> {
    let mut files = 0usize;
    let mut encrypted = 0usize;
    let mut packed = 0u128;
    let mut total = 0u128;
    let mut cut = false;
    // Sanitising is strictly a display operation. The member lookup must
    // never mistake a similarly named entry for a package component.
    // Only entries containing control characters need an owned copy.
    let mut dirty: Vec<(usize, String)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        if has_control(&e.name) {
            let mut name = String::new();
            name.try_reserve_exact(e.name.len()).map_err(|_| MEMORY)?;
            name.extend(e.name.chars().filter(|c| !c.is_control()));
            dirty.try_reserve(1).map_err(|_| MEMORY)?;
            dirty.push((i, name));
        }
        if !e.directory {
            files += 1;
            total += e.size as u128;
            packed += e.compressed as u128;
            encrypted += usize::from(e.encrypted);
        }
    }
    let init_nodes = entries.len().saturating_add(1).min(MAX_NODES);
    let mut nodes = Vec::new();
    nodes.try_reserve_exact(init_nodes).map_err(|_| MEMORY)?;
    nodes.push(Node::default());
    let mut index = NodeIndex::with_capacity(init_nodes)?;
    let mut dirty_pos = 0usize;
    let mut last_dir = "";
    let mut last_parent = 0u32;
    let mut last_depth = 0usize;
    'entry: for (i, e) in entries.iter().enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        let name: &str = if let Some(&(di, ref cleaned)) = dirty.get(dirty_pos)
            && di == i
        {
            dirty_pos += 1;
            cleaned.as_str()
        } else {
            e.name.as_str()
        };
        let split = name.rsplit_once('/');
        let parent = if split.is_none() && !name.is_empty() {
            let Some(id) = index.get_or_insert(&mut nodes, 0, name)? else {
                cut = true;
                break 'entry;
            };
            id
        } else if !last_dir.is_empty()
            && let Some((dir, file)) = split
            && !file.is_empty()
            && dir == last_dir
            && last_depth < MAX_DEPTH
        {
            let Some(id) = index.get_or_insert(&mut nodes, last_parent, file)? else {
                cut = true;
                break 'entry;
            };
            id
        } else {
            let mut parent = 0u32;
            let components = || name.split('/').filter(|s| !s.is_empty());
            // More than MAX_DEPTH non-empty names require at least
            // that many separators. Avoid a second walk on short paths.
            if name.len() > 2 * MAX_DEPTH && components().nth(MAX_DEPTH).is_some() {
                cut = true;
                continue;
            }
            for part in components() {
                let Some(id) = index.get_or_insert(&mut nodes, parent, part)? else {
                    cut = true;
                    break 'entry;
                };
                parent = id;
            }
            if parent != 0
                && let Some((dir, file)) = split
                && !dir.is_empty()
                && !file.is_empty()
            {
                let dir_node = nodes[parent as usize].parent;
                last_dir = dir;
                last_parent = dir_node;
                last_depth = nodes[dir_node as usize].depth as usize;
            }
            parent
        };
        if parent != 0 {
            nodes[parent as usize].entry.get_or_insert(e);
        }
    }
    drop(index);
    // The tree is final. Release excess node capacity before allocating
    // its listing, particularly for duplicate and implicit directories.
    if nodes.capacity() - nodes.len() >= 1024 {
        nodes.shrink_to_fit();
    }
    let mut columns = Columns {
        name: 7,
        size: 4,
        date: 8,
    };
    let mut dirs = 0usize;
    for i in (1..nodes.len()).rev() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Listing cancelled");
        }
        let node = &mut nodes[i];
        let is_dir = node.dir();
        if is_dir {
            dirs += 1;
        } else if let Some(e) = node.entry {
            node.files = 1;
            node.size = e.size as u128;
            if node.has_date() {
                columns.date = 16;
            }
        }
        // Avoid padding every short row out to one exceptional path.
        let name_cells = ascii_name_cells(node.name).unwrap_or_else(|| width::cells(node.name));
        let w = 4 * node.depth as usize + name_cells + usize::from(is_dir);
        columns.name = columns.name.max(w.min(MAX_PADDING));
        columns.size = columns.size.max(size_len(node.size));
        let (p, n, b) = (node.parent as usize, node.files, node.size);
        nodes[p].files += n;
        nodes[p].size += b;
    }
    sort_children(&mut nodes, stop)?;
    let row = columns.name + columns.size + columns.date + 24;
    let estimated = nodes.len().saturating_mul(row).clamp(256, MAX_LISTING);
    let mut text = String::new();
    text.try_reserve_exact(estimated).map_err(|_| MEMORY)?;
    let _ = write!(
        text,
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
    text.push_str("Name");
    columns.finish_row(&mut text, 4, "Size", "Saved", "Modified", "");
    text.extend(std::iter::repeat_n(
        '─',
        columns.name + columns.size + 5 + columns.date + 6,
    ));
    text.push('\n');

    let mut branches = Vec::with_capacity(MAX_DEPTH);
    let mut size_buf = String::with_capacity(24);
    let mut saved_buf = String::with_capacity(8);
    let mut date_buf = String::with_capacity(16);
    let mut note_buf = String::with_capacity(32);

    let mut id = nodes[0].first_child;
    let mut visited = 0usize;
    while id != NONE {
        if visited.is_multiple_of(512) && stop() {
            return Err("Listing cancelled");
        }
        visited += 1;
        let node = &nodes[id as usize];
        let last = node.next_sibling == NONE;
        let depth = node.depth as usize;
        let is_dir = node.dir();
        branches.truncate(depth - 1);
        let prev = text.len();
        // Display widths exclude UTF-8 expansion in the tree guides
        // and names. Grow in smaller steps for wider-than-planned rows.
        let space = depth * 6 + node.name.len() + row + 128;
        if text.capacity() - prev < space {
            text.try_reserve_exact(space.max(prev / 8))
                .map_err(|_| MEMORY)?;
        }
        for &end in &branches {
            text.push_str(if end { "    " } else { "│   " });
        }
        text.push_str(if last { "└── " } else { "├── " });
        text.push_str(node.name);
        if is_dir {
            text.push('/');
        }
        branches.push(last);
        let name_cells = ascii_name_cells(node.name).map_or_else(
            || width::cells(&text[prev..]),
            |n| 4 * depth + n + usize::from(is_dir),
        );
        write_size(&mut size_buf, node.size);
        node.write_saved(&mut saved_buf);
        node.write_date(&mut date_buf);
        node.write_note(&mut note_buf);
        columns.finish_row(
            &mut text, name_cells, &size_buf, &saved_buf, &date_buf, &note_buf,
        );
        if text.len() > MAX_LISTING {
            cut = true;
            text.truncate(prev);
            break;
        }
        // Descend once per directory. On a leaf, walk up to the nearest
        // unvisited sibling. The root's sibling is always NONE.
        if node.first_child != NONE {
            id = node.first_child;
        } else {
            while id != 0 && nodes[id as usize].next_sibling == NONE {
                id = nodes[id as usize].parent;
            }
            id = nodes[id as usize].next_sibling;
        }
    }
    if cut {
        text.push_str("Listing truncated\n");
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
    fn compact_unicode_keys_preserve_directory_case_and_tie_order() {
        for names in [
            ["枝", "λ", "σ", "é", "α", "β", "ς", "项目"],
            ["ΟΣ", "οσ", "ος", "İ", "i\u{307}", "É", "é", "AΣa"],
            ["東京", "ß", "ẞ", "Title", "title", "ǅ", "ǆ", "TITLE"],
        ] {
            let nodes = names
                .iter()
                .enumerate()
                .map(|(i, &name)| Node {
                    name,
                    first_child: if i % 3 == 0 { 1 } else { NONE },
                    ..Node::default()
                })
                .collect::<Vec<_>>();
            let mut ids = (0..nodes.len() as u32).rev().collect::<Vec<_>>();
            let mut reference = ids.clone();
            reference.sort_by_cached_key(|&i| {
                let node = &nodes[i as usize];
                (!node.dir(), node.name.to_lowercase(), node.name)
            });
            sort_unicode(&mut ids, &nodes, &|| false).unwrap();
            assert_eq!(ids, reference);
        }
    }

    #[test]
    fn implicit_directories_do_not_double_a_large_node_array() {
        let entries = 4096;
        let mut nodes = Vec::with_capacity(entries + 1);
        nodes.push(Node::default());
        let mut index = NodeIndex::with_capacity(entries + 1).unwrap();
        let names: Vec<_> = (0..entries).map(|i| i.to_string()).collect();
        for name in &names {
            index.get_or_insert(&mut nodes, 0, name).unwrap().unwrap();
        }
        let folder = index
            .get_or_insert(&mut nodes, 0, "folder")
            .unwrap()
            .unwrap();
        let child = index
            .get_or_insert(&mut nodes, folder, "0")
            .unwrap()
            .unwrap();
        assert_eq!(
            index.get_or_insert(&mut nodes, folder, "0"),
            Ok(Some(child))
        );
        assert_eq!(nodes[child as usize].parent, folder);
        assert!(nodes.capacity() < entries + entries / 2);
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
    fn short_and_flat_paths_keep_depth_limits_and_directory_order() {
        let prefix = "a/".repeat(MAX_DEPTH - 1);
        let entries = [
            entry("z.txt", 1),
            entry("b.txt", 1),
            entry(&format!("{prefix}x"), 1),
            entry(&format!("{prefix}u/v"), 1),
            entry("b.txt", 4),
        ];
        let list = render("x", 128, &entries, "", &|| false).unwrap();
        assert!(list.contains("└── x "));
        assert!(!list.contains("u/"));
        assert_eq!(list.matches("b.txt").count(), 1);
        assert!(list.find("a/") < list.find("b.txt") && list.find("b.txt") < list.find("z.txt"));
        assert!(list.ends_with("Listing truncated\n"));
    }

    #[test]
    fn one_giant_name_cannot_amplify_every_row() {
        let mut items = vec![entry(&"A".repeat(60000), 0)];
        items.extend((1..1000).map(|i| entry(&i.to_string(), 10)));
        let list = render("x", 1, &items, "", &|| false).unwrap();
        assert!(list.len() < 2 * 1024 * 1024);
        assert!(list.contains("1000 files in 0 folders"));
    }

    #[test]
    fn size_len_matches_formatted_size_across_boundaries() {
        for n in [
            0u128,
            1,
            9,
            10,
            99,
            100,
            999,
            1023,
            1024,
            1025,
            10 * 1024,
            1024 * 1024 - 1,
            1024 * 1024,
            1024 * 1024 * 1024 - 1,
            1024 * 1024 * 1024,
            u64::MAX as u128,
            (u64::MAX as u128) * 1000,
        ] {
            assert_eq!(size_len(n), size(n).len(), "mismatch for {n}: {}", size(n));
        }
    }

    #[test]
    fn ascii_and_unicode_sorting_and_control_char_sanitization() {
        let items = [
            entry("b.txt", 10),
            entry("A.txt", 10),
            entry("a.txt", 10),
            entry("dir/", 0),
            entry("Dir/x\x1b[31m.txt", 5),
            entry("Ā/z.txt", 3),
        ];
        let list = render("mix.zip", 50, &items, "", &|| false).unwrap();
        assert!(!list.contains('\x1b'));
        assert!(list.contains("x[31m.txt"));
        let pos_dir = list.find("Dir/").unwrap();
        let pos_lower_dir = list.find("dir/").unwrap();
        let pos_upper_a = list.find("A.txt").unwrap();
        let pos_lower_a = list.find("a.txt").unwrap();
        let pos_b = list.find("b.txt").unwrap();
        assert!(pos_dir < pos_lower_dir);
        assert!(pos_lower_dir < pos_upper_a);
        assert!(pos_upper_a < pos_lower_a);
        assert!(pos_lower_a < pos_b);
    }
}
