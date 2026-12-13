//! Direct Kitty graphics from programs in the panel. Transport names and
//! child-provided strings are never handed to the OS or the real terminal.
use super::{PIXELS, Picture, Place, Region, Vt};
use crate::{
    dialog::Rect,
    encoding::append64,
    formats::{image, inflate},
};
use std::{collections::BTreeSet, fmt::Write};

const TRANSFER: usize = 96 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default, Clone, Copy)]
struct Command {
    action: u8,
    quiet: u32,
    format: u32,
    medium: u8,
    compression: u8,
    width: usize,
    height: usize,
    id: u32,
    number: u32,
    pid: u32,
    more: bool,
    source: Rect,
    offset: (usize, usize),
    cells: (usize, usize),
    keep_cursor: bool,
    z: i32,
    delete: u8,
    placeholder: bool,
}

fn number(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    for &c in bytes {
        if !c.is_ascii_digit() {
            return 0;
        }
        value = value.saturating_mul(10).saturating_add((c - b'0') as u32);
    }
    value
}
impl Command {
    fn parse(body: &[u8]) -> Option<(Self, &[u8])> {
        let mut k = Self {
            action: b't',
            format: 32,
            medium: b'd',
            delete: b'a',
            ..Default::default()
        };
        let mut parts = body.splitn(2, |&c| c == b';');
        let header = parts.next()?;
        for field in header.split(|&b| b == b',').filter(|s| !s.is_empty()) {
            let &[key, b'=', ref value @ ..] = field else {
                return None;
            };
            let ch = value.first().copied().unwrap_or(0);
            let val = number(value);
            match key {
                b'a' => k.action = ch,
                b'q' => k.quiet = val,
                b'f' => k.format = val,
                b't' => k.medium = ch,
                b'o' => k.compression = ch,
                b's' => k.width = val as usize,
                b'v' => k.height = val as usize,
                b'i' => k.id = val,
                b'I' => k.number = val,
                b'p' => k.pid = val,
                b'm' => k.more = val == 1,
                b'x' => k.source.x = val as usize,
                b'y' => k.source.y = val as usize,
                b'w' => k.source.w = val as usize,
                b'h' => k.source.h = val as usize,
                b'X' => k.offset.0 = val as usize,
                b'Y' => k.offset.1 = val as usize,
                b'c' => k.cells.0 = val as usize,
                b'r' => k.cells.1 = val as usize,
                b'C' => k.keep_cursor = val == 1,
                b'z' => {
                    k.z = if let Some(rest) = value.strip_prefix(b"-") {
                        (-(number(rest) as i64)).max(i32::MIN as i64) as i32
                    } else {
                        val.min(i32::MAX as u32) as i32
                    }
                }
                b'd' => k.delete = ch,
                b'U' => k.placeholder = val != 0,
                _ => {}
            }
        }
        Some((k, parts.next().unwrap_or_default()))
    }
    fn answer(self, v: &mut Vt, id: u32, msg: &str) {
        if (self.id == 0 && self.number == 0) || self.quiet >= 2 || self.quiet == 1 && msg == "OK" {
            return;
        }
        let id = if id == 0 { self.id } else { id };
        let mut s = format!("\x1b_Gi={id}");
        if self.number != 0 {
            let _ = write!(s, ",I={}", self.number);
        }
        if self.pid != 0 {
            let _ = write!(s, ",p={}", self.pid);
        }
        let _ = write!(s, ";{msg}\x1b\\");
        v.reply(s);
    }
    fn decode(self, mut raw: Vec<u8>) -> Result<Picture> {
        if raw.is_empty() {
            return Err("ENODATA:no image data");
        }
        let (w, h) = (self.width, self.height);
        let cap = match self.format {
            100 => TRANSFER,
            24 | 32 if w == 0 || h == 0 => return Err("EINVAL:width and height are required"),
            24 | 32 if w > 65535 || h > 65535 || w > PIXELS / h => {
                return Err("EFBIG:image too large");
            }
            24 | 32 => w * h * (self.format as usize / 8),
            _ => return Err("EINVAL:unknown format"),
        };
        match self.compression {
            b'z' => raw = inflate::zlib(&raw, cap).map_err(|_| "EINVAL:bad zlib data")?,
            0 => {}
            _ => return Err("EINVAL:unknown compression"),
        }
        if self.format == 100 {
            const BAD: &str = "EBADPNG:not a PNG image";
            if !raw.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(BAD);
            }
            if let Some(header) = raw.get(16..24) {
                let width = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
                let height = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
                if height != 0 && width > PIXELS / height {
                    return Err("EFBIG:image too large");
                }
            }
            let img = image::read(&raw).map_err(|_| BAD)?;
            if img.pixels.len() > PIXELS {
                return Err("EFBIG:image too large");
            }
            return Ok(Picture::new(
                img.width,
                img.height,
                img.pixels.into_flattened(),
            ));
        }
        if raw.len() < cap {
            return Err("ENODATA:insufficient image data");
        }
        raw.truncate(cap);
        if self.format == 24 {
            // Expand backwards in place. The unread RGB prefix is untouched.
            raw.resize(w * h * 4, 0);
            for i in (0..w * h).rev() {
                let [r, g, b] = [raw[3 * i], raw[3 * i + 1], raw[3 * i + 2]];
                raw[4 * i..4 * i + 4].copy_from_slice(&[r, g, b, 255]);
            }
        }
        raw.shrink_to_fit();
        Ok(Picture::new(w, h, raw))
    }
}

