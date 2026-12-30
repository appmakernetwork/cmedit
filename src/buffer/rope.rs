//! Persistent AVL rope. Leaves never exceed 4096 bytes and end on a UTF-8
//! boundary. Editing a shared leaf copies only its path to the root. During
//! a run of typing that path can be reused in place.
use std::{borrow::Cow, sync::Arc};

const LEAF: usize = 4096;
// Avoid copying many offsets into every retained undo checkpoint.
const EDIT_BREAKS: usize = 96;
// On leaves with very short lines, direct offsets can cost twice as
// much as the text. Keep cumulative counts per block in those leaves.
const DIRECT: usize = 256;
const BLOCK: usize = 32;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Size {
    pub bytes: usize,
    pub chars: usize,
    pub breaks: usize,
}

impl std::ops::Add for Size {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            bytes: self.bytes + rhs.bytes,
            chars: self.chars + rhs.chars,
            breaks: self.breaks + rhs.breaks,
        }
    }
}

#[derive(Clone, Debug)]
enum Content {
    Leaf(String, Vec<u16>),
    Branch(Rope, Rope),
}

#[derive(Clone, Debug)]
struct Node {
    size: Size,
    height: u8,
    simple: bool,
    content: Content,
}

#[derive(Clone, Debug)]
pub(super) struct Rope(Arc<Node>);

// In a printable ASCII document every character column is exactly one cell.
// Track this fact independently of the byte/character count (tabs are ASCII).
fn simple(text: &str) -> bool {
    text.bytes()
        .all(|b| (b' '..=b'~').contains(&b) || b == b'\n')
}

fn newline_mask(bytes: &[u8; BLOCK]) -> u32 {
    let mut mask = 0;
    for (i, &b) in bytes.iter().enumerate() {
        mask |= u32::from(b == b'\n') << i;
    }
    mask
}

fn dense_start(text: &str, ends: &[u16], line: usize) -> usize {
    let block = ends.partition_point(|&n| (n as usize) < line);
    let prior = if block == 0 {
        0
    } else {
        ends[block - 1] as usize
    };
    let start = block * BLOCK;
    // Block boundaries can fall inside UTF-8. Split only at a newline.
    let bytes = &text.as_bytes()[start..];
    let mut mask = if let Some(group) = bytes.first_chunk::<BLOCK>() {
        newline_mask(group)
    } else {
        let mut last = [0; BLOCK];
        last[..bytes.len()].copy_from_slice(bytes);
        newline_mask(&last)
    };
    for _ in prior + 1..line {
        mask &= mask - 1;
    }
    start + mask.trailing_zeros() as usize + 1
}

fn index(text: &str, breaks: &mut Vec<u16>) -> (Size, bool) {
    debug_assert!(text.len() <= LEAF);
    // Classify each block once, then allocate only the needed index.
    let (groups, tail) = text.as_bytes().as_chunks::<BLOCK>();
    let mut masks = [0u32; LEAF / BLOCK];
    let mut plain = true;
    for (mask, bytes) in masks.iter_mut().zip(groups) {
        *mask = newline_mask(bytes);
        plain &= bytes.iter().fold(true, |ok, &b| {
            ok & ((b' '..=b'~').contains(&b) | (b == b'\n'))
        });
    }
    for (i, &b) in tail.iter().enumerate() {
        if b == b'\n' {
            masks[groups.len()] |= 1 << i;
        } else {
            plain &= (b' '..=b'~').contains(&b);
        }
    }
    let count = masks.iter().map(|x| x.count_ones()).sum::<u32>() as usize;
    breaks.clear();
    if count > DIRECT {
        // Extend to the leaf limit. Appending a run without any new
        // lines can still reuse the index when it crosses a block.
        let mut sum = 0u16;
        breaks.extend(masks.iter().map(|bits| {
            sum += bits.count_ones() as u16;
            sum
        }));
    } else if count > 0 {
        breaks.reserve_exact(count);
        for (block, &bits) in masks[..text.len().div_ceil(BLOCK)].iter().enumerate() {
            let mut mask = bits;
            while mask != 0 {
                breaks.push((BLOCK * block + mask.trailing_zeros() as usize) as u16);
                mask &= mask - 1;
            }
        }
    }
    let size = Size {
        bytes: text.len(),
        chars: if plain {
            text.len()
        } else {
            text.chars().count()
        },
        breaks: count,
    };
    (size, plain)
}

