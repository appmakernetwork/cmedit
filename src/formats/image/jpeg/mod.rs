//! Huffman JPEG reader. Component planes are allocated only after their
//! combined, MCU-padded size has passed a separate limit. Cap the total work
//! of repeated scans as well as the input size and output dimensions.
mod bands;
mod blocks;
mod encode;
mod entropy;
mod pipeline;
mod plane;
mod recovery;
mod reduced;
pub(crate) use recovery::view;
mod scans;
mod split;
mod tables;
pub(super) use encode::write;
#[cfg(test)]
pub(crate) use encode::{DEFAULT_QUALITY, write_quality};
mod transform;
use super::{Image, MAX_FILE, Result, area, parallel};
use bands::{Raster, Stop, check};
use entropy::Lengths;
use entropy::{Band, Bits, Huff};
use scans::Pending;
use std::sync::Arc;
use transform::Painter;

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
    plane: plane::Plane,
    progression: [u8; 64],
}
#[derive(Clone, Copy)]
enum Target<'a> {
    Display(&'a (dyn Fn() -> bool + Sync)),
    Recover(&'a (dyn Fn() -> bool + Sync)),
    Stored(&'a dyn Fn() -> bool),
    /// Component samples for a document, with its conversion default.
    Samples(&'a dyn Fn() -> bool, Option<bool>),
    /// The same after all markers have been seen.
    Late(&'a dyn Fn() -> bool, Option<bool>),
}
impl Target<'_> {
    fn stop(&self) -> &dyn Fn() -> bool {
        match self {
            Self::Display(f) | Self::Recover(f) => *f,
            Self::Stored(f) | Self::Samples(f, _) | Self::Late(f, _) => *f,
        }
    }
    fn convert(&self) -> Option<bool> {
        match self {
            Self::Samples(_, convert) | Self::Late(_, convert) => *convert,
            _ => None,
        }
    }
    fn polls(&self) -> Stop<'_> {
        Stop {
            here: self.stop(),
            shared: match self {
                Self::Display(f) | Self::Recover(f) => Some(*f),
                _ => None,
            },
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
    store: blocks::Store,
    /// The output already holds the pixels of a complete single scan.
    streamed: bool,
}
/// What the markers read so far have produced.
struct Sink<'a> {
    output: Output,
    /// Whether to collect scans and read them together at the end, and
    /// whether that has happened.
    defer: bool,
    deferred: bool,
    pending: Vec<Pending<'a>>,
}
/// The destination of a decode. A single scan fills it as it is read.
enum Output {
    Image(Option<Image>),
    Samples(Option<(bool, Vec<u8>)>),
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
    dc: [Arc<Huff>; 4],
    ac: [Arc<Huff>; 4],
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
                plane: Default::default(),
                progression: [255; 64],
            });
        }
        // The factors of a lone component describe nothing: its blocks are
        // never interleaved. Without them no padding blocks are needed.
        if let [c] = &mut parts[..] {
            (c.h, c.v, h, v) = (1, 1, 1, 1);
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
            store: Default::default(),
            streamed: false,
        })
    }
    fn scan<'d>(
        &mut self,
        header: &[u8],
        tables: &Tables,
        data: &mut &'d [u8],
        meta: Metadata,
        target: Target<'_>,
        sink: &mut Sink<'d>,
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
            scan.push((id, dc_table, ac_table));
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
        let order: Vec<_> = scan
            .iter()
            .map(|&(id, dc, ac)| (id, &**dc, &**ac))
            .collect();
        let info = Scan {
            recover,
            order: &order,
            band,
            cols,
            rows,
            restart: tables.restart,
        };
        let total: usize = self.parts.iter().map(|c| c.cols * c.rows).sum();
        let coefficients = total <= 1024 * 1024 && self.width * self.height <= 40_000_000;
        // Document samples keep the limit of a whole coefficient array.
        if !self.progressive
            && n == self.parts.len()
            && !matches!(target, Target::Late(..))
            && (coefficients || !matches!(target, Target::Samples(..)))
        {
            self.streamed = true;
            let fill = Sequential {
                info,
                data,
                stop: target.polls(),
            };
            return sink.output.fill(self, meta, target.convert(), fill);
        }
        if !coefficients {
            return Err("JPEG exceeds coefficient limit");
        }
        self.store
            .allocate(&self.parts, self.height.div_ceil(8 * self.v));
        if sink.defer {
            sink.deferred = true;
            let units = cols * rows;
            let (end, _) = split::boundaries(data, tables.restart, units, &[], stop)?
                .ok_or("Truncated JPEG")?;
            sink.pending.push(Pending {
                order: scan
                    .iter()
                    .map(|&(id, dc, ac)| (id, dc.clone(), ac.clone()))
                    .collect(),
                band,
                cols,
                rows,
                restart: tables.restart,
                data: &data[..end],
            });
            *data = &data[end..];
            return Ok(());
        }
        scans::read(self, info, data, stop)
    }
    /// Decode, transform and retire one MCU row at a time. Sequential images
    /// with a single scan need no image-sized coefficient storage.
    fn stream<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
        &self,
        info: Scan<'_>,
        data: &mut &[u8],
        mut raster: Raster<'_, T>,
        stop: Stop<'_>,
        line: impl Fn() -> L + Sync,
    ) -> Result<()> {
        if let Some(plan) = split::plan(self, info, data, stop)?
            && let Some(length) = plan.paint(raster.again(), stop, &line)?
        {
            *data = &data[length..];
            return Ok(());
        }
        if !info.recover && pipeline::stream(self, info, data, raster.again(), stop.here, &line)? {
            return Ok(());
        }
        let mut local = self.ring()?;
        let mut bits = Bits::new(data);
        bits.recover = info.recover;
        let mut pred = [0; 4];
        let mut eob = 0;
        let lengths: Option<Vec<_>> = (self.den == 8 && info.cols * info.rows >= 4096)
            .then(|| info.order.iter().map(|o| Lengths::new(o.2)).collect());
        let load = |frame: &mut Frame, row: usize, _: bool| {
            for col in 0..info.cols {
                info.begin(
                    row * info.cols + col,
                    &mut bits,
                    &mut pred,
                    &mut eob,
                    stop.here,
                )?;
                for (i, &(id, dc, ac)) in info.order.iter().enumerate() {
                    let c = &mut frame.parts[id];
                    let (nx, ny) = info.units(c);
                    let lengths = lengths.as_ref().map(|l| &l[i]);
                    for dy in 0..ny {
                        for dx in 0..nx {
                            let index = (row * ny + dy) * c.cols + col * nx + dx;
                            c.decode(index, &mut bits, &mut pred[id], &mut eob, dc, ac, lengths)?;
                        }
                    }
                }
            }
            Ok(())
        };
        let orientation = raster.orientation;
        let step = self.v * (8 / self.den);
        // A single band covers the image.
        let mut bands = raster.bands(info.rows, info.rows, step);
        let band = bands.next().ok_or("Empty JPEG")?;
        band.paint(&mut local, orientation, info.rows, load, line())?;
        *data = bits.finish()?;
        Ok(())
    }
}
impl Scan<'_> {
    /// Poll and read a restart marker, if one is due, before an MCU.
    #[inline(always)]
    fn begin(
        &self,
        unit: usize,
        bits: &mut Bits,
        pred: &mut [i32; 4],
        eob: &mut usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        if unit.is_multiple_of(512) {
            check(stop)?;
        }
        if self.restart != 0 && unit > 0 && unit.is_multiple_of(self.restart) {
            bits.restart(unit / self.restart - 1)?;
            *pred = [0; 4];
            *eob = 0;
        }
        Ok(())
    }
    /// Blocks of a component in one MCU of this scan.
    fn units(&self, c: &Component) -> (usize, usize) {
        if self.order.len() > 1 {
            (c.h, c.v)
        } else {
            (1, 1)
        }
    }
}
/// A producer of a whole raster, for either kind of element.
trait Fill {
    fn run<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
        self,
        frame: &Frame,
        raster: Raster<'_, T>,
        line: impl Fn() -> L + Sync,
    ) -> Result<()>;
}
struct Sequential<'s, 'd, 'a> {
    info: Scan<'s>,
    data: &'d mut &'a [u8],
    stop: Stop<'s>,
}
impl Fill for Sequential<'_, '_, '_> {
    fn run<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
        self,
        frame: &Frame,
        raster: Raster<'_, T>,
        line: impl Fn() -> L + Sync,
    ) -> Result<()> {
        frame.stream(self.info, self.data, raster, self.stop, line)
    }
}
impl Output {
    fn fill(
        &mut self,
        frame: &Frame,
        meta: Metadata,
        convert: Option<bool>,
        source: impl Fill,
    ) -> Result<()> {
        // Frame::new checked both sizes against their output budgets.
        match self {
            Self::Image(slot) => {
                let mut image = transform::canvas(frame, meta)?;
                source.run(frame, transform::raster(frame, meta, &mut image), || {
                    let mut painter = Painter::new(frame, meta);
                    move |frame: &Frame, y, dst: &mut [_]| painter.line(frame, y, dst)
                })?;
                *slot = Some(image);
            }
            Self::Samples(slot) => {
                let width = frame.width * frame.parts.len();
                let transform = transform::converted(frame, meta, convert);
                let mut samples = vec![0; width * frame.height];
                let raster = Raster {
                    pixels: &mut samples[..],
                    width,
                    height: frame.height,
                    orientation: 1,
                };
                source.run(frame, raster, || transform::packed(frame, transform))?;
                *slot = Some((transform, samples));
            }
        }
        Ok(())
    }
}
fn large(frame: &Frame) -> bool {
    #[cfg(test)]
    if parallel::OVERRIDE.get().is_some() {
        return true;
    }
    frame.width * frame.height >= 256 * 1024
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
    render(bytes, den, Target::Display(stop))
}
/// Word drawings carry their own transforms and need the file as stored.
pub fn stored(bytes: &[u8], den: usize, stop: &dyn Fn() -> bool) -> Result<Image> {
    if !matches!(den, 1 | 2 | 4 | 8) {
        return Err("Unsupported JPEG scale");
    }
    render(bytes, den, Target::Stored(stop))
}
fn render(bytes: &[u8], den: usize, target: Target<'_>) -> Result<Image> {
    match parse_as(bytes, den, target)?.2 {
        Output::Image(Some(image)) => Ok(image),
        _ => Err("Empty JPEG"),
    }
}
pub fn samples(bytes: &[u8], convert: Option<bool>) -> Result<(usize, usize, usize, Vec<u8>)> {
    document_samples(bytes, convert, &|| false)
}
pub(crate) fn document_samples(
    bytes: &[u8],
    convert: Option<bool>,
    stop: &dyn Fn() -> bool,
) -> Result<(usize, usize, usize, Vec<u8>)> {
    let (frame, meta, mut output) = parse_as(bytes, 1, Target::Samples(stop, convert))?;
    let transform = transform::converted(&frame, meta, convert);
    let size = (frame.width, frame.height, frame.parts.len());
    // A marker after the scan can still change the conversion. Such files
    // are rare enough to read again with all markers known.
    if frame.streamed && !matches!(output, Output::Samples(Some((seen, _))) if seen == transform) {
        drop((frame, output));
        output = parse_as(bytes, 1, Target::Late(stop, convert))?.2;
    }
    match output {
        Output::Samples(Some((_, samples))) => Ok((size.0, size.1, size.2, samples)),
        _ => Err("Empty JPEG"),
    }
}
#[cfg(test)]
pub(crate) fn metadata(bytes: &[u8]) -> Result<(usize, usize, u8)> {
    let (frame, meta, _) = parse_as(bytes, 1, Target::Display(&|| false))?;
    Ok((frame.width, frame.height, meta.orientation))
}

