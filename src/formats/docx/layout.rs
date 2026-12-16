//! Pagination checkpoints are plain positions in the resolved story.
//! A full column advances at least one line, one row or one row slice.
//! No yielded page can send a subsequent job back to that position.
use super::{
    lines::{self, Area, Item, Line, Op},
    model::*,
    *,
};
use crate::vector::{Matrix, Point, Rect};
use std::collections::HashSet;

pub(super) const LINES: usize = 2000;
pub(super) const OBSTACLES: usize = 64;
pub(super) const NEW_NOTES: usize = 64;

pub struct Page {
    pub(super) start: PageStart,
    pub paper: crate::vector::Pixel,
    pub warnings: Vec<&'static str>,
    pub width: f32,
    pub height: f32,
    pub section: usize,
    pub line: usize,
    pub items: Vec<Item>,
    retained: usize,
}
// A vertically merged cell closes after the ordinary cells of its last
// row. Keep its original transform and borrow its content until then.
// Never carry a borrowed frame across a column or page checkpoint.
struct MergedCell<'a> {
    end: usize,
    y: f32,
    items: &'a [Item],
}
#[derive(Clone, Copy, PartialEq)]
pub struct Position {
    block: usize,
    row: usize,
    consumed: usize,
    float_index: usize,
    cut: f32,
    cells: [usize; 63],
    section: usize,
    number: usize,
    within: usize,
    blank: bool,
    natural: bool,
}
// Physical indices belong to the stream, independent of the printed
// section page number. Retain a compact progress key with each page.
#[derive(Clone, Copy, Default)]
pub(super) struct PageStart {
    physical: usize,
    key: (usize, usize, usize, usize, u32, usize),
    blank: bool,
}
impl PageStart {
    pub(super) fn follows(self, prior: Self) -> bool {
        prior.physical.checked_add(1) == Some(self.physical)
            && (self.key > prior.key || prior.blank && !self.blank && self.key == prior.key)
    }
}
impl Position {
    pub(super) fn start(&self, physical: usize) -> PageStart {
        PageStart {
            physical,
            key: (
                self.section,
                self.block,
                self.row,
                self.consumed,
                self.cut.max(0.).to_bits(),
                self.float_index,
            ),
            blank: self.blank,
        }
    }
    // Guard applied when yielding a non-final page. The caller owns the
    // physical page index and page numbering can restart in any section.
    fn progressed_from(&self, earlier: &Self) -> bool {
        self.start(1).follows(earlier.start(0))
    }
}
fn header_kind(doc: &Model, section: &Section, pos: &Position, index: usize) -> usize {
    if section.first && pos.within == 0 {
        1
    } else if doc.even && !index.is_multiple_of(2) {
        2
    } else {
        0
    }
}
impl Default for Position {
    fn default() -> Self {
        Self {
            block: 0,
            row: 0,
            consumed: 0,
            float_index: 0,
            cut: 0.,
            cells: [0; 63],
            section: 0,
            number: 1,
            within: 0,
            blank: false,
            natural: false,
        }
    }
}
impl Page {
    fn warn(&mut self, note: &'static str) {
        if self.warnings.len() < 16 && !self.warnings.contains(&note) {
            self.warnings.push(note);
        }
    }
    fn add(&mut self, items: &[Item], x: f32, y: f32) -> Result<()> {
        if self.items.len() + items.len() > 150_000 {
            return Err("DOCX page display limit");
        }
        let transform = Matrix::translate(x, y);
        self.items.extend(items.iter().map(|it| it.at(transform)));
        Ok(())
    }
    /// A page full of repeated table rows can store each distinct run just
    /// once. Keep the temporary lookup bounded and discard it before
    /// publishing. Styles and placement still belong to the individual item.
    pub fn finish(&mut self) {
        self.items.shrink_to_fit();
        let mut cost = size_of::<Self>() + self.items.capacity() * size_of::<Item>();
        let mut runs = HashMap::<_, Arc<[lines::Glyph]>>::new();
        for item in &mut self.items {
            let Op::Text(_, run, _) = &mut item.op else {
                continue;
            };
            // Sample the run for lookup. Never use the sample as proof of
            // equality, and avoid hashing long, unique lines in full.
            let key = (
                run.len(),
                run.first().copied(),
                run.get(run.len() / 2).copied(),
                run.last().copied(),
            );
            if let Some(shared) = runs.get(&key)
                && **run == **shared
            {
                *run = shared.clone();
                continue;
            }
            cost += std::mem::size_of_val(&**run) + 2 * size_of::<usize>();
            if runs.len() < 256 {
                runs.insert(key, run.clone());
            }
        }
        self.retained = cost;
    }
    pub fn cost(&self) -> usize {
        self.retained
    }
}
struct CachedRows {
    block: usize,
    width: f32,
    next: usize,
    rows: Vec<Line>,
}
impl CachedRows {
    fn new(pos: &Position, width: f32, rows: Vec<Line>) -> Self {
        Self {
            block: pos.block,
            width,
            next: pos.row,
            rows,
        }
    }
}

