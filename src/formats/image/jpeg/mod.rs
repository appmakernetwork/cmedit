//! Huffman JPEG reader. Component planes are allocated only after their
//! combined, MCU-padded size has passed a separate limit. Cap the total work
//! of repeated scans as well as the input size and output dimensions.
mod encode;
mod entropy;
mod tables;
pub(super) use encode::write;
mod transform;
use super::{Image, Result, area};
use entropy::{Band, Bits, Huff};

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
    let d = t.get(offset as usize..)?;
    for entry in d.get(2..)?.as_chunks::<12>().0.iter().take(u16at(d)) {
        if u16at(entry) == 274 && u16at(&entry[2..]) == 3 {
            return u8::try_from(u16at(&entry[8..]))
                .ok()
                .filter(|v| (1..=8).contains(v));
        }
    }
    None
}
struct Component {
    id: u8,
    h: usize,
    v: usize,
    cols: usize,
    width: usize,
    height: usize,
    selector: usize,
    quant: Option<[u16; 64]>,
    blocks: Vec<[i16; 64]>,
    samples: Vec<u8>,
    progression: [u8; 64],
}
struct Frame {
    width: usize,
    height: usize,
    h: usize,
    v: usize,
    parts: Vec<Component>,
    progressive: bool,
    work: usize,
}
#[derive(Default)]
struct Tables {
    q: [Option<[u16; 64]>; 4],
    dc: [Huff; 4],
    ac: [Huff; 4],
    restart: usize,
}
impl Frame {
    fn new(data: &[u8], progressive: bool) -> Result<Self> {
        if data.len() < 6
            || data[0] != 8
            || !matches!(data[5], 1 | 3 | 4)
            || data.len() != 6 + 3 * data[5] as usize
        {
            return Err("Unsupported JPEG frame");
        }
        let (width, height) = (word(&data[3..]), word(&data[1..]));
        area(width, height)?;
        let mut parts: Vec<Component> = vec![];
        let (mut h, mut v) = (1, 1);
        for c in data[6..].as_chunks::<3>().0.iter() {
            let (x, y) = ((c[1] >> 4) as usize, (c[1] & 15) as usize);
            if !(1..=4).contains(&x)
                || !(1..=4).contains(&y)
                || c[2] > 3
                || parts.iter().any(|p| p.id == c[0])
            {
                return Err("Invalid JPEG component");
            }
            h = h.max(x);
            v = v.max(y);
            parts.push(Component {
                id: c[0],
                h: x,
                v: y,
                cols: 0,
                width: 0,
                height: 0,
                selector: c[2] as usize,
                quant: None,
                blocks: vec![],
                samples: vec![],
                progression: [255; 64],
            });
        }
        let mut total = 0;
        for c in &mut parts {
            c.width = (width * c.h).div_ceil(h);
            c.height = (height * c.v).div_ceil(v);
            c.cols = width.div_ceil(8 * h) * c.h;
            let rows = height.div_ceil(8 * v) * c.v;
            let n = c.cols * rows;
            total += n;
            if total > 1024 * 1024 {
                return Err("JPEG exceeds coefficient limit");
            }
            c.blocks = vec![[0; 64]; n]
        }
        Ok(Self {
            width,
            height,
            h,
            v,
            parts,
            progressive,
            work: 0,
        })
    }
    fn scan(&mut self, header: &[u8], tables: &Tables, data: &mut &[u8]) -> Result<()> {
        if header.len() < 6
            || !(1..=4).contains(&header[0])
            || header.len() != 4 + header[0] as usize * 2
        {
            return Err("Invalid JPEG scan header");
        }
        let n = header[0] as usize;
        let p = &header[1 + 2 * n..];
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
        for info in header[1..1 + 2 * n].as_chunks::<2>().0.iter() {
            let id = self
                .parts
                .iter()
                .position(|c| c.id == info[0])
                .ok_or("Unknown JPEG component")?;
            let (dc, ac) = ((info[1] >> 4) as usize, (info[1] & 15) as usize);
            if dc > 3 || ac > 3 {
                return Err("Invalid JPEG Huffman selector");
            }
            let c = &mut self.parts[id];
            for level in &mut c.progression[band.first..=band.last] {
                if *level != if band.high == 0 { 255 } else { band.high } {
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
        let mut pred = [0; 4];
        let mut eob = 0;
        let mut bits = Bits::new(data);
        for i in 0..cols * rows {
            if tables.restart != 0 && i > 0 && i % tables.restart == 0 {
                bits.restart(i / tables.restart - 1)?;
                pred = [0; 4];
                eob = 0;
            }
            for &(id, dc, ac) in &scan {
                let c = &mut self.parts[id];
                let (nx, ny) = if n > 1 { (c.h, c.v) } else { (1, 1) };
                let base = i / cols * ny * c.cols + (i % cols) * nx;
                for dy in 0..ny {
                    for dx in 0..nx {
                        let block = &mut c.blocks[base + dy * c.cols + dx];
                        band.block(&mut bits, block, &mut pred[id], &mut eob, dc, ac)?;
                    }
                }
            }
        }
        *data = bits.data;
        Ok(())
    }
}
pub fn read(bytes: &[u8]) -> Result<Image> {
    let (frame, jfif, adobe, rot) = parse(bytes)?;
    transform::pixels(frame, jfif, adobe, rot)
}
pub(crate) fn samples(
    bytes: &[u8],
    convert: Option<bool>,
) -> Result<(usize, usize, usize, Vec<u8>)> {
    let (frame, jfif, adobe, _) = parse(bytes)?;
    transform::samples(frame, jfif, adobe, convert)
}
fn parse(bytes: &[u8]) -> Result<(Frame, bool, Option<u8>, u8)> {
    let mut data = bytes
        .strip_prefix(&[255, 216])
        .ok_or("Invalid JPEG signature")?;
    let mut frame: Option<Frame> = None;
    let mut tables = Tables::default();
    let (mut jfif, mut adobe, mut rot) = (false, None, 1);
    let mut scans = 0;
    for _ in 0..100_000 {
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
            return Ok((frame, jfif, adobe, rot));
        }
        let len = word(take(&mut data, 2)?)
            .checked_sub(2)
            .ok_or("Invalid JPEG segment length")?;
        let mut body = take(&mut data, len)?;
        match marker {
            0xc0..=0xc2 if frame.is_none() => frame = Some(Frame::new(body, marker == 0xc2)?),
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
                if scans > 128 {
                    return Err("Too many JPEG scans");
                }
                frame
                    .as_mut()
                    .ok_or("JPEG scan before frame")?
                    .scan(body, &tables, &mut data)?;
            }
            0xe0 if body.starts_with(b"JFIF\0") => jfif = true,
            0xe1 => rot = orientation(body).unwrap_or(rot),
            0xee if len >= 12 && body.starts_with(b"Adobe") => adobe = Some(body[11]),
            0xe0..=0xef | 0xfe => (),
            _ => return Err("Unsupported JPEG marker"),
        }
    }
    Err("Too many JPEG markers")
}
