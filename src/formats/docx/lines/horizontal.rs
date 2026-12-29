//! Measure text as it arrives. A tab starts a segment whose left edge
//! can depend on the width of the following text, up to the line break.
use super::{
    Align, Area, Atom, Boundary, Break, Graphic, ParagraphStyle, PositionTab, Twip64, Unit,
    boundary, grid,
};

#[derive(Default)]
struct Segment {
    base: Twip64,
    stop: Twip64,
    align: Align,
    width: Twip64,
    decimal: Option<Twip64>,
}
impl Segment {
    fn start(&self) -> Twip64 {
        let offset = match self.align {
            Align::Center => self.width / 2,
            Align::Right => self.width,
            Align::Decimal => self.decimal.unwrap_or(self.width),
            _ => 0,
        };
        self.base.max(self.stop - offset)
    }
    fn end(&self) -> Twip64 {
        self.start() + self.width
    }
    fn add(&mut self, a: Atom<'_>) {
        if self.align == Align::Decimal && matches!(a.kind, Unit::Char('.' | ',')) {
            self.decimal.get_or_insert(self.width);
        }
        self.width += a.width;
    }
}

type Jump = (Twip64, Option<char>);
pub(super) struct LineWidth<'a> {
    p: &'a ParagraphStyle,
    area: Area<'a>,
    start: Twip64,
    right: Twip64,
    hanging: Option<Twip64>,
    shrink: bool,
}

impl<'a> LineWidth<'a> {
    pub(super) fn new(
        p: &'a ParagraphStyle,
        area: Area<'a>,
        first: bool,
        x: f32,
        right: f32,
    ) -> Self {
        Self {
            p,
            area,
            start: grid(x),
            right: grid(right),
            hanging: (first && p.indent[2] < 0.).then(|| grid(p.indent[0])),
            shrink: area.rules.shrink_spaces
                && matches!(p.align, Align::Justify | Align::Distribute),
        }
    }
    fn initial(&self) -> Segment {
        Segment {
            base: self.start,
            stop: self.start,
            ..Segment::default()
        }
    }
    fn tab(&self, seg: &mut Segment, position: Option<PositionTab>) -> Option<char> {
        let x = seg.end();
        let (stop, align, leader) = if let Some(t) = position {
            let (left, right) = if t.indent {
                (grid(self.p.indent[0]), self.right)
            } else {
                (0, grid(self.area.width))
            };
            let target = match t.align {
                Align::Right => right,
                Align::Center => (left + right) / 2,
                _ => left,
            };
            (target.max(x), t.align, t.leader)
        } else {
            let i = self.p.tabs.partition_point(|t| grid(t.x) <= x);
            let custom = self.p.tabs.get(i);
            let (stop, align, leader) = if let Some(h) = self.hanging
                && h > x
                && custom.is_none_or(|t| grid(t.x) > h)
            {
                (h, Align::Left, None)
            } else if let Some(t) = custom {
                (grid(t.x), t.align, t.leader)
            } else {
                let step = grid(self.area.rules.tab).max(1);
                ((x.max(0) / step + 1) * step, Align::Left, None)
            };
            if stop > self.right {
                (self.right.max(x), Align::Left, leader)
            } else {
                (stop, align, leader)
            }
        };
        *seg = Segment {
            base: x,
            stop,
            align,
            ..Segment::default()
        };
        leader
    }
    pub(super) fn fit(&self, atoms: &[Atom<'_>]) -> (usize, Option<Break>) {
        let mut seg = self.initial();
        let mut candidate = 0;
        let mut spaces = 0;
        for (i, &a) in atoms.iter().enumerate() {
            let edge = boundary(atoms, i + 1);
            if let Boundary::Required(Some(k)) = edge {
                return (i + 1, Some(k));
            }
            match a.kind {
                Unit::Tab(pos) => {
                    self.tab(&mut seg, pos);
                    spaces = 0;
                }
                _ => seg.add(a),
            }
            if a.space() {
                if self.shrink {
                    spaces += a.width;
                }
            } else if !self.p.no_wrap
                && i > 0
                && (a.width > 0 || matches!(a.kind, Unit::Tab(_)))
                && seg.end() - spaces / 4 > self.right
            {
                return (if candidate > 0 { candidate } else { i }, None);
            }
            if matches!(edge, Boundary::Allowed) {
                candidate = i + 1;
            }
        }
        (atoms.len(), None)
    }
    pub(super) fn place(
        &self,
        row: &[Atom<'_>],
        last: bool,
        manual: bool,
    ) -> (Twip64, Spacing, Vec<Jump>) {
        let mut seg = self.initial();
        let mut used = self.start;
        let mut len = 0;
        let mut from = 0;
        let mut gaps = Vec::new();
        let mut leader = None;
        let mut display = None;
        for (i, &a) in row.iter().enumerate() {
            if display.is_none()
                && let Unit::Object(o) = a.kind
                && let Graphic::Equation(justification) = o.graphic
            {
                display = justification;
            }
            if let Unit::Tab(pos) = a.kind {
                if from > 0 {
                    gaps.push((seg.start() - seg.base, leader));
                }
                leader = self.tab(&mut seg, pos);
                from = i + 1;
            } else {
                seg.add(a);
            }
            if !a.space() {
                used = seg.end();
                len = i + 1;
            }
        }
        let slack = self.right - used;
        let align = display.unwrap_or(self.p.align);
        let shift = match align {
            Align::Center => slack.max(0) / 2,
            Align::Right => slack.max(0),
            _ => 0,
        };
        let justify = match align {
            Align::Distribute => true,
            Align::Justify => !last && !(manual && self.area.rules.keep_manual_breaks),
            _ => false,
        };
        let extra = if (slack < 0 && self.shrink && display.is_none()) || (slack > 0 && justify) {
            slack
        } else {
            0
        };
        let spacing = Spacing::new(row, from, len, extra, align);
        if from > 0 {
            seg.width += spacing.total;
            gaps.push((seg.start() - seg.base, leader));
        }
        (self.start + shift, spacing, gaps)
    }
}

/// Stretch only after the last tab, excluding trailing spaces. Divide the
/// leftover in grid units, putting the signed remainder in the first gaps.
#[derive(Default)]
pub(super) struct Spacing {
    from: usize,
    end: usize,
    letters: bool,
    total: Twip64,
    each: Twip64,
    remainder: Twip64,
}
impl Spacing {
    pub(super) fn adjusted(&self, align: Align) -> Option<Align> {
        (self.total != 0).then_some(align)
    }
    fn new(row: &[Atom<'_>], from: usize, len: usize, extra: Twip64, align: Align) -> Self {
        if extra == 0 || from >= len {
            return Self::default();
        }
        let letters =
            align == Align::Distribute && extra > 0 && !row[from..].iter().any(|a| a.space());
        let end = len - usize::from(letters);
        let n = row[from..end]
            .iter()
            .filter(|a| Self::eligible(letters, **a))
            .count() as i64;
        if n == 0 {
            return Self::default();
        }
        Self {
            from,
            end,
            letters,
            total: extra,
            each: extra / n,
            remainder: extra % n,
        }
    }
    fn eligible(letters: bool, a: Atom<'_>) -> bool {
        if letters { a.width > 0 } else { a.space() }
    }
    pub(super) fn take(&mut self, a: Atom<'_>, i: usize) -> Twip64 {
        if i < self.from || i >= self.end || !Self::eligible(self.letters, a) {
            return 0;
        }
        let delta = self.remainder.signum();
        self.remainder -= delta;
        self.each + delta
    }
}
