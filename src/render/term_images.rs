//! Display graphics owned by the panel's VT. Never forward a child's
//! terminal commands, file references, or image ids.
use super::{Screen, Style, graphics, terminal::visible_grid, transport::Transport};
use crate::{
    caps::Protocol,
    editor::Editor,
    terminal::Tab,
    vt::{
        self,
        graphics::{Picture, Piece},
    },
};
use std::{collections::BTreeMap, fmt::Write};

// Disjoint from Quick Look below and the folder grid above.
const FIRST: u32 = 2_800_000_000;
const LAST: u32 = 3_000_000_000;
type Key = (u64, u64); // terminal id and monotonic VT image key

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layer {
    key: Key,
    piece: Piece,
    z: i32,
    cell: (usize, usize),
}

#[derive(Default)]
pub(super) struct Frame {
    layers: Vec<Layer>,
    sixel: bool,
    paint: bool,
}

#[derive(Default)]
pub(super) struct Overlay {
    next: u32,
    uploads: BTreeMap<Key, u32>,
    placed: BTreeMap<(u32, usize), Layer>,
    sixel: Vec<Layer>,
}

fn picture(e: &Editor, key: Key) -> Option<&Picture> {
    e.terminal
        .tabs
        .iter()
        .find(|t| t.id == key.0)?
        .vt
        .picture(key.1)
}

impl Overlay {
    pub fn kitty(&self) -> bool {
        !self.uploads.is_empty()
    }

    pub fn prepare(&self, e: &Editor, s: &mut Screen, previous: &mut Screen, wiped: bool) -> Frame {
        let mut frame = Frame::default();
        if let Some((t, left, top)) = visible_grid(e)
            && let Some((proto, cw, ch)) = e.caps.pixels()
        {
            frame.sixel = proto == Protocol::Sixel;
            let grid = (
                t.vt.cols().min(s.cols.saturating_sub(left + 1)),
                t.vt.rows().min(s.rows.saturating_sub(top + 2)),
            );
            // A checkerboard erasure must not create millions of host
            // packets. Fall back to the ordinary bounded cell rendering.
            let mut pixels = 0u64;
            for view in t.vt.pictures(t.offset) {
                if !view.pieces((cw, ch), grid, |mut piece| {
                    pixels += (piece.cells.w * cw) as u64 * (piece.cells.h * ch) as u64;
                    if frame.layers.len() >= 4096 || frame.sixel && pixels > 4_194_304 {
                        return false;
                    }
                    piece.cells.x += left;
                    piece.cells.y += top;
                    frame.layers.push(Layer {
                        key: (t.id, view.place.image),
                        piece,
                        z: view.place.z,
                        cell: (cw, ch),
                    });
                    true
                }) {
                    frame.layers.clear();
                    blocks(t, (left, top), s);
                    break;
                }
            }
        }
        // Sixels are painted into the cell plane. Redraw even unchanged
        // pixels when text underneath them has changed. Mark only the old
        // boxes as dirty so removing a picture also restores blank cells.
        let touched = |layer: &Layer| {
            let r = layer.piece.cells;
            (r.y..r.y + r.h).any(|y| {
                let start = y * s.cols + r.x;
                s.cells[start..start + r.w] != previous.cells[start..start + r.w]
            })
        };
        let next = if frame.sixel { &frame.layers[..] } else { &[] };
        frame.paint = wiped || self.sixel != next || next.iter().any(touched);
        if frame.paint && !wiped {
            for old in &self.sixel {
                let r = old.piece.cells;
                for y in r.y..r.y + r.h {
                    let start = y * s.cols + r.x;
                    for cell in &mut previous.cells[start..start + r.w] {
                        // A control character can never occur in a drawn
                        // cell. Only the comparison frame gets this marker.
                        cell.ch = '\x01';
                    }
                }
            }
        }
        frame
    }

