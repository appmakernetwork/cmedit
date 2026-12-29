//! Bounded terminal pictures. The child chooses a logical id and a layer,
//! never a host resource name. Only the renderer can allocate outer ids.
mod geometry;
mod kitty;
mod sixel;
#[cfg(test)]
pub(crate) use sixel::decode as decode_sixel;
#[cfg(test)]
mod tests;

use super::Vt;
pub(crate) use geometry::Piece;
pub use geometry::{Region, Visible};
use std::collections::{BTreeMap, VecDeque};

const PIXELS: usize = 4096 * 4096;
const STORE_BYTES: usize = 96 * 1024 * 1024;
const MAX_PICTURES: usize = 1024;
const MAX_PLACES: usize = 1024;
pub(super) const STRING_LIMIT: usize = 32 * 1024 * 1024;

pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub id: u32,
    pub number: u32,
}

impl Picture {
    fn new(width: usize, height: usize, rgba: Vec<u8>) -> Self {
        debug_assert_eq!(rgba.len(), width * height * 4);
        debug_assert!(width > 0 && height > 0 && width * height <= PIXELS);
        Self {
            width,
            height,
            rgba,
            id: 0,
            number: 0,
        }
    }
}

/// Primary rows use absolute scrollback coordinates. Alternate rows and
/// partially scrolled pictures may be above the top of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    alt: bool,
    line: i64,
}
impl Anchor {
    fn plus(self, y: usize) -> Self {
        Self {
            line: self.line + y as i64,
            ..self
        }
    }
}

pub struct Place {
    pub key: u64,
    pub image: u64,
    pub pid: u32,
    anchor: Anchor,
    pub col: usize,
    pub region: Region,
    pub z: i32,
    // Sixel belongs to the cells. Allocate an erasure bitmap on first
    // contact only. Kitty placements are independent layers.
    pub sixel: bool,
    erased: Vec<u64>,
    pub removed: usize,
}
impl Place {
    fn new(image: u64, anchor: Anchor, col: usize, region: Region, sixel: bool) -> Self {
        Self {
            key: 0,
            image,
            pid: 0,
            anchor,
            col,
            region,
            z: 0,
            sixel,
            erased: Vec::new(),
            removed: 0,
        }
    }
    fn bottom(&self) -> i64 {
        self.anchor.line + self.region.rows as i64
    }
    fn intersects(&self, start: Anchor, rows: usize) -> bool {
        self.anchor.alt == start.alt
            && self.bottom() > start.line
            && self.anchor.line < start.line + rows as i64
    }
    fn erase(&mut self, start: Anchor, left: usize, right: usize) -> bool {
        if !self.sixel || !self.intersects(start, 1) {
            return true;
        }
        let w = self.region.cols;
        let x = left.saturating_sub(self.col);
        let end = right.saturating_sub(self.col).min(w);
        if x >= end {
            return true;
        }
        let cells = w * self.region.rows;
        if self.erased.is_empty() {
            self.erased.resize(cells.div_ceil(64), 0);
        }
        let offset = (start.line - self.anchor.line) as usize * w;
        for bit in offset + x..offset + end {
            let word = &mut self.erased[bit / 64];
            let mask = 1u64 << (bit % 64);
            self.removed += usize::from(*word & mask == 0);
            *word |= mask;
        }
        self.removed < cells
    }
    pub fn erased(&self, x: usize, y: usize) -> bool {
        if x >= self.region.cols || y >= self.region.rows {
            return false;
        }
        let i = y * self.region.cols + x;
        self.erased
            .get(i / 64)
            .is_some_and(|v| v & (1 << (i % 64)) != 0)
    }
}

// A rapid LF or SU/SD flood must not walk every placement per line.
// Keep the extremes too. A picture that scrolled all the way out and
// would return on a reverse scroll is still gone.
#[derive(Clone, Copy)]
struct Scroll {
    start: Anchor,
    rows: usize,
    delta: i64,
    low: i64,
    high: i64,
}