pub(super) struct Upload {
    command: Command,
    bytes: usize,
    data: Result<Vec<u8>>,
}
impl Upload {
    fn append(&mut self, payload: &[u8]) {
        self.bytes += payload.len();
        if self.command.medium != b'd' {
            self.data = Err("EINVAL:unsupported transmission medium");
        } else if let Ok(out) = &mut self.data
            && std::str::from_utf8(payload)
                .ok()
                .and_then(|s| append64(s, out))
                .is_none()
        {
            self.data = Err("EINVAL:bad base64 data");
        }
    }
}

impl Vt {
    pub(in crate::vt) fn kitty(&mut self, body: &[u8]) {
        let Some(cell) = self.graphics_cell() else {
            return;
        };
        let Some((mut k, packet)) = body.strip_prefix(b"G").and_then(Command::parse) else {
            return;
        };
        self.pictures.flush();
        let key = if self.pictures.pending.is_some() || matches!(k.action, b't' | b'T' | b'q') {
            let mut tx = self.pictures.pending.take().unwrap_or_else(|| Upload {
                command: k,
                bytes: 0,
                data: Ok(Vec::new()),
            });
            if tx.bytes + packet.len() > TRANSFER {
                return tx.command.answer(self, 0, "EFBIG:transfer too large");
            }
            tx.append(packet);
            if k.more {
                self.pictures.pending = Some(tx);
                return;
            }
            k = tx.command;
            if k.placeholder && k.action != b'q' {
                return k.answer(self, 0, "EINVAL:unicode placeholders are not supported");
            }
            let image = match tx.data.and_then(|raw| k.decode(raw)) {
                Ok(img) => img,
                Err(why) => return k.answer(self, 0, why),
            };
            if k.action == b'q' {
                return k.answer(self, 0, "OK");
            }
            let kept = self.pictures.insert(image, k.id, k.number);
            if k.action == b't' {
                let id = self.pictures.images[&kept].id;
                return k.answer(self, id, "OK");
            }
            Some(kept)
        } else if k.action == b'p' {
            if k.id != 0 {
                self.pictures.ids.get(&k.id).copied()
            } else {
                self.pictures.by_number(k.number)
            }
        } else if k.action == b'd' {
            return self.delete_pictures(k);
        } else {
            return k.answer(self, 0, "EINVAL:unsupported action");
        };
        let Some(key) = key else {
            return k.answer(self, 0, "ENOENT:image not found");
        };
        let img = &self.pictures.images[&key];
        let id = img.id;
        let Some(region) = Region::new(img, k.source, k.offset, k.cells, cell) else {
            if id == 0 {
                self.pictures.free(key);
            }
            return k.answer(self, id, "EINVAL:empty source rectangle");
        };
        let at = self.anchor().plus(self.grid.cursor.y);
        let mut place = Place::new(key, at, self.grid.cursor.x, region, false);
        place.pid = k.pid;
        place.z = k.z;
        self.pictures.add(place);
        k.answer(self, id, "OK");
        if !k.keep_cursor {
            self.advance_picture(region, true);
        }
    }
    fn delete_pictures(&mut self, k: Command) {
        let (base, rows) = (self.anchor(), self.rows());
        let cursor = self.grid.cursor;
        let mode = k.delete.to_ascii_lowercase();
        let store = &mut self.pictures;
        let numbered = store.by_number(k.number);
        let named = |&key: &u64, img: &Picture| match mode {
            b'i' => k.id != 0 && k.id == img.id,
            b'n' => Some(key) == numbered,
            b'r' => img.id != 0 && (k.source.x..=k.source.y).contains(&(img.id as usize)),
            _ => true,
        };
        let selected = if matches!(mode, b'i' | b'n' | b'r') || k.delete.is_ascii_uppercase() {
            store
                .images
                .iter()
                .filter(|&(key, img)| named(key, img))
                .map(|(&key, _)| key)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        store.retain(|p| {
            let x = |col: usize| {
                p.anchor.alt == base.alt && (p.col..p.col + p.region.cols).contains(&col)
            };
            let y = |row: i64| {
                p.anchor.alt == base.alt && (p.anchor.line..p.bottom()).contains(&(base.line + row))
            };
            let col = k.source.x.wrapping_sub(1);
            let row = k.source.y as i64 - 1;
            let hit = match mode {
                b'a' => p.intersects(base, rows),
                b'i' | b'n' => selected.contains(&p.image) && (k.pid == 0 || k.pid == p.pid),
                b'r' => selected.contains(&p.image),
                b'c' => x(cursor.x) && y(cursor.y as i64),
                b'p' | b'q' => x(col) && y(row) && (mode == b'p' || p.z == k.z),
                b'x' => x(col),
                b'y' => y(row),
                b'z' => p.z == k.z,
                _ => false,
            };
            !hit
        });
        if k.delete.is_ascii_uppercase() {
            let in_use = store
                .places
                .iter()
                .map(|p| p.image)
                .collect::<BTreeSet<_>>();
            for &key in selected.difference(&in_use) {
                store.free(key);
            }
        }
    }
}
