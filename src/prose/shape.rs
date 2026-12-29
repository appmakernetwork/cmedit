use super::markdown::*;
use crate::{
    vector::font::text::{TextFaces, style},
    width,
};

/// Like the typesetter, sum advances in 1/64 of a twip. At one point per
/// pixel this gives exactly 1280 units per pixel, independent of zoom.
pub const SCALE: i64 = 1280;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
    pub base: usize,
    pub code: usize,
    pub height: usize,
    pub gutter: usize,
    pub pad: usize,
    pub width: usize,
    pub stroke: usize,
    pub cell: usize,
}
fn scaled(x: usize, k: f64) -> usize {
    (x as f64 * k).round_ties_even() as usize
}
impl Metrics {
    pub fn new(cw: usize, ch: usize, gutter: usize, width: usize) -> Self {
        Self {
            base: scaled(ch, 0.76).clamp(10, 56),
            code: scaled(ch, 0.68).clamp(9, 52),
            height: scaled(ch, 1.15).max(14),
            gutter: (gutter * cw).min(width),
            pad: (cw / 2).max(6),
            width: width.max(1),
            stroke: (ch / 14).clamp(1, 3),
            cell: cw.max(1),
        }
    }
    pub fn line_height(self, k: Kind) -> usize {
        let h = self.height;
        match k {
            Kind::H1 => scaled(h, 1.72).max(h + 4),
            Kind::H2 => scaled(h, 1.46).max(h + 2),
            Kind::H3 => scaled(h, 1.24).max(h + 1),
            Kind::H4 => scaled(h, 1.12).max(h),
            _ => h,
        }
    }
    pub fn size(self, k: Kind) -> usize {
        match k {
            Kind::H1 => scaled(self.base, 1.55).min(64),
            Kind::H2 => scaled(self.base, 1.34).min(56),
            Kind::H3 => scaled(self.base, 1.16).min(48),
            Kind::H4 => scaled(self.base, 1.06).min(44),
            Kind::Code | Kind::Fence => self.code,
            _ => self.base,
        }
    }
    fn origin(self, k: Kind) -> i64 {
        let indent = if k == Kind::Quote {
            self.base.max(12)
        } else {
            0
        };
        (self.gutter + self.pad + indent) as i64 * SCALE
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub x: i64,
    pub advance: i64,
    pub col: usize,
    pub chars: usize,
    pub ch: char,
    pub face: u8,
    pub size: u8,
    pub style: u16,
}
impl Glyph {
    pub fn end(self) -> i64 {
        self.x + self.advance
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub start: usize,
    pub end: usize,
    pub origin: i64,
    pub right: i64,
    pub glyphs: Vec<Glyph>,
}
impl Row {
    pub fn x(&self, col: usize) -> i64 {
        if col <= self.start {
            return self.origin;
        }
        if col >= self.end {
            return self.right;
        }
        for g in &self.glyphs {
            if g.chars == 0 {
                continue;
            }
            if col <= g.col {
                return g.x;
            }
            if col < g.col + g.chars {
                return g.x + (col - g.col) as i64 * g.advance / g.chars as i64;
            }
        }
        self.right
    }
    pub fn column(&self, x: i64) -> usize {
        if x <= self.origin {
            return self.start;
        }
        if x >= self.right {
            return self.end;
        }
        for g in &self.glyphs {
            if g.chars == 0 {
                continue;
            }
            if x < g.x + g.advance / 2 {
                return g.col;
            }
            if x < g.end() {
                return (g.col + g.chars).min(self.end);
            }
        }
        self.end
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub height: usize,
    pub rows: Vec<Row>,
    pub missing: bool,
}
impl Line {
    pub fn row_at(&self, col: usize) -> usize {
        self.rows
            .partition_point(|r| r.end <= col)
            .min(self.rows.len() - 1)
    }
    pub fn total(&self) -> usize {
        self.height * self.rows.len()
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub markdown: bool,
    pub code: bool,
    pub hide: bool,
    pub wrap: bool,
    pub tab: usize,
}
fn quant(value: f32, px: usize) -> i64 {
    (value.clamp(-4., 4.) as f64 * px as f64 * SCALE as f64).round_ties_even() as i64
}

impl Metrics {
    pub fn line(self, faces: &TextFaces, text: &str, options: Options) -> Line {
        let chars: Vec<_> = text.chars().collect();
        let kind = kind(options.markdown, options.code, &chars);
        let size = self.size(kind);
        let code = if kind.heading() {
            scaled(size, 0.86).max(9)
        } else {
            self.code
        };
        let x0 = self.origin(kind);
        let mut x = x0;
        let mut glyphs: Vec<Glyph> = Vec::with_capacity(chars.len());
        let mut missing = false;
        for part in spans(&chars, options.markdown, kind) {
            let st = part.style;
            if options.hide && st & SYNTAX != 0 {
                continue;
            }
            let mono = st & MONO != 0;
            let pp = if mono { code } else { size };
            let face = style(mono, st & BOLD != 0, st & ITALIC != 0);
            let mut previous: Option<(usize, usize)> = None;
            for col in part.range {
                let c = chars[col];
                if width::invisible(c)
                    || matches!(c, '\u{ad}' | '\u{200c}' | '\u{200d}' | '\u{fe0f}')
                {
                    continue;
                }
                let (id, gid) = faces.select(face, if c == '\t' { ' ' } else { c });
                missing |= gid == 0;
                let f = faces.face(id);
                if let Some((at, prev)) = previous {
                    let head = &mut glyphs[at];
                    if width::combining(c) {
                        head.chars += 1;
                        let anchor = head.x;
                        glyphs.push(Glyph {
                            x: anchor,
                            col,
                            chars: 0,
                            ch: c,
                            face: id,
                            style: st,
                            size: pp as u8,
                            advance: 0,
                        });
                        continue;
                    }
                    if head.face == id && c != '\t' && head.ch != '\t' && head.chars == 1 {
                        let adjustment = quant(f.pair_adjustment(prev, gid), pp).max(-head.advance);
                        head.advance += adjustment;
                        x += adjustment;
                    }
                }
                let mut advance = quant(f.advance(gid), pp).max(0);
                if c == '\t' {
                    let stop = advance.max(SCALE) * options.tab.clamp(1, 16) as i64;
                    advance = stop - (x - x0) % stop;
                } else if gid == 0 && advance == 0 {
                    advance = pp as i64 * SCALE / 2;
                }
                previous = Some((glyphs.len(), gid));
                glyphs.push(Glyph {
                    x,
                    col,
                    chars: 1,
                    ch: c,
                    face: id,
                    size: pp as u8,
                    style: st,
                    advance,
                });
                x += advance;
            }
        }
        let width = (self.width.saturating_sub(self.pad) as i64 * SCALE - x0).max(24 * SCALE);
        let rows = if options.wrap && x - x0 > width {
            wrap(glyphs, chars.len(), width, x0)
        } else {
            vec![Row {
                start: 0,
                end: chars.len(),
                origin: x0,
                right: x,
                glyphs,
            }]
        };
        Line {
            kind,
            height: self.line_height(kind),
            rows,
            missing,
        }
    }
}
fn wrap(mut all: Vec<Glyph>, len: usize, width: i64, origin: i64) -> Vec<Row> {
    let mut rows = vec![];
    let (mut start, mut i) = (0, 0);
    while i < all.len() {
        let left = all[i].x;
        let mut end = i;
        let mut last_gap = None;
        while end < all.len() {
            let g = all[end];
            if end > i && g.chars != 0 && g.end() - left > width {
                end = last_gap.unwrap_or(end);
                break;
            }
            end += 1;
            if matches!(g.ch, ' ' | '\t') {
                last_gap = Some(end);
            }
        }
        while end < all.len() && all[end].chars == 0 {
            end += 1;
        }
        let next = all.get(end).map_or(len, |g| g.col);
        let mut right = origin;
        for g in &mut all[i..end] {
            g.x += origin - left;
            right = right.max(g.end());
        }
        rows.push(Row {
            start,
            end: next,
            origin,
            right,
            glyphs: all[i..end].to_vec(),
        });
        start = next;
        i = end;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lay(line: &str, hide: bool, wrap: bool) -> Line {
        Metrics::new(10, 20, 0, 200).line(
            &TextFaces::default(),
            line,
            Options {
                markdown: true,
                hide,
                code: false,
                wrap,
                tab: 4,
            },
        )
    }
    #[test]
    fn all_columns_use_the_same_fractional_advances_for_hit_tests() {
        for s in [
            "# A fine day",
            "**ABC** _italic_ and `code` 2026",
            "Single Oğuz 🙂",
            "a\tb",
            "> Hello [label](https://example.org)",
        ] {
            let row = &lay(s, false, false).rows[0];
            for c in 0..=s.chars().count() {
                assert_eq!(row.column(row.x(c)), c, "{s}");
            }
        }
        let m = Metrics::new(10, 20, 4, 320);
        assert_eq!((m.height, m.base, m.code, m.gutter), (23, 15, 14, 40));
        assert_eq!(
            [Kind::H1, Kind::H2, Kind::H3, Kind::H4, Kind::Normal].map(|k| m.line_height(k)),
            [40, 34, 29, 26, 23]
        );
        assert!(lay("WWW", false, false).rows[0].right > lay("iii", false, false).rows[0].right)
    }
    #[test]
    fn hidden_syntax_keeps_source_columns_and_cannot_split_a_cluster() {
        let line = lay("# **Title** and `code`", true, false);
        let r = &line.rows[0];
        assert_eq!(r.x(4), r.origin);
        assert_eq!(r.glyphs[0].col, 4);
        assert!(r.glyphs.iter().all(|g| g.style & SYNTAX == 0));
        assert_eq!(r.x(9), r.x(11));
        let s = "Wide abc def ghi jklmno  e\u{301}  xyz abc 0123456789".repeat(12);
        let l = lay(&s, false, true);
        assert!(l.rows.len() > 10);
        let mut start = 0;
        for r in &l.rows {
            assert_eq!(r.start, start);
            assert!(r.end > r.start);
            assert_eq!(
                r.glyphs[0].chars,
                1 + r.glyphs.get(1).is_some_and(|g| g.chars == 0) as usize
            );
            assert_eq!(r.x(r.end), r.right);
            start = r.end;
        }
        assert_eq!(start, s.chars().count());
        assert_eq!(l.row_at(l.rows[1].start), 1);
    }
}