#[derive(Default)]
pub(super) struct Store {
    images: BTreeMap<u64, Picture>,
    ids: BTreeMap<u32, u64>,
    places: VecDeque<Place>,
    serial: u64,
    next_id: u32,
    bytes: usize,
    sixels: usize,
    pending: Option<kitty::Upload>,
    scroll: Option<Scroll>,
    erase: Option<(Anchor, usize, usize)>,
}
impl Store {
    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
    fn free_id(&mut self) -> u32 {
        loop {
            self.next_id = self.next_id % 1_999_999_999 + 1;
            if !self.ids.contains_key(&self.next_id) {
                return self.next_id;
            }
        }
    }
    fn insert(&mut self, mut image: Picture, id: u32, number: u32) -> u64 {
        self.flush();
        image.id = if id == 0 && number != 0 {
            self.free_id()
        } else {
            id
        };
        image.number = number;
        if let Some(&old) = self.ids.get(&image.id) {
            self.remove(old);
        }
        // Charge the real allocation, even when the last inbound packet
        // carried extra bytes or grew a buffer past the exact pixel count.
        let size = image.rgba.capacity();
        debug_assert!(size <= STORE_BYTES);
        while self.images.len() >= MAX_PICTURES || self.bytes + size > STORE_BYTES {
            let key = *self.images.first_key_value().unwrap().0;
            self.remove(key);
        }
        let key = self.next();
        if image.id != 0 {
            self.ids.insert(image.id, key);
        }
        self.bytes += size;
        self.images.insert(key, image);
        key
    }
    fn free(&mut self, key: u64) {
        if let Some(image) = self.images.remove(&key) {
            self.bytes -= image.rgba.capacity();
            if image.id != 0 {
                self.ids.remove(&image.id);
            }
        }
    }
    fn remove(&mut self, key: u64) {
        self.places.retain(|place| {
            if place.image == key && place.sixel {
                self.sixels -= 1;
            }
            place.image != key
        });
        self.free(key);
    }
    fn by_number(&self, n: u32) -> Option<u64> {
        if n == 0 {
            return None;
        }
        self.images
            .iter()
            .rev()
            .find(|(_, i)| i.number == n)
            .map(|(&k, _)| k)
    }
    fn add(&mut self, mut p: Place) {
        self.flush();
        if p.pid != 0 {
            self.retain(|other| other.image != p.image || other.pid != p.pid);
        }
        if self.places.len() >= MAX_PLACES {
            let old = self.places.pop_front().unwrap();
            self.sixels -= usize::from(old.sixel);
            if self.images[&old.image].id == 0 {
                self.free(old.image);
            }
        }
        self.sixels += usize::from(p.sixel);
        p.key = self.next();
        self.places.push_back(p);
    }
    fn retain(&mut self, mut keep: impl FnMut(&mut Place) -> bool) {
        self.places.retain_mut(|p| {
            if keep(p) {
                return true;
            }
            self.sixels -= usize::from(p.sixel);
            // An anonymous image can never be placed a second time.
            if self.images[&p.image].id == 0 {
                self.bytes -= self.images.remove(&p.image).unwrap().rgba.capacity();
            }
            false
        });
    }
    fn flush(&mut self) {
        if let Some((start, left, right)) = self.erase.take() {
            self.retain(|p| p.erase(start, left, right));
        }
        if let Some(s) = self.scroll.take() {
            self.retain(|p| {
                if !p.intersects(s.start, s.rows) {
                    return true;
                }
                if p.bottom() + s.low <= s.start.line
                    || p.anchor.line + s.high >= s.start.line + s.rows as i64
                {
                    return false;
                }
                p.anchor.line += s.delta;
                true
            });
        }
    }
    fn scroll(&mut self, start: Anchor, rows: usize, delta: i64) {
        if self.places.is_empty() || delta == 0 {
            return;
        }
        if let Some(s) = &mut self.scroll
            && s.start == start
            && s.rows == rows
        {
            s.delta += delta;
            s.low = s.low.min(s.delta);
            s.high = s.high.max(s.delta);
            return;
        }
        self.flush();
        self.scroll = Some(Scroll {
            start,
            rows,
            delta,
            low: delta,
            high: delta,
        });
    }
    fn erase(&mut self, start: Anchor, left: usize, right: usize) {
        if self.sixels == 0 || left >= right {
            return;
        }
        if let Some((row, a, b)) = &mut self.erase
            && *row == start
            && left <= *b
            && right >= *a
        {
            *a = left.min(*a);
            *b = right.max(*b);
            return;
        }
        self.flush();
        self.erase = Some((start, left, right));
    }
    pub(super) fn finish(&mut self, first: usize) {
        self.flush();
        if !self.places.is_empty()
            && self
                .places
                .iter()
                .any(|p| !p.anchor.alt && p.bottom() <= first as i64)
        {
            self.retain(|p| p.anchor.alt || p.bottom() > first as i64);
        }
    }
    pub(super) fn abort_upload(&mut self) {
        self.pending = None;
    }
    pub(super) fn reset(&mut self) {
        // Outer image handles must stay unique across RIS and capability changes.
        *self = Self {
            serial: self.serial,
            ..Default::default()
        };
    }
    pub(super) fn leave_alt(&mut self) {
        self.flush();
        self.retain(|p| !p.anchor.alt);
    }
    pub(super) fn resize_alt(&mut self, pushed: usize) {
        if pushed > 0 {
            self.flush();
            self.retain(|p| {
                if p.anchor.alt {
                    p.anchor.line -= pushed as i64;
                }
                !p.anchor.alt || p.bottom() > 0
            });
        }
    }
}