fn balanced(nodes: &[Rope]) -> Rope {
    if nodes.len() == 1 {
        return nodes[0].clone();
    }
    let (a, b) = nodes.split_at(nodes.len() / 2);
    Rope::branch(balanced(a), balanced(b))
}

fn leaf_end(text: &str) -> usize {
    let end = text.floor_char_boundary(LEAF);
    text[..end]
        .rfind('\n')
        .map(|n| n + 1)
        .filter(|&n| n >= LEAF / 2)
        .unwrap_or(end)
}

// Leave at most one leaf pending. This makes the leaf boundaries independent
// of the filesystem's read sizes, including for a split multi-byte character.
fn full_leaves<'a>(mut text: &'a str, leaves: &mut Vec<Rope>) -> &'a str {
    while text.len() > LEAF {
        let cut = leaf_end(text);
        leaves.push(Rope::leaf(&text[..cut]));
        text = &text[cut..];
    }
    text
}
#[derive(Default)]
pub(super) struct Builder {
    leaves: Vec<Rope>,
    pending: String,
}
impl Builder {
    pub(super) fn push(&mut self, mut s: &str) {
        // Join only the carry across reads. The rest of a large input
        // goes straight to its final leaves, without a second full copy.
        while !self.pending.is_empty() && self.pending.len() + s.len() > LEAF {
            let old = self.pending.len();
            let n = s.floor_char_boundary(LEAF - old);
            self.pending.push_str(&s[..n]);
            let cut = leaf_end(&self.pending);
            self.leaves.push(Rope::leaf(&self.pending[..cut]));
            if cut >= old {
                self.pending.clear();
                s = &s[cut - old..];
            } else {
                self.pending.drain(..cut);
                s = &s[n..];
            }
        }
        self.pending.push_str(full_leaves(s, &mut self.leaves));
    }
    pub(super) fn finish(mut self) -> (Rope, bool) {
        let final_newline = self.pending.ends_with('\n');
        if final_newline {
            self.pending.pop();
        }
        (self.into_rope(), final_newline)
    }
    pub(super) fn into_rope(mut self) -> Rope {
        if !self.pending.is_empty() || self.leaves.is_empty() {
            self.leaves.push(Rope::leaf(&self.pending))
        }
        balanced(&self.leaves)
    }
}

impl Rope {
    fn leaf(text: &str) -> Self {
        let mut breaks = Vec::new();
        let (size, simple) = index(text, &mut breaks);
        Self(Arc::new(Node {
            size,
            height: 1,
            simple,
            content: Content::Leaf(text.into(), breaks),
        }))
    }

    pub fn new(text: &str) -> Self {
        if text.len() <= LEAF {
            return Self::leaf(text);
        }
        let mut leaves = Vec::with_capacity(text.len() / LEAF + 1);
        let last = full_leaves(text, &mut leaves);
        leaves.push(Self::leaf(last));
        balanced(&leaves)
    }
    pub fn simple(&self) -> bool {
        self.0.simple
    }
    pub fn size(&self) -> Size {
        self.0.size
    }

    fn branch(left: Self, right: Self) -> Self {
        debug_assert!(left.0.height.abs_diff(right.0.height) <= 1);
        let size = left.size() + right.size();
        let height = 1 + left.0.height.max(right.0.height);
        Self(Arc::new(Node {
            size,
            height,
            simple: left.simple() && right.simple(),
            content: Content::Branch(left, right),
        }))
    }

