//! Persistent AVL rope. Leaves never exceed 4096 bytes and end on a UTF-8
//! boundary. Editing a shared leaf copies only its path to the root. During
//! a run of typing that path can be reused in place.
use std::{borrow::Cow, sync::Arc};

const LEAF: usize = 4096;
// A short CSV can fit thousands of line offsets into a single tiny leaf.
// Avoid copying those offsets into every retained undo checkpoint.
const EDIT_BREAKS: usize = 96;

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

fn index(text: &str, breaks: &mut Vec<u16>) -> (Size, bool) {
    debug_assert!(text.len() <= LEAF);
    breaks.clear();
    let mut plain = true;
    for (i, b) in text.bytes().enumerate() {
        if !(b' '..=b'~').contains(&b) {
            if b == b'\n' {
                breaks.push(i as u16)
            } else {
                plain = false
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
        breaks: breaks.len(),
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

// Leave at most one leaf pending. This makes the leaf boundaries independent
// of the filesystem's read sizes, including for a split multi-byte character.
fn full_leaves<'a>(mut text: &'a str, leaves: &mut Vec<Rope>) -> &'a str {
    while text.len() > LEAF {
        let end = text.floor_char_boundary(LEAF);
        let cut = text[..end]
            .rfind('\n')
            .map(|n| n + 1)
            .filter(|&n| n >= LEAF / 2)
            .unwrap_or(end);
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
    pub(super) fn push(&mut self, s: &str) {
        self.pending.push_str(s);
        let remaining = full_leaves(&self.pending, &mut self.leaves).len();
        self.pending.drain(..self.pending.len() - remaining);
    }
    pub(super) fn finish(mut self) -> (Rope, bool) {
        let final_newline = self.pending.ends_with('\n');
        if final_newline {
            self.pending.pop();
        }
        if !self.pending.is_empty() || self.leaves.is_empty() {
            self.leaves.push(Rope::leaf(&self.pending))
        }
        (balanced(&self.leaves), final_newline)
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
                    let bytes = breaks[line - 1] as usize + 1;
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