impl Vt {
    fn anchor(&self) -> Anchor {
        Anchor {
            alt: self.alternate,
            line: if self.alternate {
                0
            } else {
                self.live_top() as i64
            },
        }
    }
    pub(super) fn erase_picture(&mut self, row: usize, left: usize, right: usize) {
        if self.pictures.sixels != 0 {
            self.pictures.erase(self.anchor().plus(row), left, right);
        }
    }
    pub(super) fn clear_pictures(&mut self, history: bool) {
        let (base, rows) = (self.anchor(), self.rows());
        self.pictures.flush();
        self.pictures.retain(|p| {
            if history {
                p.anchor.alt || p.anchor.line >= base.line
            } else {
                !p.intersects(base, rows)
            }
        });
    }
    pub(super) fn move_pictures(&mut self, top: usize, rows: usize, n: usize, up: bool) {
        if !self.pictures.places.is_empty() {
            self.pictures.scroll(
                self.anchor().plus(top),
                rows,
                if up { -(n as i64) } else { n as i64 },
            );
        }
    }
    fn advance_picture(&mut self, region: Region, right: bool) {
        for _ in 1..region.rows {
            self.index(true);
        }
        if right {
            let x = self.grid.cursor.x + region.cols;
            self.grid.cursor.x = x.min(self.cols() - 1);
            self.grid.pending = x >= self.cols();
        } else {
            self.grid.cursor.x = 0;
            self.index(true);
        }
    }
    pub(crate) fn picture(&self, key: u64) -> Option<&Picture> {
        self.pictures.images.get(&key)
    }
    /// Most recent layers, until they cover twice the visible grid.
    /// Return in paint order and do no work proportional to source pixels.
    pub fn pictures(&self, back: usize) -> Vec<Visible<'_>> {
        let mut view = Vec::new();
        let mut base = self.anchor();
        base.line -= back.min(self.max_scroll()) as i64;
        let mut budget = 2 * self.rows() * self.cols();
        for place in self.pictures.places.iter().rev() {
            if !place.intersects(base, self.rows()) || place.col >= self.cols() {
                continue;
            }
            let row = place.anchor.line - base.line;
            let height = (row + place.region.rows as i64).min(self.rows() as i64) - row.max(0);
            let width = place.region.cols.min(self.cols() - place.col);
            budget = budget.saturating_sub(width * height as usize);
            view.push(Visible {
                top: row as isize,
                place,
                picture: &self.pictures.images[&place.image],
            });
            if budget == 0 {
                break;
            }
        }
        view.reverse();
        view
    }
}

#[cfg(test)]
#[path = "../../../tests/original/vt_graphics.rs"]
pub(crate) mod original_vt_graphics;