    fn children(&self) -> (Self, Self) {
        let Content::Branch(a, b) = &self.0.content else {
            unreachable!("AVL rotation on a leaf")
        };
        (a.clone(), b.clone())
    }

    // Join has changed one child's height by at most one. Rotate once or twice.
    fn balance(a: Self, b: Self) -> Self {
        if a.0.height > b.0.height + 1 {
            let (l, r) = a.children();
            if l.0.height >= r.0.height {
                Self::branch(l, Self::branch(r, b))
            } else {
                let (x, y) = r.children();
                Self::branch(Self::branch(l, x), Self::branch(y, b))
            }
        } else if b.0.height > a.0.height + 1 {
            let (l, r) = b.children();
            if r.0.height >= l.0.height {
                Self::branch(Self::branch(a, l), r)
            } else {
                let (x, y) = l.children();
                Self::branch(Self::branch(a, x), Self::branch(y, r))
            }
        } else {
            Self::branch(a, b)
        }
    }

    pub(super) fn join(a: Self, b: Self) -> Self {
        if a.size().bytes == 0 {
            return b;
        }
        if b.size().bytes == 0 {
            return a;
        }
        if a.0.height > b.0.height + 1 {
            let (l, r) = a.children();
            Self::balance(l, Self::join(r, b))
        } else if b.0.height > a.0.height + 1 {
            let (l, r) = b.children();
            Self::balance(Self::join(a, l), r)
        } else if a.size().bytes + b.size().bytes <= LEAF
            && a.size().breaks + b.size().breaks <= EDIT_BREAKS
            && a.0.height == 1
            && b.0.height == 1
        {
            let mut text = String::with_capacity(a.size().bytes + b.size().bytes);
            text.push_str(a.at(0).0);
            text.push_str(b.at(0).0);
            Self::leaf(&text)
        } else {
            Self::branch(a, b)
        }
    }

    fn split(&self, byte: usize) -> (Self, Self) {
        if byte == 0 {
            return (Self::leaf(""), self.clone());
        }
        if byte == self.size().bytes {
            return (self.clone(), Self::leaf(""));
        }
        match &self.0.content {
            Content::Leaf(s, _) => (Self::leaf(&s[..byte]), Self::leaf(&s[byte..])),
            Content::Branch(a, b) => {
                let n = a.size().bytes;
                match byte.cmp(&n) {
                    std::cmp::Ordering::Less => {
                        let (l, r) = a.split(byte);
                        (l, Self::join(r, b.clone()))
                    }
                    std::cmp::Ordering::Equal => (a.clone(), b.clone()),
                    std::cmp::Ordering::Greater => {
                        let (l, r) = b.split(byte - n);
                        (Self::join(a.clone(), l), r)
                    }
                }
            }
        }
    }

    fn edit_leaf(&mut self, lo: usize, hi: usize, text: &str) -> bool {
        if self.0.height == 1 && self.size().breaks >= EDIT_BREAKS && text.contains('\n') {
            return false;
        }
        let node = Arc::make_mut(&mut self.0);
        match &mut node.content {
            Content::Leaf(s, breaks) => {
                let new_len = s.len() - (hi - lo) + text.len();
                if new_len > LEAF || new_len == 0 {
                    return false;
                }
                // No newline indexes change when appending a single-line run.
                if lo == s.len() && !text.contains('\n') {
                    s.push_str(text);
                    node.size.bytes = new_len;
                    node.size.chars += text.chars().count();
                    node.simple &= simple(text);
                } else {
                    s.replace_range(lo..hi, text);
                    (node.size, node.simple) = index(s, breaks);
                }
            }
            Content::Branch(a, b) => {
                let n = a.size().bytes;
                let changed = if hi <= n {
                    a.edit_leaf(lo, hi, text)
                } else if lo >= n {
                    b.edit_leaf(lo - n, hi - n, text)
                } else {
                    false
                };
                if !changed {
                    return false;
                }
                node.size = a.size() + b.size();
                node.simple = a.simple() && b.simple();
            }
        }
        true
    }

