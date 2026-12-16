//! Pixel-aligned, reusable Kitty bands and selection swatches. The same
//! clipped boxes feed the sixel compositor and the cell fallback.
use super::{Screen, Style, graphics::Placement, transport::Transport};
use crate::{
    dialog::Rect,
    editor::Editor,
    formats::image::{Image, Mode},
    vector::{
        self,
        pages::Gesture,
        strip::{Key, Sheet},
    },
};
use std::{collections::BTreeMap, fmt::Write};

fn resident(e: &Editor) -> Option<&Sheet> {
    let p = e.doc().pages()?;
    let sheet = p.sheet.as_deref()?;
    let (protocol, _, _) = e.image_protocol()?;
    (p.width
        && protocol == crate::caps::Protocol::Kitty
        && sheet.plan.grid == e.vector_grid()
        && !sheet.bands.is_empty())
    .then_some(sheet)
}

pub(super) fn strip(e: &Editor) -> Option<&Sheet> {
    if e.doc().vector.as_ref()?.mode != Mode::Auto
        || e.loading.is_some()
        || e.panel.visible
        || !e.graphical_ui() && (e.menu.is_some() || e.has_modal())
    {
        return None;
    }
    resident(e)
}
pub(super) fn drag(e: &Editor) -> Option<Rect> {
    let (a, b) = if let Some(p) = e.doc().pages() {
        if let Gesture::Box(a, b) = p.gesture {
            (a, b)
        } else {
            return None;
        }
    } else {
        e.doc().image_drag?
    };
    let r = vector::Rect::points([a, b])?;
    if r.w < 1. && r.h < 1. {
        return None;
    }
    Some(Rect {
        x: r.x as usize,
        y: r.y as usize,
        w: (r.w as usize).max(2),
        h: (r.h as usize).max(2),
    })
}
pub(super) const FIRST: u32 = 100_000;
pub(super) const IDS: u32 = 1_000_000_000;

