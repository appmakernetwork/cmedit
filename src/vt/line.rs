use super::Paint;
use crate::width;
use std::sync::Arc;

/// Keep rare combining sequences and OSC 8 metadata off the common cell.
#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub struct Extra {
    pub marks: String,
    pub link: Option<Arc<str>>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Glyph {
    pub ch: char,
    pub paint: Paint,
    pub extra: Option<Box<Extra>>,
}
impl Glyph {
    pub fn blank(paint: Paint) -> Self {
        Self {
            ch: ' ',
            paint,
            extra: None,
        }
    }
    pub fn new(ch: char, paint: Paint, link: &Option<Arc<str>>) -> Self {
        Self {
            ch,
            paint,
            extra: link.as_ref().map(|l| {
                Box::new(Extra {
                    link: Some(l.clone()),
                    marks: String::new(),
                })
            }),
        }
    }
    pub fn link(&self) -> Option<&Arc<str>> {
        self.extra.as_ref()?.link.as_ref()
    }
    pub fn marks(&self) -> &str {
        self.extra.as_ref().map_or("", |e| e.marks.as_str())
    }
    pub fn mark(&mut self, c: char) {
        let e = self.extra.get_or_insert_with(Default::default);
        if e.marks.chars().count() < 8 {
            e.marks.push(c)
        }
    }
    pub fn wide(&self) -> bool {
        self.ch >= '\u{300}' && width::char_width(self.ch) == 2
    }
}

pub(super) struct Row {
    pub cells: Vec<Glyph>,
    /// Column where text continues on the next line, before any resize padding.
    pub wrapped: Option<u16>,
}
impl Row {
    pub fn new(w: usize, paint: Paint) -> Self {
        Self {
            cells: vec![Glyph::blank(paint); w],
            wrapped: None,
        }
    }
    pub fn clear(&mut self, paint: Paint) {
        self.cells.fill(Glyph::blank(paint));
        self.wrapped = None;
    }
    pub fn erase(&mut self, mut a: usize, mut b: usize, paint: Paint) {
        if a >= b {
            return;
        }
        if a > 0 && self.cells[a].ch == '\0' {
            a -= 1
        }
        if b < self.cells.len() && self.cells[b].ch == '\0' {
            b += 1
        }
        self.cells[a..b].fill(Glyph::blank(paint));
        if b == self.cells.len() {
            self.wrapped = None
        }
    }
    pub fn repair(&mut self, paint: Paint) {
        let mut i = 0;
        while i < self.cells.len() {
            if self.cells[i].wide() {
                if self.cells.get(i + 1).is_some_and(|c| c.ch == '\0') {
                    i += 2;
                    continue;
                }
                self.cells[i] = Glyph::blank(paint)
            } else if self.cells[i].ch == '\0' {
                self.cells[i] = Glyph::blank(paint)
            }
            i += 1;
        }
    }
    pub fn shift(&mut self, x: usize, n: usize, right: bool, paint: Paint) {
        let n = n.min(self.cells.len() - x);
        // Clear split wide glyphs before two unrelated halves can meet.
        if !right {
            self.erase(x, x + n, paint);
        } else if n > 0 {
            // Moving whole cells preserves every pair except those at
            // the insertion point and the right-hand truncation. Scanning
            // the row per character makes REP in insert mode quadratic.
            for edge in [x, self.cells.len() - n] {
                if edge > 0 && self.cells[edge].ch == '\0' {
                    self.cells[edge - 1] = Glyph::blank(paint);
                    self.cells[edge] = Glyph::blank(paint);
                }
            }
        }
        let slice = &mut self.cells[x..];
        if right {
            slice.rotate_right(n);
            slice[..n].fill(Glyph::blank(paint))
        } else {
            let cut = slice.len() - n;
            slice.rotate_left(n);
            slice[cut..].fill(Glyph::blank(paint));
        }
        if !right {
            self.repair(paint);
        }
        if !right || self.cells.last().is_none_or(|g| g.ch == ' ') {
            self.wrapped = None;
        }
    }
}