    pub fn replace(&mut self, lo: usize, hi: usize, text: &str) {
        if lo == hi && text.is_empty() {
            return;
        }
        if text.len() <= LEAF && self.edit_leaf(lo, hi, text) {
            return;
        }
        let (left, rest) = self.split(lo);
        let (_, right) = rest.split(hi - lo);
        *self = Self::join(Self::join(left, Self::new(text)), right);
    }

    /// Leaf containing a byte, and total size of all preceding leaves.
    pub(super) fn at(&self, mut byte: usize) -> (&str, Size) {
        let mut tree = self;
        let mut prefix = Size::default();
        loop {
            match &tree.0.content {
                Content::Leaf(s, _) => return (s, prefix),
                Content::Branch(a, b) => {
                    if byte < a.size().bytes {
                        tree = a
                    } else {
                        byte -= a.size().bytes;
                        prefix = prefix + a.size();
                        tree = b
                    }
                }
            }
        }
    }

    pub fn line_start(&self, mut line: usize) -> Size {
        if line == 0 {
            return Size::default();
        }
        if line > self.size().breaks {
            return self.size();
        }
        let mut tree = self;
        let mut prefix = Size::default();
        loop {
            match &tree.0.content {
                Content::Leaf(s, breaks) => {
                    let bytes = if tree.size().breaks > DIRECT {
                        dense_start(s, breaks, line)
                    } else {
                        breaks[line - 1] as usize + 1
                    };
                    let chars = if tree.size().bytes == tree.size().chars {
                        bytes
                    } else {
                        s[..bytes].chars().count()
                    };
                    return prefix
                        + Size {
                            bytes,
                            chars,
                            breaks: line,
                        };
                }
                Content::Branch(a, b) => {
                    if line <= a.size().breaks {
                        tree = a
                    } else {
                        line -= a.size().breaks;
                        prefix = prefix + a.size();
                        tree = b
                    }
                }
            }
        }
    }

    pub fn char_byte(&self, mut i: usize) -> usize {
        let mut tree = self;
        let mut base = 0;
        loop {
            if i >= tree.size().chars {
                return base + tree.size().bytes;
            }
            if tree.size().bytes == tree.size().chars {
                return base + i;
            }
            match &tree.0.content {
                Content::Leaf(s, _) => return base + s.char_indices().nth(i).unwrap().0,
                Content::Branch(a, b) => {
                    if i < a.size().chars {
                        tree = a
                    } else {
                        i -= a.size().chars;
                        base += a.size().bytes;
                        tree = b
                    }
                }
            }
        }
    }

    pub fn slices(&self, mut lo: usize, hi: usize) -> impl Iterator<Item = &str> {
        std::iter::from_fn(move || {
            if lo >= hi {
                return None;
            }
            let (s, prefix) = self.at(lo);
            let start = lo - prefix.bytes;
            lo = hi.min(prefix.bytes + s.len());
            Some(&s[start..lo - prefix.bytes])
        })
    }