/// Read every marker and scan, and leave the finished pixels in the output.
fn parse_as(bytes: &[u8], den: usize, target: Target<'_>) -> Result<(Frame, Metadata, Output)> {
    if !matches!(target, Target::Recover(_)) {
        let mut sink = Sink::new(target, true);
        match parse(bytes, den, target, &mut sink) {
            // Scans read out of order find errors out of order. Start
            // again, so that damaged files take the same path everywhere.
            Err(reason) if reason != bands::CANCELLED && sink.deferred => (),
            result => return result.map(|(frame, meta)| (frame, meta, sink.output)),
        }
    }
    let mut sink = Sink::new(target, false);
    let (frame, meta) = parse(bytes, den, target, &mut sink)?;
    Ok((frame, meta, sink.output))
}
impl Sink<'_> {
    fn new(target: Target<'_>, defer: bool) -> Self {
        Self {
            output: match target {
                Target::Samples(..) | Target::Late(..) => Output::Samples(None),
                _ => Output::Image(None),
            },
            defer,
            deferred: false,
            pending: vec![],
        }
    }
}
fn parse<'d>(
    bytes: &'d [u8],
    den: usize,
    target: Target<'_>,
    sink: &mut Sink<'d>,
) -> Result<(Frame, Metadata)> {
    let stop = target.stop();
    let raw = matches!(target, Target::Samples(..) | Target::Late(..));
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
            let mut frame = frame.ok_or("Empty JPEG")?;
            if frame.parts.iter().any(|p| p.progression[0] == 255) {
                return Err("Incomplete JPEG frame");
            }
            if !frame.streamed {
                if !sink.pending.is_empty() {
                    scans::together(&mut frame, &sink.pending, target.polls())?;
                }
                let store = blocks::Fill {
                    store: std::mem::take(&mut frame.store),
                    stop: target.polls(),
                };
                sink.output.fill(&frame, meta, target.convert(), store)?;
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
                // A small image is read before helpers would start, or even
                // before the system has counted the processors.
                sink.defer &= large(&parsed) && parallel::cores() > 1;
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
                        tables.ac[id] = h.into()
                    } else {
                        tables.dc[id] = h.into()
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
                    .scan(body, &tables, &mut data, meta, target, sink)?;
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
#[cfg(test)]
mod tests;
