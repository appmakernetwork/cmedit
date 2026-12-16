//! Huffman JPEG reader. Component planes are allocated only after their
//! combined, MCU-padded size has passed a separate limit. Cap the total work
//! of repeated scans as well as the input size and output dimensions.
mod encode;
mod entropy;
mod pipeline;
mod plane;
mod recovery;
mod reduced;
pub(crate) use recovery::view;
mod restart;
mod tables;
pub(super) use encode::write;
#[cfg(test)]
pub(crate) use encode::{DEFAULT_QUALITY, write_quality};
mod transform;
use super::{Image, MAX_FILE, Result, area};
use entropy::{Band, Bits, Huff};
use transform::Output;

const ZZ: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (p, rest) = data.split_at_checked(n).ok_or("Truncated JPEG")?;
    *data = rest;
    Ok(p)
}
fn word(data: &[u8]) -> usize {
    u16::from_be_bytes([data[0], data[1]]) as usize
}
fn orientation(exif: &[u8]) -> Option<u8> {
    let t = exif.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16at = |d: &[u8]| {
        if le {
            u16::from_le_bytes([d[0], d[1]]) as usize
        } else {
            word(d)
        }
    };
    let n = t.get(4..8)?.try_into().ok()?;
    let offset = if le {
        u32::from_le_bytes(n)
    } else {
        u32::from_be_bytes(n)
    };
    if offset < 8 {
        return None;
    }
    let d = t.get(offset as usize..)?;
    for entry in d.get(2..)?.as_chunks::<12>().0.iter().take(u16at(d)) {
        if u16at(entry) == 274 {
            let count: [u8; 4] = entry[4..8].try_into().unwrap();
            let n = if le {
                u32::from_le_bytes(count)
            } else {
                u32::from_be_bytes(count)
            };
            if u16at(&entry[2..]) != 3 || n != 1 {
                return None;
            }
            return u8::try_from(u16at(&entry[8..]))
                .ok()
                .filter(|v| (1..=8).contains(v));
        }
    }
    None
}
#[derive(Clone)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    cols: usize,
    rows: usize,
    width: usize,
    height: usize,
    selector: usize,
    quant: Option<[u16; 64]>,
    blocks: Vec<[i16; 64]>,
    plane: plane::Plane,
    progression: [u8; 64],
}
#[derive(Clone, Copy)]
enum Target<'a> {
    Display(&'a (dyn Fn() -> bool + Sync)),
    Recover(&'a (dyn Fn() -> bool + Sync)),
    Stored(&'a dyn Fn() -> bool),
    Samples(&'a dyn Fn() -> bool),
}
impl Target<'_> {
    fn stop(&self) -> &dyn Fn() -> bool {
        match self {
            Self::Display(f) | Self::Recover(f) => *f,
            Self::Stored(f) | Self::Samples(f) => *f,
        }
    }
}
#[derive(Clone, Copy)]
struct Scan<'a> {
    recover: bool,
    order: &'a [(usize, &'a Huff, &'a Huff)],
    band: Band,
    cols: usize,
    rows: usize,
    restart: usize,
}
struct Frame {
    width: usize,
    height: usize,
    h: usize,
    v: usize,
    parts: Vec<Component>,
    progressive: bool,
    work: usize,
    den: usize,
    streamed: Option<Image>,
}
#[derive(Clone, Copy)]
struct Metadata {
    jfif: bool,
    adobe: Option<u8>,
    orientation: u8,
}
#[derive(Default)]
struct Tables {
    q: [Option<[u16; 64]>; 4],
    dc: [Huff; 4],
    ac: [Huff; 4],
    restart: usize,
}
impl Frame {
    fn new(data: &[u8], progressive: bool, den: usize, raw: bool) -> Result<Self> {
        if data.first().is_some_and(|&precision| precision != 8) {
            return Err("Unsupported JPEG sample precision");
        }
        if data.len() < 6 || !matches!(data[5], 1 | 3 | 4) || data.len() != 6 + 3 * data[5] as usize
        {
            return Err("Unsupported JPEG frame");
        }
        let (width, height) = (word(&data[3..]), word(&data[1..]));
        if raw {
            area(width, height)?;
        }
        if width == 0
            || height == 0
            || width > 40000
            || height > 40000
            || width > 160_000_000 / height
            || !fits(width, height, den)
            || progressive && width > 40_000_000 / height
        {
            return Err("JPEG exceeds dimension or pixel limit");
        }
        let mut parts: Vec<Component> = vec![];
        let (mut h, mut v) = (1, 1);
        for c in data[6..].as_chunks::<3>().0.iter() {
            let (x, y) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
            if !(1..=4).contains(&x) || !(1..=4).contains(&y) || c[2] > 3 {
                return Err("Invalid JPEG component");
            }
            h = h.max(x);
            v = v.max(y);
            parts.push(Component {
                id: c[0],
                h: x,
                v: y,
                cols: 0,
                rows: 0,
                width: 0,
                height: 0,
                selector: c[2] as usize,
                quant: None,
                blocks: vec![],
                plane: Default::default(),
                progression: [255; 64],
            });
        }
        for c in &mut parts {
            c.width = (width * c.h).div_ceil(h);
            c.height = (height * c.v).div_ceil(v);
            c.cols = width.div_ceil(8 * h) * c.h;
            c.rows = height.div_ceil(8 * v) * c.v;
        }
        Ok(Self {
            width,
            height,
            h,
            v,
            parts,
            progressive,
            work: 0,
            den,
            streamed: None,
        })
    }
    fn scan(
        &mut self,
        header: &[u8],
        tables: &Tables,
        data: &mut &[u8],
        meta: Metadata,
        target: Target<'_>,
    ) -> Result<()> {
        let stop = target.stop();
        let recover = matches!(target, Target::Recover(_));
        if header.len() < 6
            || header[0] == 0
            || (!recover && header[0] > 4)
            || header.len() != 4 + header[0] as usize * 2
        {
            return Err("Invalid JPEG scan header");
        }
        let declared = header[0] as usize;
        let n = declared.min(4);
        let p = &header[1 + 2 * declared..];
        // A repeated selector list may be longer than the frame. Ignore
        // only redundant repeats and never expand more than four planes.
        let selectors = header[1..1 + 2 * declared].as_chunks::<2>().0;
        if selectors[n..]
            .iter()
            .any(|pair| !selectors[..n].contains(pair))
        {
            return Err("Invalid JPEG scan header");
        }
        let empty = matches!(*data, [0xff, 0xda | 0xd9, ..]);
        if empty && !recover {
            return Err("Unexpected JPEG marker in scan");
        }
        let band = Band {
            first: p[0] as usize,
            last: p[1] as usize,
            high: p[2] >> 4,
            low: p[2] & 15,
        };
        if band.first > band.last
            || band.last > 63
            || band.low > 13
            || (band.high != 0 && band.high != band.low + 1)
            || (self.progressive
                && ((band.first == 0 && band.last != 0) || (band.first != 0 && n > 1)))
            || (!self.progressive && p != [0, 63, 0])
        {
            return Err("Invalid JPEG spectral selection");
        }
        let mut scan = Vec::with_capacity(n);
        // Several cameras write identical component IDs in the SOF and
        // SOS. Match each selector to the first unused component of that ID.
        let mut taken = [false; 4];
        for info in &selectors[..n] {
            let id = self
                .parts
                .iter()
                .enumerate()
                .position(|(i, c)| !taken[i] && c.id == info[0])
                .ok_or("Unknown JPEG component")?;
            taken[id] = true;
            let (dc, ac) = ((info[1] >> 4) as usize, (info[1] & 15) as usize);
            if dc > 3 || ac > 3 {
                return Err("Invalid JPEG Huffman selector");
            }
            let c = &mut self.parts[id];
            let dc_table = &tables.dc[dc];
            let ac_table = &tables.ac[ac];
            // Only a one-symbol table has an unambiguous symbol in
            // missing data. Keep ambiguous, absent and restart-coded
            // scans on the strict path.
            if recover
                && (tables.restart != 0
                    || band.first == 0 && !dc_table.single()
                    || band.last > 0 && !ac_table.single())
            {
                return Err("Invalid JPEG Huffman code");
            }
            let no_op = empty
                && self.progressive
                && band.first > 0
                && band.high == 0
                && ac_table.zero_only();
            for level in &mut c.progression[band.first..=band.last] {
                if *level != if band.high == 0 { 255 } else { band.high } {
                    if no_op && *level == band.low {
                        continue;
                    }
                    return Err("Overlapping JPEG scan");
                }
                *level = band.low;
            }
            if c.quant.is_none() {
                c.quant = Some(tables.q[c.selector].ok_or("Missing JPEG quantizer")?)
            }
            scan.push((id, &tables.dc[dc], &tables.ac[ac]));
        }
        let (cols, rows) = if n > 1 {
            (
                self.width.div_ceil(8 * self.h),
                self.height.div_ceil(8 * self.v),
            )
        } else {
            let c = &self.parts[scan[0].0];
            (c.width.div_ceil(8), c.height.div_ceil(8))
        };
        let blocks: usize = scan
            .iter()
            .map(|(i, _, _)| {
                if n > 1 {
                    self.parts[*i].h * self.parts[*i].v
                } else {
                    1
                }
            })
            .sum();
        self.work += blocks * cols * rows * (band.last - band.first + 1);
        if self.work > 320_000_000 {
            return Err("JPEG scan work limit exceeded");
        }
        // Single-scan sequential images need no image-sized coefficient
        // allocation. Decode, IDCT and retire one MCU row at a time.
        let info = Scan {
            recover,
            order: &scan,
            band,
            cols,
            rows,
            restart: tables.restart,
        };
        let output = if !matches!(target, Target::Samples(_))
            && !self.progressive
            && n == self.parts.len()
        {
            if self.den == 8
                && let Target::Display(check) = target
                && let Some(image) = restart::decode(self, meta, info, data, check)?
            {
                self.streamed = Some(image);
                return Ok(());
            }
            if !recover
                && let Some(image) =
                    pipeline::stream(self, meta, &scan, tables.restart, data, stop)?
            {
                self.streamed = Some(image);
                return Ok(());
            }
            self.prepare(true)?;
            Some(Output::new(self, meta))
        } else {
            let total: usize = self.parts.iter().map(|c| c.cols * c.rows).sum();
            if total > 1024 * 1024 || self.width * self.height > 40_000_000 {
                return Err("JPEG exceeds coefficient limit");
            }
            for &(id, _, _) in &scan {
                let c = &mut self.parts[id];
                if c.blocks.is_empty() {
                    c.blocks = vec![[0; 64]; c.cols * c.rows];
                }
            }
            None
        };
        self.decode_units(info, 0, data, output, stop)
    }
    fn decode_units(
        &mut self,
        info: Scan<'_>,
        first: usize,
        data: &mut &[u8],
        mut output: Option<Output>,
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Scan {
            recover,
            order,
            band,
            cols,
            rows,
            restart,
        } = info;
        let n = order.len();
        let row_step = if n > 1 { self.v } else { 1 } * (8 / self.den);
        let mut pred = [0; 4];
        let mut eob = 0;
        let mut bits = Bits::new(data);
        bits.recover = recover;
        for i in 0..cols * rows {
            if i % 512 == 0 && stop() {
                return Err("Image decoding cancelled");
            }
            if restart != 0 && i > 0 && i % restart == 0 {
                bits.restart((first + i) / restart - 1)?;
                pred = [0; 4];
                eob = 0;
            }
            for &(id, dc, ac) in order {
                let c = &mut self.parts[id];
                let (nx, ny) = if n > 1 { (c.h, c.v) } else { (1, 1) };
                let base = i / cols * ny * c.cols + (i % cols) * nx;
                for dy in 0..ny {
                    for dx in 0..nx {
                        let index = base + dy * c.cols + dx;
                        if output.is_some() {
                            let mut block = [0; 64];
                            band.block(&mut bits, &mut block, &mut pred[id], &mut eob, dc, ac)?;
                            c.store(index, &block)?;
                        } else {
                            band.block(
                                &mut bits,
                                &mut c.blocks[index],
                                &mut pred[id],
                                &mut eob,
                                dc,
                                ac,
                            )?;
                        }
                    }
                }
            }
            if let Some(out) = &mut output
                && (i + 1) % cols == 0
            {
                let row = i / cols;
                if row != 0 {
                    out.draw(self, (row - 1) * row_step, row * row_step);
                }
                if row + 1 == rows {
                    out.draw(self, row * row_step, (row + 1) * row_step);
                }
            }
        }
        self.streamed = output.map(|out| out.image);
        *data = bits.finish()?;
        Ok(())
    }
}
fn fits(w: usize, h: usize, den: usize) -> bool {
    let (w, h) = (w.div_ceil(den), h.div_ceil(den));
    w != 0 && h != 0 && w <= 20000 && h <= 20000 && w <= 40_000_000 / h
}

mod exif;
pub(crate) use exif::preview as camera_preview;
pub use exif::{dimensions, orientation_hint};

pub fn fit_scale((w, h): (usize, usize)) -> usize {
    [1, 2, 4, 8]
        .into_iter()
        .find(|&d| fits(w, h, d))
        .unwrap_or(1)
}
pub(super) fn read(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
    let den = dimensions(bytes).map_or(1, fit_scale);
    scaled(bytes, den, stop)
}

pub fn scaled(bytes: &[u8], den: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
    if !matches!(den, 1 | 2 | 4 | 8) {
        return Err("Unsupported JPEG scale");
    }
    #[cfg(test)]
    super::original_bands::DECODED.with_borrow_mut(|seen| {
        if let Some(seen) = seen {
            seen.push(bytes.to_vec());
        }
    });
    let (frame, meta) = parse_as(bytes, den, Target::Display(stop))?;
    transform::display(frame, meta, stop)
}
/// Word drawings carry their own transforms and need the file as stored.
pub fn stored(bytes: &[u8], den: usize, stop: &dyn Fn() -> bool) -> Result<Image> {
    if !matches!(den, 1 | 2 | 4 | 8) {
        return Err("Unsupported JPEG scale");
    }
    let (frame, meta) = parse_as(bytes, den, Target::Stored(stop))?;
    transform::pixels(frame, meta, stop)
}
pub fn samples(bytes: &[u8], convert: Option<bool>) -> Result<(usize, usize, usize, Vec<u8>)> {
    document_samples(bytes, convert, &|| false)
}
pub(crate) fn document_samples(
    bytes: &[u8],
    convert: Option<bool>,
    stop: &dyn Fn() -> bool,
) -> Result<(usize, usize, usize, Vec<u8>)> {
    let (frame, meta) = parse_as(bytes, 1, Target::Samples(stop))?;
    transform::samples(frame, meta.jfif, meta.adobe, convert, stop)
}
#[cfg(test)]
pub(crate) fn metadata(bytes: &[u8]) -> Result<(usize, usize, u8)> {
    let (frame, meta) = parse_as(bytes, 1, Target::Display(&|| false))?;
    Ok((frame.width, frame.height, meta.orientation))
}

fn parse_as(bytes: &[u8], den: usize, target: Target<'_>) -> Result<(Frame, Metadata)> {
    let stop = target.stop();
    let raw = matches!(target, Target::Samples(_));
    let recover = matches!(target, Target::Recover(_));
    let upright = matches!(target, Target::Display(_) | Target::Recover(_));
    if bytes.len() > MAX_FILE {
        return Err("Image exceeds 64 MiB");
    }
    let mut data = bytes
        .strip_prefix(&[255, 216])
        .ok_or("Invalid JPEG signature")?;
    let mut frame: Option<Frame> = None;
    let mut tables = Tables::default();
    let mut meta = Metadata {
        jfif: false,
        adobe: None,
        orientation: 1,
    };
    let mut scans = 0;
    let mut have_exif = false;
    for _ in 0..100_000 {
        if stop() {
            return Err("Image decoding cancelled");
        }
        if take(&mut data, 1)?[0] != 255 {
            return Err("Missing JPEG marker");
        }
        while data.first() == Some(&255) {
            data = &data[1..]
        }
        let marker = take(&mut data, 1)?[0];
        if marker == 0xd9 {
            let frame = frame.ok_or("Empty JPEG")?;
            if frame.parts.iter().any(|p| p.progression[0] == 255) {
                return Err("Incomplete JPEG frame");
            }
            return Ok((frame, meta));
        }
        let len = word(take(&mut data, 2)?)
            .checked_sub(2)
            .ok_or("Invalid JPEG segment length")?;
        let mut body = take(&mut data, len)?;
        match marker {
            0xc0..=0xc2 if frame.is_none() => {
                let parsed = Frame::new(body, marker == 0xc2, den, raw)?;
                if recover {
                    recovery::preflight(&parsed, data, stop)?;
                }
                frame = Some(parsed);
            }
            0xc4 => {
                while !body.is_empty() {
                    let t = take(&mut body, 1)?[0];
                    let id = (t & 15) as usize;
                    if id > 3 || t > 19 {
                        return Err("Bad JPEG Huffman table index");
                    }
                    let h = Huff::parse(&mut body)?;
                    if t & 16 != 0 {
                        tables.ac[id] = h
                    } else {
                        tables.dc[id] = h
                    }
                }
            }
            0xdb => {
                while !body.is_empty() {
                    let t = take(&mut body, 1)?[0];
                    if t & 15 > 3 || t > 19 {
                        return Err("Bad JPEG quantization table index");
                    }
                    let mut q = [0; 64];
                    for i in ZZ {
                        q[i] = if t & 16 == 0 {
                            take(&mut body, 1)?[0] as u16
                        } else {
                            word(take(&mut body, 2)?) as u16
                        };
                        if q[i] == 0 {
                            return Err("Zero JPEG quantizer");
                        }
                    }
                    tables.q[(t & 15) as usize] = Some(q);
                }
            }
            0xdd if len == 2 => tables.restart = word(body),
            0xda => {
                scans += 1;
                if scans > if recover { recovery::SCANS } else { 128 } {
                    return Err("Too many JPEG scans");
                }
                frame
                    .as_mut()
                    .ok_or("JPEG scan before frame")?
                    .scan(body, &tables, &mut data, meta, target)?;
            }
            0xe0 if body.starts_with(b"JFIF\0") => meta.jfif = true,
            0xe1 if upright && !have_exif && scans == 0 && body.starts_with(b"Exif\0\0") => {
                have_exif = true;
                meta.orientation = orientation(body).unwrap_or(1);
            }
            0xee if len >= 12 && body.starts_with(b"Adobe") => meta.adobe = Some(body[11]),
            0xe0..=0xef | 0xfe => (),
            _ => return Err("Unsupported JPEG marker"),
        }
    }
    Err("Too many JPEG markers")
}

#[cfg(test)]
#[path = "../../../../tests/original/pdf_jpeg.rs"]
pub(crate) mod original_pdf_jpeg;