    pub fn range(&self, lo: usize, hi: usize) -> Cow<'_, str> {
        let mut slices = self.slices(lo, hi);
        let first = slices.next().unwrap_or("");
        if first.len() == hi - lo {
            return Cow::Borrowed(first);
        }
        let mut result = String::with_capacity(hi - lo);
        result.push_str(first);
        result.extend(slices);
        Cow::Owned(result)
    }

    pub fn same(&self, other: &Self) -> bool {
        if Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if self.size() != other.size() {
            return false;
        }
        // Most overwrite edits affect just one leaf on the shared tree.
        if let (Content::Branch(a, b), Content::Branch(x, y)) = (&self.0.content, &other.0.content)
            && a.size().bytes == x.size().bytes
        {
            return a.same(x) && b.same(y);
        }
        self.slices(0, self.size().bytes)
            .flat_map(str::bytes)
            .eq(other.slices(0, other.size().bytes).flat_map(str::bytes))
    }

    #[cfg(test)]
    pub fn check(&self) {
        match &self.0.content {
            Content::Leaf(s, bs) => {
                let mut breaks = Vec::new();
                assert_eq!((self.size(), self.simple()), index(s, &mut breaks));
                assert_eq!(bs, &breaks);
                assert_eq!(self.0.height, 1);
                assert_eq!(self.simple(), simple(s));
            }
            Content::Branch(a, b) => {
                a.check();
                b.check();
                assert_ne!(a.size().bytes, 0);
                assert_ne!(b.size().bytes, 0);
                assert_eq!(self.size(), a.size() + b.size());
                assert_eq!(self.simple(), a.simple() && b.simple());
                assert!(a.0.height.abs_diff(b.0.height) <= 1);
                assert_eq!(self.0.height, 1 + a.0.height.max(b.0.height));
            }
        }
    }
}

impl Rope {
    /// Lower bound on unchanged complete lines for incremental lexing. Shared
    /// Arc nodes are immutable. A different layout simply gives a shorter bound.
    pub fn shared_lines(&self, other: &Self) -> usize {
        if Arc::ptr_eq(&self.0, &other.0) {
            return self.size().breaks;
        }
        match (&self.0.content, &other.0.content) {
            (Content::Branch(a, b), Content::Branch(x, y)) if Arc::ptr_eq(&a.0, &x.0) => {
                a.size().breaks + b.shared_lines(y)
            }
            (Content::Branch(a, _), Content::Branch(x, _)) => a.shared_lines(x),
            (Content::Leaf(s, _), Content::Leaf(t, _)) => s
                .bytes()
                .zip(t.bytes())
                .take_while(|(a, b)| a == b)
                .filter(|(a, _)| *a == b'\n')
                .count(),
            _ => 0,
        }
    }
}

#[test]
fn dense_leaves_bound_storage_and_find_exact_utf8_line_starts() {
    fn check(rope: &Rope, text: &str) {
        rope.check();
        let mut pos = Size::default();
        assert_eq!(rope.line_start(0), pos);
        for ch in text.chars() {
            pos.bytes += ch.len_utf8();
            pos.chars += 1;
            if ch == '\n' {
                pos.breaks += 1;
                assert_eq!(rope.line_start(pos.breaks), pos);
            }
        }
        assert_eq!(rope.line_start(pos.breaks + 1), pos);
        assert_eq!(rope.size(), pos);
    }
    for n in [DIRECT - 1, DIRECT, DIRECT + 1, LEAF] {
        let text = "\n".repeat(n);
        let rope = Rope::new(&text);
        let Content::Leaf(_, index) = &rope.0.content else {
            panic!("expected a single leaf")
        };
        assert!(index.capacity() <= DIRECT);
        assert_eq!(index.len(), if n > DIRECT { LEAF / BLOCK } else { n });
        check(&rope, &text);
    }
    // A block starts inside a four-byte scalar. The last break is in a short tail.
    let mut text = format!("{}🐚\n{}雪\n", "x".repeat(BLOCK - 1), "é\n".repeat(DIRECT));
    let mut rope = Rope::new(&text);
    let saved = rope.clone();
    let original = text.clone();
    let suffix = "abc".repeat(BLOCK);
    rope.replace(text.len(), text.len(), &suffix);
    text.push_str(&suffix);
    check(&rope, &text);
    // Removing lines switches back to offsets in the edited copy.
    let cut = rope.line_start(2).bytes;
    rope.replace(0, cut, "");
    text.drain(..cut);
    check(&rope, &text);
    check(&saved, &original);
    rope.replace(0, 0, &"x\n".repeat(LEAF));
    text.insert_str(0, &"x\n".repeat(LEAF));
    check(&rope, &text);
}