    fn allocate(&mut self) -> u32 {
        loop {
            let id = self.next.max(FIRST);
            self.next = if id + 1 == LAST { FIRST } else { id + 1 };
            if !self.uploads.values().any(|&v| v == id) {
                return id;
            }
        }
    }
    pub fn draw(
        &mut self,
        e: &Editor,
        frame: Frame,
        wiped: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if self.uploads.is_empty() && self.sixel.is_empty() && frame.layers.is_empty() {
            return;
        }
        const END: &str = "\x1b[?2026l";
        debug_assert!(out.ends_with(END));
        out.truncate(out.len() - END.len());
        let start = out.len();
        out.push_str("\x1b7");
        self.uploads.retain(|&k, id| {
            if !wiped && picture(e, k).is_some() {
                return true;
            }
            let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={id}\x1b\\");
            false
        });
        if wiped {
            self.placed.clear();
        }
        let mut desired = BTreeMap::new();
        if !frame.sixel {
            let mut counts = BTreeMap::<u32, usize>::new();
            for layer in frame.layers {
                let key = layer.key;
                let id = if let Some(&id) = self.uploads.get(&key) {
                    id
                } else {
                    let Some(img) = picture(e, key) else {
                        continue;
                    };
                    let id = self.allocate();
                    tx.upload_rgba(
                        out,
                        id,
                        img.width,
                        img.height,
                        &img.rgba,
                        &crate::formats::deflate::Packed::Untried,
                    );
                    self.uploads.insert(key, id);
                    id
                };
                let slot = counts.entry(id).or_default();
                *slot += 1;
                desired.insert((id, *slot), layer);
            }
            self.sixel.clear();
        } else {
            if frame.paint {
                for l in &frame.layers {
                    let Some(img) = picture(e, l.key) else {
                        continue;
                    };
                    let p = l.piece;
                    let r = p.cells;
                    let _ = write!(out, "\x1b[{};{}H", r.y + 1, r.x + 1);
                    graphics::sixel(out, r.w * l.cell.0, r.h * l.cell.1, |x, y| {
                        p.sample(img, x, y)
                    });
                }
            }
            self.sixel = frame.layers;
        }
        for &(id, p) in self.placed.keys() {
            if !desired.contains_key(&(id, p)) {
                let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={id},p={p}\x1b\\");
            }
        }
        for (&(id, slot), l) in &desired {
            if self.placed.get(&(id, slot)) == Some(l) {
                continue;
            }
            let p = l.piece;
            let (src, r) = (p.src, p.cells);
            let _ = write!(
                out,
                "\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={id},p={slot},x={},y={},w={},h={},z={}",
                r.y + 1,
                r.x + 1,
                src.x,
                src.y,
                src.w,
                src.h,
                l.z
            );
            if p.native {
                let _ = write!(out, ",X={},Y={}", p.offset.0, p.offset.1);
            } else {
                let _ = write!(out, ",c={},r={}", r.w, r.h);
            }
            out.push_str("\x1b\\");
        }
        self.placed = desired;
        if out.len() == start + 2 {
            out.truncate(start);
        } else {
            out.push_str("\x1b8");
        }
        out.push_str(END);
    }
}

pub(super) fn blocks(t: &Tab, (left, top): (usize, usize), s: &mut Screen) {
    let grid = (
        t.vt.cols().min(s.cols.saturating_sub(left)),
        t.vt.rows().min(s.rows.saturating_sub(top)),
    );
    for v in t.vt.pictures(t.offset) {
        let p = v.place;
        let r = v.bounds(grid);
        for j in r.y..r.y + r.h {
            let y = top + (v.top + j as isize) as usize;
            for i in 0..r.w {
                if p.erased(i, j) {
                    continue;
                }
                let x = left + p.col + i;
                let old = &s.cells[y * s.cols + x];
                if p.z < 0 && old.ch != ' ' {
                    continue;
                }
                let bg = match old.style {
                    Style::Terminal(p) => p.bg,
                    _ => 0,
                };
                let (ch, fg, bg) = match (v.half(i, j, false), v.half(i, j, true)) {
                    (None, None) => continue,
                    (Some(a), Some(b)) => ('▀', a, vt::TRUE | b),
                    (Some(a), _) => ('▀', a, bg),
                    (_, Some(b)) => ('▄', b, bg),
                };
                s.put(
                    y,
                    x,
                    ch,
                    Style::Terminal(vt::Paint {
                        fg: vt::TRUE | fg,
                        bg,
                        flags: 0,
                    }),
                );
            }
        }
    }
}