// Store the column alongside the flags. Nesting a Paint here leaves
// padding on every change of style, including the common linkless runs.
struct Run {
    start: u16,
    flags: u16,
    fg: u32,
    bg: u32,
    underline: u32,
    link: Option<Arc<str>>,
}
impl Run {
    fn paint(&self) -> Paint {
        Paint {
            flags: self.flags,
            fg: self.fg,
            bg: self.bg,
            underline: self.underline,
        }
    }
}
/// Most scrollback lines are plain text, with no auxiliary allocations.
/// Both the row count and the encoded byte footprint are bounded.
pub(super) struct HistoryLine {
    text: Box<str>,
    runs: Box<[Run]>,
    /// Column where text continues on the next line, before any resize padding.
    pub wrapped: Option<u16>,
    pub bytes: usize,
}
impl HistoryLine {
    pub fn pack(row: &Row) -> Self {
        let blank = Glyph::blank(Paint::default());
        let n = row
            .cells
            .iter()
            .rposition(|g| g != &blank)
            .map_or(0, |x| x + 1);
        let mut s = String::with_capacity(n);
        let mut runs = Vec::new();
        let mut last = &blank;
        let mut links = 0;
        for (i, g) in row.cells[..n].iter().enumerate() {
            if g.paint != last.paint || g.link() != last.link() {
                let link = g.link().cloned();
                if let Some(l) = &link {
                    links += l.len();
                }
                runs.push(Run {
                    start: i as u16,
                    flags: g.paint.flags,
                    fg: g.paint.fg,
                    bg: g.paint.bg,
                    underline: g.paint.underline,
                    link,
                });
            }
            s.push(g.ch);
            s.push_str(g.marks());
            last = g;
        }
        let bytes =
            s.len() + links + runs.len() * std::mem::size_of::<Run>() + std::mem::size_of::<Self>();
        Self {
            text: s.into(),
            runs: runs.into(),
            wrapped: row.wrapped,
            bytes,
        }
    }
    pub fn unpack(&self, width: usize) -> Row {
        let mut row = Row::new(width, Paint::default());
        row.wrapped = self.wrapped;
        let mut runs = self.runs.iter().peekable();
        let mut paint = Paint::default();
        let mut link = None;
        let mut col = 0;
        for c in self.text.chars() {
            if width::combining(c) && col > 0 {
                row.cells[col - 1].mark(c);
                continue;
            }
            if col == width {
                break;
            }
            if let Some(run) = runs.next_if(|r| r.start as usize == col) {
                paint = run.paint();
                link = run.link.clone()
            }
            row.cells[col] = Glyph::new(c, paint, &link);
            col += 1;
        }
        row.repair(Paint::default());
        row
    }
    pub fn text(&self) -> String {
        self.text
            .replace('\0', "")
            .trim_end_matches(' ')
            .to_string()
    }
}

pub fn text(cells: &[Glyph]) -> String {
    let mut s = String::new();
    append(&mut s, cells, true);
    s
}

pub(super) fn append(s: &mut String, cells: &[Glyph], trim: bool) {
    let start = s.len();
    for g in cells {
        if g.ch != '\0' {
            s.push(g.ch);
            s.push_str(g.marks())
        }
    }
    if trim {
        s.truncate(start + s[start..].trim_end_matches(' ').len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserting_preserves_every_intact_wide_pair() {
        // Compare every insertion in small mixed-width rows against
        // rotating first and repairing the entire row as a reference.
        let paint = Paint {
            bg: 5,
            ..Paint::default()
        };
        let link = Some(Arc::from("http://example.org"));
        for width in 1..=8 {
            for pattern in 0..1usize << width {
                let mut row = Row::new(width, Paint::default());
                let mut x = 0;
                while x < width {
                    if x + 1 < width && pattern & (1 << x) != 0 {
                        row.cells[x] = Glyph::new('中', Default::default(), &link);
                        row.cells[x + 1] = Glyph::new('\0', Default::default(), &link);
                        x += 2;
                    } else {
                        row.cells[x] = Glyph::new('a', Default::default(), &link);
                        row.cells[x].mark('\u{301}');
                        x += 1;
                    }
                }
                for x in 0..width {
                    for n in 1..=width + 2 {
                        let mut shifted = Row {
                            cells: row.cells.clone(),
                            wrapped: Some(width as u16),
                        };
                        shifted.shift(x, n, true, paint);
                        let mut reference = Row {
                            cells: row.cells.clone(),
                            wrapped: Some(width as u16),
                        };
                        let n = n.min(width - x);
                        reference.cells[x..].rotate_right(n);
                        reference.cells[x..x + n].fill(Glyph::blank(paint));
                        reference.repair(paint);
                        assert_eq!(shifted.cells, reference.cells);
                        assert_eq!(
                            shifted.wrapped.is_some(),
                            reference.cells[width - 1].ch != ' '
                        );
                    }
                }
            }
        }
    }
}