const BOX: u32 = 99995;
const SELECT: u32 = 99996;
const EDGE: u32 = 99997;
pub(super) fn ink(id: u32) -> [u8; 4] {
    match id {
        SELECT => [42, 135, 255, 105],
        EDGE => [44, 121, 252, 255],
        _ => [66, 147, 251, 45],
    }
}
pub(super) fn marks(e: &Editor) -> Vec<(u32, Rect)> {
    let mut out = vec![];
    let g = e.vector_grid();
    let viewport = vector::Rect::new(0., 0., (g.w * g.cw) as f32, (g.h * g.ch) as f32);
    if let Some(p) = e.doc().pages().filter(|p| !p.selection.boxes.is_empty()) {
        let areas = e.doc().vector.as_ref().unwrap().page_rects(g);
        for &(page, r) in p.selection.boxes.iter().take(16384) {
            if let Some((_, dest)) = areas.iter().find(|&&(i, _)| i == page)
                && let Some(bounds) = p.source.size(page)
            {
                let area = r.map(bounds.fit(*dest, "none")).intersection(viewport);
                if area.w > 0. && area.h > 0. {
                    out.push((
                        SELECT,
                        Rect {
                            x: area.x as usize,
                            y: area.y as usize,
                            w: area.w.ceil() as usize,
                            h: area.h.ceil() as usize,
                        },
                    ));
                    if out.len() > 1024 {
                        break;
                    }
                }
            }
        }
    }
    if let Some(r) = drag(e) {
        out.push((BOX, r));
        out.extend(outline(r, 2).map(|edge| (EDGE, edge)));
    }
    out
}
fn outline(r: Rect, size: usize) -> [Rect; 4] {
    [
        Rect { h: size, ..r },
        Rect {
            y: r.y + r.h - size,
            h: size,
            ..r
        },
        Rect { w: size, ..r },
        Rect {
            x: r.x + r.w - size,
            w: size,
            ..r
        },
    ]
}
pub(super) fn burn(e: &Editor, img: &mut Image, left: usize, top: usize) {
    tint(
        img,
        left,
        top,
        marks(e).into_iter().map(|(id, r)| (ink(id), r)),
    );
}
fn tint(
    img: &mut Image,
    left: usize,
    top: usize,
    marks: impl IntoIterator<Item = ([u8; 4], Rect)>,
) {
    let mut budget = img.pixels.len() * 4;
    for (c, r) in marks {
        let dx = r.x.saturating_sub(left);
        let dy = r.y.saturating_sub(top);
        let x1 = img.width.min((r.x + r.w).saturating_sub(left));
        let y1 = img.height.min((r.y + r.h).saturating_sub(top));
        if dx >= x1 || dy >= y1 {
            continue;
        }
        let cost = (x1 - dx) * (y1 - dy);
        if cost > budget {
            break;
        }
        budget -= cost;
        for y in dy..y1 {
            for px in &mut img.pixels[y * img.width + dx..y * img.width + x1] {
                if px[3] == 0 {
                    *px = c;
                    continue;
                }
                for i in 0..3 {
                    px[i] = ((px[i] as u32 * (255 - c[3] as u32) + c[i] as u32 * c[3] as u32) / 255)
                        as u8
                }
            }
        }
    }
}
pub(super) fn cells(e: &Editor, s: &mut Screen) {
    let l = e.layout();
    let g = e.vector_grid();
    for (id, r) in marks(e) {
        if id == BOX {
            continue;
        }
        for y in r.y / g.ch..(r.y + r.h).div_ceil(g.ch).min(g.h) {
            for x in r.x / g.cw..(r.x + r.w).div_ceil(g.cw).min(g.w) {
                if let Some(c) = s.cells.get_mut((l.top + y) * s.cols + l.left + x) {
                    c.style = Style::Selected
                }
            }
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
struct Put {
    id: u32,
    p: usize,
    sx: Rect,
    x: usize,
    y: usize,
    z: usize,
}
#[derive(Default)]
pub(super) struct Overlay {
    bands: BTreeMap<(u64, Key), u32>,
    swatches: Vec<u32>,
    last: Vec<Put>,
    seq: u32,
    cell: (usize, usize),
}
impl Overlay {
    pub fn active(&self) -> bool {
        !self.bands.is_empty() || !self.swatches.is_empty()
    }
    pub fn draw(
        &mut self,
        e: &Editor,
        base: Option<Placement>,
        reset: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if reset && self.active() {
            // A screen erase need not free unplaced (hidden) bands.
            const END: &str = "\x1b[?2026l";
            out.truncate(out.len() - END.len());
            for id in self.bands.values().chain(&self.swatches) {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
            }
            out.push_str(END);
            *self = Self::default()
        }
        let sheet = strip(e);
        let kitty = base.is_some_and(Placement::kitty);
        if sheet.is_none() && !kitty && !self.active() {
            return;
        }
        let g = e.vector_grid();
        let l = e.layout();
        let mut plan = vec![];
        let mut next = BTreeMap::new();
        let mut swatches = vec![];
        let mut bytes = String::new();
        if let Some(sheet) = sheet {
            for b in &sheet.bands {
                let key = (e.doc().id, b.key);
                let id = *self.bands.entry(key).or_insert_with(|| {
                    self.seq = self.seq.wrapping_add(1) % IDS;
                    let id = FIRST + self.seq;
                    tx.upload_rgba(
                        &mut bytes,
                        id,
                        b.image.width,
                        b.image.height,
                        b.image.pixels.as_flattened(),
                        &b.packed,
                    );
                    id
                });
                next.insert(key, id);
                plan.push(Put {
                    id,
                    p: 1,
                    sx: b.src,
                    x: l.left * g.cw + b.x,
                    y: l.top * g.ch + b.y,
                    z: 1,
                })
            }
        }
        // Hiding the strip (a menu or the cell modes) removes placements,
        // but the terminal can retain the current viewport's bands. Never
        // reuse an id for a different tab or a band outside this viewport.
        if sheet.is_none()
            && let Some(hidden) = resident(e)
        {
            for band in &hidden.bands {
                let key = (e.doc().id, band.key);
                if let Some(&id) = self.bands.get(&key) {
                    next.insert(key, id);
                }
            }
        }
        if sheet.is_some() || kitty {
            const N: usize = 128;
            'marks: for (id, r) in marks(e) {
                if !swatches.contains(&id) {
                    swatches.push(id);
                    if !self.swatches.contains(&id) {
                        tx.upload(
                            &mut bytes,
                            id,
                            &Image {
                                pixels: vec![ink(id); N * N],
                                width: N,
                                height: N,
                                x: 0,
                                y: 0,
                                zoom: 0,
                                kind: "Swatch",
                                mode: Mode::Auto,
                            },
                        )
                    }
                }
                let right = (r.x + r.w).min(g.w * g.cw);
                let bottom = (r.y + r.h).min(g.h * g.ch);
                for y in (r.y..bottom).step_by(N) {
                    for x in (r.x..right).step_by(N) {
                        if plan.len() > 2048 {
                            break 'marks;
                        }
                        plan.push(Put {
                            id,
                            p: plan.len() + 1,
                            sx: Rect {
                                x: 0,
                                y: 0,
                                w: (right - x).min(N),
                                h: (bottom - y).min(N),
                            },
                            x: l.left * g.cw + x,
                            y: l.top * g.ch + y,
                            z: if id == EDGE { 4 } else { 3 },
                        })
                    }
                }
            }
        }
        let metrics = (g.cw, g.ch);
        if self.last == plan
            && self.cell == metrics
            && bytes.is_empty()
            && self.bands == next
            && self.swatches == swatches
        {
            return;
        }
        const END: &str = "\x1b[?2026l";
        out.truncate(out.len() - END.len());
        for (&key, id) in &self.bands {
            if !next.contains_key(&key) {
                let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
            } else if sheet.is_none() && !self.last.is_empty() {
                let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={id}\x1b\\");
            }
        }
        for &id in &self.swatches {
            let kind = if swatches.contains(&id) { 'i' } else { 'I' };
            let _ = write!(out, "\x1b_Ga=d,d={kind},q=2,i={id}\x1b\\");
        }
        out.push_str(&bytes);
        out.push_str("\x1b7");
        for a in &plan {
            let r = a.sx;
            let _ = write!(
                out,
                "\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={},p={},x={},y={},w={},h={},X={},Y={},z={}\x1b\\",
                a.y / g.ch + 1,
                a.x / g.cw + 1,
                a.id,
                a.p,
                r.x,
                r.y,
                r.w,
                r.h,
                a.x % g.cw,
                a.y % g.ch,
                a.z
            );
        }
        out.push_str("\x1b8");
        out.push_str(END);
        self.cell = metrics;
        self.bands = next;
        self.swatches = swatches;
        self.last = plan;
    }
}

#[cfg(test)]
#[path = "../../tests/original/page_marks.rs"]
pub(crate) mod original_page_marks;