pub struct Flow<'a> {
    pub doc: &'a Model,
    pub cursor: Position,
    pub fuel: usize,
    pub stop: &'a dyn Fn() -> bool,
    cached: Option<CachedRows>,
    // Test-only observation of layer boundaries before page items are
    // flattened. No text, glyphs, or model references are retained here.
    #[cfg(test)]
    trace: original_word_layout::Layers,
}
fn story(
    doc: &Model,
    ids: &[String; 3],
    which: usize,
    area: Area<'_>,
    fuel: &mut usize,
) -> Result<Line> {
    let name = &ids[which];
    if let Some(blocks) = doc.stories.get(name) {
        table::story(blocks, area, fuel, true)
    } else {
        Ok(Line::default())
    }
}
fn anchor(a: Anchor, margin: f32, span: f32, outer: f32, para: f32, n: f32) -> f32 {
    let (origin, len) = if a.paragraph {
        (para, span)
    } else if a.absolute {
        (0., outer)
    } else {
        (margin, span)
    };
    let position = origin
        + a.offset
        + match a.align {
            Align::Right => len - n,
            Align::Center => (len - n) * 0.5,
            _ => 0.,
        };
    position.clamp(0., (outer - n).max(0.))
}
type Anchored = (Item, Option<(Rect, Wrap)>, bool);
fn floats(p: &Paragraph, sec: &Section, x: f32, width: f32, y: f32, index: usize) -> Vec<Anchored> {
    let side = |mut a: Anchor| {
        if let Some(outside) = a.outside {
            a.align = if outside == index.is_multiple_of(2) {
                Align::Right
            } else {
                Align::Left
            };
        }
        a
    };
    let mut out = vec![];
    for r in &p.runs {
        if let Inline::Object(o) = &r.content
            && let Some(f) = o.float
        {
            let left = anchor(side(f.horizontal), x, width, sec.w, x, o.w);
            let top = anchor(
                side(f.vertical),
                sec.margins[0],
                sec.h - sec.margins[0] - sec.margins[2],
                sec.h,
                y,
                o.h,
            );
            let item = Item::new(left, top, Op::Object(o.clone()));
            let [t, r, b, l] = f.distance;
            let rect = Rect::new(left - l, top - t, o.w + l + r, o.h + t + b);
            out.push((
                item,
                (!matches!(f.wrap, Wrap::None)).then_some((rect, f.wrap)),
                f.behind,
            ))
        }
    }
    out
}
// A short continuous section ending on this sheet can share its
// lines evenly across equal columns. Leave explicit breaks, notes,
// floats, and uneven columns to the ordinary flow.
fn balance_columns(
    blocks: &[Block],
    sec: &Section,
    mut area: Area<'_>,
    top: f32,
    bottom: f32,
    fuel: &mut usize,
) -> Result<Option<f32>> {
    let count = sec.cols.len();
    area.width = sec.cols[0].0;
    area.pitch = sec.pitch;
    if blocks.len() > LINES || sec.cols.iter().any(|&(w, _)| w != area.width) {
        return Ok(None);
    }
    let mut heights = vec![];
    let mut space = 0f32;
    let mut total = 0.;
    for block in blocks {
        let Block::Para(p) = block else {
            return Ok(None);
        };
        if p.style.new_page
            || p.style.keep_next
            || p.runs.iter().any(|r| {
                matches!(
                    r.content,
                    Inline::Break(_) | Inline::Note(_) | Inline::Object(_)
                )
            })
        {
            return Ok(None);
        }
        let gap = if area.rules.add_spacing {
            space + p.style.before
        } else {
            space.max(p.style.before)
        };
        let rows = lines::paragraph(p, area, fuel)?;
        for (i, row) in rows.iter().enumerate() {
            let h = row.height + if i == 0 { gap } else { 0. };
            total += h;
            if total > (bottom - top) * count as f32 || heights.len() >= LINES {
                return Ok(None);
            }
            heights.push(h);
        }
        space = p.style.after;
    }
    // Find the smallest height that can accommodate every whole line.
    let mut lo = total / count as f32;
    let mut hi = bottom - top;
    while hi - lo > 0.01 {
        let mid = (hi + lo) * 0.5;
        let mut used = 0.;
        let mut columns = 1;
        for &h in &heights {
            if h > mid {
                columns = count + 1;
                break;
            }
            if used + h > mid {
                used = 0.;
                columns += 1;
            }
            used += h;
        }
        if columns > count {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(Some(top + (hi * 20.).floor() / 20.))
}
fn prefix(rows: &[Line], available: f32) -> usize {
    let mut total = 0.;
    rows.iter()
        .take_while(|line| {
            total += line.height;
            total <= available + 0.01
        })
        .count()
}
fn before(block: &Block) -> f32 {
    match block {
        Block::Para(p) => p.style.before,
        _ => 0.,
    }
}
fn after(block: &Block) -> f32 {
    match block {
        Block::Para(p) => p.style.after,
        _ => 0.,
    }
}
impl<'a> Flow<'a> {
    pub fn new(doc: &'a Model, cursor: Position, fuel: usize, stop: &'a dyn Fn() -> bool) -> Self {
        Self {
            doc,
            cursor,
            fuel,
            stop,
            cached: None,
            #[cfg(test)]
            trace: Default::default(),
        }
    }
    pub fn page(&mut self, index: usize) -> Result<(Page, bool)> {
        self.page_with_limit(index, LINES)
    }
    fn page_with_limit(&mut self, index: usize, line_limit: usize) -> Result<(Page, bool)> {
        let saved = self.cursor.clone();
        let mut rewrap = vec![];
        let result = self.attempt(index, line_limit, &[], &mut rewrap)?;
        if rewrap.is_empty() {
            return Ok(result);
        }
        // Only wrap around objects actually accepted on this page. Redo
        // at most one page, charging both passes to the same work budget.
        self.cursor = saved;
        self.cached = None;
        self.attempt(index, line_limit, &rewrap, &mut Vec::new())
    }
    fn attempt(
        &mut self,
        index: usize,
        line_limit: usize,
        prior: &[(Rect, Wrap)],
        rewrap: &mut Vec<(Rect, Wrap)>,
    ) -> Result<(Page, bool)> {
        let mut pos = self.cursor.clone();
        let doc = self.doc;
        if doc.sections.is_empty() {
            // An absent body has one empty default sheet for measurement.
            let section = Section::default();
            self.cursor.number = self.cursor.number.saturating_add(1);
            return Ok((
                Page {
                    start: pos.start(index),
                    paper: doc.paper.unwrap_or(WHITE),
                    warnings: vec![],
                    width: section.w,
                    height: section.h,
                    section: 0,
                    line: 0,
                    items: vec![],
                    retained: 0,
                },
                true,
            ));
        }
        pos.section = pos.section.min(doc.sections.len() - 1);
        let section = &doc.sections[pos.section];
        if pos.within == 0 {
            pos.number = section.number.unwrap_or(pos.number)
        }
        let page_number = lines::PageNumber {
            value: pos.number,
            format: &section.format,
        };
        #[cfg(test)]
        {
            self.trace = original_word_layout::Layers {
                index,
                number: page_number.value,
                ..Default::default()
            };
        }
        let [mt, mr, mb, ml] = section.margins;
        let width = (section.w - ml - mr).max(1.);
        let mut page = Page {
            start: pos.start(index),
            paper: doc.paper.unwrap_or(WHITE),
            warnings: vec![],
            width: section.w,
            height: section.h,
            section: pos.section,
            line: doc.blocks.get(pos.block).map_or(0, Block::line),
            items: vec![],
            retained: 0,
        };
        if pos.blank {
            pos.blank = false;
            pos.number += 1;
            self.cursor = pos;
            return Ok((page, false));
        }
        let plain = Area {
            width,
            rules: doc.rules,
            pitch: section.pitch,
            page: page_number,
            x: ml,
            y: 0.,
            obstacles: &[],
        };
        let which = header_kind(doc, section, &pos, index);
        let head = story(doc, &section.header, which, plain, &mut self.fuel)?;
        let foot = story(doc, &section.footer, which, plain, &mut self.fuel)?;
        // Header and footer stories may intrude into the margins, but
        // must leave half an inch for the body (or all of a smaller page).
        let min_body = (section.h - mt - mb).clamp(0., 36.);
        let foot_top = section.h - mb.max(section.foot + foot.height);
        let mut top = mt
            .max(section.head + head.height)
            .min(mt.max(foot_top - min_body));
        let bottom = foot_top.max(top + min_body);
        page.add(&head.ops, ml, section.head)?;
        page.add(&foot.ops, ml, section.h - section.foot - foot.height)?;
        #[cfg(test)]
        {
            self.trace.header_height = head.height;
            self.trace.footer_height = foot.height;
            self.trace.top = top;
        }

        let mut y = top;
        let mut col = 0;
        let mut balance = None;
        let mut after_prev = 0f32;
        let mut notes: Vec<Line> = vec![];
        let mut note_ids = HashSet::new();
        let mut reserved = 0.;
        let mut behind = vec![];
        let mut front = vec![];
        let mut obstacles = prior.to_vec();
        let mut first = true;
        let mut lines_done = 0;
        let mut placed = false;
        let mut prefix_count = 0;
        let mut switch = None;
        let mut section_start = pos.section;
        let mut first_body = true;
        let mut finished = false;
        'flow: loop {
            if (self.stop)() {
                return Err("Cancelled");
            }
            if lines_done >= line_limit {
                break;
            }
            let sec = &doc.sections[pos.section];
            if let Some(kind) = switch.take() {
                if kind == Break::Page || col + 1 >= sec.cols.len() {
                    break;
                }
                col += 1;
                first = true;
                after_prev = 0.;
                y = top;
                obstacles.clear();
            }
            if pos.block >= sec.end {
                if pos.section + 1 >= doc.sections.len() {
                    finished = true;
                    break;
                }
                pos.section += 1;
                let next = &doc.sections[pos.section];
                if next.start == Start::Continuous && next.w == sec.w && next.h == sec.h {
                    if let Some(cap) = balance.take() {
                        y = y.max(cap);
                    }
                    page.columns(sec, top, y + after_prev)?;
                    section_start = pos.section;
                    col = 0;
                    top = y + after_prev;
                    balance = if next.cols.len() > 1
                        && doc
                            .sections
                            .get(pos.section + 1)
                            .is_some_and(|s| s.start == Start::Continuous)
                    {
                        balance_columns(
                            &doc.blocks[pos.block..next.end],
                            next,
                            plain,
                            top,
                            bottom,
                            &mut self.fuel,
                        )?
                    } else {
                        None
                    };
                    y = top;
                    first = true;
                    after_prev = 0.;
                    continue;
                }
                if next.start == Start::Column && col + 1 < next.cols.len() {
                    switch = Some(Break::Column);
                    continue;
                }
                // A fixed restart takes precedence. Without one, use the
                // logical number following the current section's last page.
                pos.blank = next.number.is_none()
                    && matches!(
                        (next.start, (pos.number + 1).is_multiple_of(2)),
                        (Start::Odd, true) | (Start::Even, false)
                    );
                pos.natural = false;
                break;
            }
            let b = &doc.blocks[pos.block];
            let width = sec.cols[col].0;
            let x = sec.margins[3] + sec.cols[..col].iter().map(|(w, g)| w + g).sum::<f32>();
            let para = if let Block::Para(p) = b {
                Some(&**p)
            } else {
                None
            };
            let initial = pos.row == 0 && pos.cut == 0. && pos.consumed == 0;
            // An empty section break has a source ordinal, but does not
            // occupy an extra line at the end of a non-final section.
            if initial
                && pos.block + 1 == sec.end
                && sec.end < doc.blocks.len()
                && para.is_some_and(|p| p.runs.is_empty() && p.style.numbering.is_none())
            {
                pos.block += 1;
                continue;
            }
            if initial && para.is_some_and(|p| p.style.new_page) && placed {
                pos.natural = false;
                break;
            }
            let mut gap = if initial { before(b) } else { 0. };
            if first && pos.natural {
                gap = 0.
            } else if first && pos.block > 0 {
                let prev = &doc.blocks[pos.block - 1];
                gap = if matches!(prev,Block::Para(p) if p.runs.len()==1&&matches!(p.runs[0].content,Inline::Break(Break::Page|Break::Column)))
                {
                    0.
                } else {
                    (gap - after(prev)).max(0.)
                }
            }
            if !first
                && let Some(p) = para
                && pos.block > 0
                && let Block::Para(prev) = &doc.blocks[pos.block - 1]
                && p.style.key == prev.style.key
            {
                if p.style.contextual {
                    gap = 0.
                }
                if prev.style.contextual {
                    after_prev = 0.
                }
            }
            gap = if doc.rules.add_spacing {
                gap + after_prev
            } else {
                gap.max(after_prev)
            };
            let endnote_start = initial && doc.endnotes == Some(pos.block);
            if endnote_start {
                gap = doc.note_separator;
            }
            let mut floats = if initial {
                para.map_or_else(Vec::new, |p| floats(p, sec, x, width, y + gap, index))
            } else {
                vec![]
            };
            if initial && pos.float_index > 0 {
                floats.drain(..pos.float_index.min(floats.len()));
            }
            if let Some((obj, Some((r, Wrap::TopBottom)), _)) = floats.first() {
                // An object taller than the space on a fresh page needs
                // its own page. Resume the paragraph at the next anchor.
                if first
                    && r.y <= y + gap
                    && r.bottom() + para.map_or(36., |p| p.mark.fmt.size.max(36.))
                        > bottom - reserved
                {
                    page.items.push(obj.clone());
                    pos.float_index += 1;
                    break;
                }
                if !first && r.y < y && r.h > bottom - y - reserved {
                    switch = Some(Break::Column);
                    pos.natural = true;
                    continue;
                }
            }
            obstacles.retain(|(r, _): &(Rect, Wrap)| r.bottom() > y);
            let prev_obstacles = obstacles.len();
            obstacles.extend(floats.iter().filter_map(|t| t.1).take(OBSTACLES));
            let area = Area {
                width,
                rules: doc.rules,
                pitch: sec.pitch,
                page: page_number,
                x,
                y: y + gap,
                obstacles: &obstacles,
            };
            let rows = if let Some(cached) = self.cached.take()
                && cached.block == pos.block
                && cached.width == width
            {
                pos.row = cached.next;
                cached.rows
            } else {
                match b {
                    Block::Para(p) => {
                        pos.row = 0;
                        lines::continuation(p, area, &mut self.fuel, pos.consumed)?
                    }
                    Block::Table(t) => table::table(t, area, &mut self.fuel)?,
                }
            };
            if pos.row >= rows.len() {
                pos.block += 1;
                pos.float_index = 0;
                pos.consumed = 0;
                pos.row = 0;
                pos.cut = 0.;
                continue;
            }
            if first_body {
                page.line = rows[pos.row].line;
                first_body = false
            }
            let mut room = balance.unwrap_or(bottom) - y - gap - reserved;
            if pos.row > 0 && first && para.is_none() {
                let headers = rows.iter().take_while(|r| r.header).count();
                let h = rows[..headers].iter().map(|r| r.height).sum::<f32>();
                if headers <= pos.row
                    && headers < line_limit.saturating_sub(lines_done)
                    && room > h + rows[pos.row].height.min(14.)
                {
                    for r in &rows[..headers] {
                        page.add(&r.ops, x, y)?;
                        y += r.height;
                        lines_done += 1
                    }
                    room -= h;
                }
            }
            let offset = if pos.cut > 0. {
                pos.cut - rows[pos.row].inset
            } else {
                0.
            };
            let resuming = pos.cut > 0. && !rows[pos.row].slots.is_empty();
            let mut fit = if resuming {
                1
            } else {
                prefix(&rows[pos.row..], room + offset)
            };
            let len = rows.len() - pos.row;
            if let Some(p) = para {
                if initial && !first && p.style.keep_next && fit == len && pos.block + 1 < sec.end {
                    let following = &doc.blocks[pos.block + 1];
                    let space = match following {
                        Block::Para(q) => {
                            let next = lines::paragraph(q, area, &mut self.fuel)?;
                            let count = if q.style.keep {
                                next.len()
                            } else if q.style.widow && next.len() > 1 {
                                2
                            } else {
                                1
                            };
                            next.iter().take(count).map(|line| line.height).sum::<f32>()
                        }
                        _ => 16.,
                    };
                    if rows.iter().map(|r| r.height).sum::<f32>()
                        + p.style.after.max(before(following))
                        + space
                        > room
                    {
                        fit = 0
                    }
                }
                if fit < len {
                    // Moving the paragraph can only keep it together if
                    // it will fit in an empty column. A three-line paragraph
                    // also has no legal 2+2 split under widow control.
                    let together = initial
                        && (p.style.keep || p.style.widow && len == 3)
                        && prefix(&rows, bottom - top) == len;
                    if !first && (together || p.style.widow && fit < 2) {
                        fit = 0
                    } else if p.style.widow && fit > 2 && len == fit + 1 {
                        fit -= 1
                    }
                }
            }
            if fit == 0 && !first && !rows[pos.row].split {
                obstacles.truncate(prev_obstacles);
                self.cached = Some(CachedRows::new(&pos, width, rows));
                pos.natural = true;
                switch = Some(Break::Column);
                continue;
            }
            if fit == 0
                && !first
                && rows[pos.row].split
                && !rows[pos.row]
                    .cuts
                    .iter()
                    .any(|&(_, end)| end <= room + 0.01)
            {
                self.cached = Some(CachedRows::new(&pos, width, rows));
                pos.natural = true;
                switch = Some(Break::Column);
                continue;
            }
            for (item, obstacle, back) in floats.drain(..) {
                if back {
                    behind.push(item)
                } else if let Some((r, wrap)) = obstacle {
                    if prior.is_empty()
                        && !first
                        && col == 0
                        && r.y + 0.01 < y
                        && rewrap.len() < OBSTACLES
                        && matches!(&item.op,Op::Object(o) if o.float.is_some_and(|f|!f.vertical.paragraph))
                    {
                        rewrap.push((r, wrap));
                    }
                    page.items.push(item);
                } else {
                    front.push(item)
                }
            }
            if endnote_start {
                page.note_rule(x, y + gap * 0.5, width);
            }
            y += gap;
            let mut merged = Vec::<MergedCell>::new();
            for _ in 0..fit.max(1).min(line_limit - lines_done) {
                let row = &rows[pos.row];
                if row.ops.iter().any(|i|matches!(&i.op, Op::Object(o) if matches!(o.graphic,Graphic::Equation(Some(_))) && o.w>width+0.01)){
                    page.warn("A display equation is wider than the column");
                }
                let mut add_notes: Vec<(i32, Line)> = vec![];
                let mut delta = 0.;
                for item in &row.ops {
                    if let Op::Note(id) = item.op
                        && id > 0
                        && !note_ids.contains(&id)
                        && !add_notes.iter().any(|(key, _)| *key == id)
                        && let Some(body) = doc.notes.get(&id)
                    {
                        let note = table::story(body, plain, &mut self.fuel, false)?;
                        let previous = add_notes.last().map(|(_, n)| n).or_else(|| notes.last());
                        let gap = previous.map_or(doc.note_separator, |n| n.after + n.trailing);
                        delta += gap + note.height - note.trailing;
                        add_notes.push((id, note));
                        if add_notes.len() > NEW_NOTES {
                            break;
                        }
                    }
                }
                if !first && para.is_some() && y + row.height + reserved + delta > bottom + 0.01 {
                    switch = Some(Break::Column);
                    pos.natural = true;
                    break;
                }
                reserved += delta;
                for (id, note) in add_notes {
                    note_ids.insert(id);
                    notes.push(note)
                }
                let available = (bottom - y - reserved).max(1.);
                if !row.slots.is_empty() && (pos.cut > 0. || row.height > available + 0.01) {
                    let (used, more) = page.row_fragment(row, x, y, available, &mut pos.cells)?;
                    y += used;
                    lines_done += 1;
                    placed = true;
                    first = false;
                    if more {
                        pos.cut += 1.;
                        switch = Some(Break::Column);
                        pos.natural = true;
                        break;
                    }
                    pos.cells = [0; 63];
                    pos.cut = 0.;
                    pos.row += 1;
                    continue;
                }
                let start = if pos.cut > 0. {
                    pos.cut - row.inset
                } else {
                    0.
                };
                let height = (row.height - start).max(1.);
                let mut split =
                    height > available + 0.01 && (row.split || height > bottom - top + 0.01);
                let mut cap = start + available;
                if split && !row.cuts.is_empty() {
                    let next = row
                        .cuts
                        .iter()
                        .filter(|&&(begin, end)| end > cap + 0.01 && begin >= pos.cut)
                        .map(|&(a, _)| a)
                        .min_by(f32::total_cmp);
                    if let Some(v) = next
                        && v > pos.cut + 0.01
                        && v >= row.inset
                        && (v > row.inset || pos.cut > 0.)
                    {
                        cap = v
                    } else if next.is_none() {
                        split = false
                    }
                }
                if split || pos.cut > 0. {
                    for item in &row.ops {
                        if let Op::Fill(r, c) = item.op {
                            let r = r
                                .map(item.m)
                                .intersection(Rect::new(-32000., pos.cut, 64000., available));
                            if r.h > 0. {
                                page.items
                                    .push(Item::fill(r.map(Matrix::translate(x, y - start)), c))
                            }
                        } else if item.m.5 >= pos.cut && item.m.5 < cap {
                            page.items.push(item.at(Matrix::translate(x, y - start)))
                        }
                    }
                } else {
                    let mut start = 0;
                    for slot in row.slots.iter().filter(|s| s.row_span > 1) {
                        page.add(&row.ops[start..slot.items.start], x, y)?;
                        merged.push(MergedCell {
                            end: pos.row + slot.row_span,
                            y,
                            items: &row.ops[slot.items.clone()],
                        });
                        start = slot.items.end;
                    }
                    page.add(&row.ops[start..], x, y)?;
                    for cell in &merged {
                        if cell.end <= pos.row + 1 {
                            page.add(cell.items, x, cell.y)?;
                        }
                    }
                    merged.retain(|c| c.end > pos.row + 1);
                }
                y += height.min(available);
                lines_done += 1;
                placed = true;
                first = false;
                if split {
                    pos.cut = cap.max(pos.cut + 0.05);
                    switch = Some(Break::Column);
                    pos.natural = true;
                    break;
                }
                pos.cut = 0.;
                pos.row += 1;
                pos.consumed += row.consumed;
                if let Some(kind @ (Break::Column | Break::Page)) = row.end {
                    switch = Some(kind);
                    pos.natural = false;
                    break;
                }
            }
            for cell in merged {
                page.add(cell.items, x, cell.y)?;
            }
            if pos.row >= rows.len() {
                after_prev = after(b);
                pos.block += 1;
                pos.float_index = 0;
                pos.consumed = 0;
                pos.row = 0;
                pos.cut = 0.;
                if pos.block >= doc.blocks.len() {
                    finished = true;
                    break 'flow;
                }
            } else {
                let can_split =
                    para.is_none() && (resuming || rows[pos.row].split) && bottom - y > 1.;
                self.cached = Some(CachedRows::new(&pos, width, rows));
                after_prev = 0.;
                if switch.is_none() && !can_split {
                    switch = Some(Break::Column);
                    pos.natural = true
                }
            }
            prefix_count += 1;
            if prefix_count > 8192 {
                return Err("DOCX page progress limit");
            }
        }
        page.columns(&doc.sections[section_start], top, bottom - reserved)?;
        #[cfg(test)]
        {
            let n = behind.len();
            self.trace.header = n..n + head.ops.len();
            self.trace.footer = n + head.ops.len()..n + head.ops.len() + foot.ops.len();
            self.trace.body = self.trace.footer.end..n + page.items.len();
            self.trace.bottom = bottom - reserved;
        }
        if !notes.is_empty() {
            let mut at = bottom - reserved;
            page.note_rule(ml, at + doc.note_separator * 0.5, plain.width);
            at += doc.note_separator;
            for n in notes {
                page.add(&n.ops, ml, at)?;
                at += n.height + n.after
            }
        }
        #[cfg(test)]
        {
            self.trace.notes = self.trace.body.end..behind.len() + page.items.len();
        }
        // Stable document order breaks ties within each z-order plane.
        for plane in [&mut behind, &mut front] {
            plane.sort_by_key(|item| match &item.op {
                Op::Object(o) => o.float.map_or(0, |f| f.z),
                _ => 0,
            });
        }
        if !behind.is_empty() {
            behind.extend(page.items);
            page.items = behind
        }
        page.items.extend(front);
        // A paragraph resumes at its atom offset. A row index into its
        // remaining lines belongs only to the cache, since a cold resume
        // computes a new suffix starting at row zero. Table rows, by
        // contrast, are stable source coordinates.
        if matches!(doc.blocks.get(pos.block), Some(Block::Para(_))) {
            pos.row = 0;
        }
        if !finished && !pos.progressed_from(&self.cursor) {
            return Err("DOCX pagination stopped making progress");
        }
        pos.within = if pos.section == section_start {
            pos.within + 1
        } else {
            0
        };
        pos.number += 1;
        self.cursor = pos;
        Ok((page, finished))
    }
}

impl Page {
    fn separator(&mut self, a: Point, b: Point) {
        let rule = Border {
            width: 0.5,
            color: BLACK,
            ..Border::default()
        };
        lines::rule(&mut self.items, a, b, rule)
    }
    fn note_rule(&mut self, x: f32, y: f32, width: f32) {
        self.separator(Point::new(x, y), Point::new(x + width.min(144.), y))
    }
    fn columns(&mut self, section: &Section, start: f32, end: f32) -> Result<()> {
        if section.separator && end > start {
            let mut x = section.margins[3];
            for (w, space) in section
                .cols
                .iter()
                .take(section.cols.len().saturating_sub(1))
            {
                if self.items.len() >= 150_000 {
                    return Err("DOCX page display limit");
                }
                let mid = x + w + space * 0.5;
                self.separator(Point::new(mid, start), Point::new(mid, end));
                x += w + space;
            }
        }
        Ok(())
    }
    /// Split every cell independently. A short label that doesn't fit
    /// can move to the next page while a neighbouring paragraph places
    /// its first line. Reapply top padding on continuation pages.
    fn row_fragment(
        &mut self,
        row: &Line,
        x: f32,
        y: f32,
        room: f32,
        starts: &mut [usize; 63],
    ) -> Result<(f32, bool)> {
        let first = self.items.len();
        let mut height = 0f32;
        let mut more = false;
        let mut progress = false;
        let mut chunks = Vec::with_capacity(row.slots.len());
        for (i, slot) in row.slots.iter().enumerate() {
            let cuts = &row.cuts[slot.cuts.clone()];
            let prev = starts[i];
            let offset = cuts.get(prev).map_or(0., |v| v.0 - slot.inset);
            let mut end = prev.min(cuts.len());
            while end < cuts.len() && cuts[end].1 - offset <= room + 0.01 {
                end += 1
            }
            progress |= end > prev;
            chunks.push((prev, end, offset))
        }
        for (i, slot) in row.slots.iter().enumerate() {
            let cuts = &row.cuts[slot.cuts.clone()];
            let (prev, mut end, offset) = chunks[i];
            if prev >= cuts.len() && !cuts.is_empty() {
                continue;
            }
            if !progress && end < cuts.len() {
                end += 1
            }
            let cap = cuts.get(end).map_or(f32::MAX, |v| v.0);
            let start = if prev == 0 { f32::MIN } else { cuts[prev].0 };
            for item in &row.ops[slot.items.clone()] {
                if item.m.5 >= start && item.m.5 < cap {
                    self.items.push(item.at(Matrix::translate(x, y - offset)))
                }
            }
            starts[i] = end;
            more |= end < cuts.len();
            height = height.max(slot.height - offset)
        }
        let used = if more { room } else { height.min(room).max(1.) };
        if let (Some(a), Some(b)) = (row.slots.first(), row.slots.last()) {
            let mut backgrounds = vec![];
            for it in &row.ops[..a.items.start] {
                if let Op::Fill(mut r, c) = it.op {
                    r.h = used;
                    backgrounds.push(Item::fill(r.map(Matrix::translate(x, y)), c))
                }
            }
            self.items.splice(first..first, backgrounds);
            for it in &row.ops[b.items.end..] {
                if let Op::Rule(p, q, border) = it.op {
                    let place =
                        |p: Point| Point::new(x + p.x, y + if p.y > 0. { used } else { 0. });
                    lines::rule(&mut self.items, place(p), place(q), border);
                }
            }
            if more {
                for slot in &row.slots {
                    let (left, right, border) = slot.fragment_bottom;
                    lines::rule(
                        &mut self.items,
                        Point::new(x + left, y + used),
                        Point::new(x + right, y + used),
                        border,
                    )
                }
            }
        }
        if self.items.len() > 150000 {
            return Err("DOCX row limit");
        }
        Ok((used, more))
    }
}

#[cfg(test)]
#[path = "../../../tests/original/docx_fixture.rs"]
pub(crate) mod original_docx_fixture;

#[cfg(test)]
#[path = "../../../tests/original/word_checkpoint.rs"]
pub(crate) mod original_word_checkpoint;

#[cfg(test)]
#[path = "../../../tests/original/word_layout.rs"]
pub(crate) mod original_word_layout;
