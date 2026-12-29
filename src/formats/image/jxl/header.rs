//! Codestream headers, per-frame options and the physical section index.
use super::{
    Bits, Code, Result, area,
    bits::{extensions, signed},
};
use std::borrow::Cow;

const BAD: &str = "Invalid JPEG XL header";
const SIG: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";
const RAW: &[u8] = b"\xff\x0a";

pub fn sniff(bytes: &[u8]) -> bool {
    bytes.starts_with(RAW) || bytes.starts_with(SIG)
}

pub(super) fn codestream(bytes: &[u8]) -> Result<Cow<'_, [u8]>> {
    if bytes.starts_with(RAW) {
        return Ok(Cow::Borrowed(bytes));
    }
    let mut rest = bytes.strip_prefix(SIG).ok_or(BAD)?;
    let mut stream: Option<Cow<'_, [u8]>> = None;
    let mut sequence = 0;
    let mut complete = false;
    let mut boxes = 0;
    while !rest.is_empty() {
        boxes += 1;
        if boxes > 65536 {
            return Err("Too many JPEG XL boxes");
        }
        let head = rest.first_chunk::<8>().ok_or(BAD)?;
        let tag = &head[4..];
        let (hdr, size) = match u32::from_be_bytes(head[..4].try_into().unwrap()) {
            0 => (8, rest.len()),
            1 => {
                let n = u64::from_be_bytes(*rest[8..].first_chunk().ok_or(BAD)?);
                (16, usize::try_from(n).map_err(|_| BAD)?)
            }
            n => (8, n as usize),
        };
        let body = rest.get(hdr..size).ok_or("Truncated JPEG XL box")?;
        rest = &rest[size..];
        if tag == b"jxlc" {
            if stream.is_some() {
                return Err("Duplicate JPEG XL stream");
            }
            stream = Some(Cow::Borrowed(body));
            complete = true;
        } else if tag == b"jxlp" {
            let seq = u32::from_be_bytes(*body.first_chunk().ok_or(BAD)?);
            if complete || seq & 0x7fff_ffff != sequence {
                return Err("Out of order JPEG XL fragment");
            }
            complete = seq >> 31 != 0;
            sequence += 1;
            let fragment = &body[4..];
            if let Some(s) = &mut stream {
                s.to_mut().extend_from_slice(fragment)
            } else {
                stream = Some(Cow::Borrowed(fragment))
            }
        }
    }
    if !complete {
        return Err("Incomplete JPEG XL stream");
    }
    stream.ok_or(BAD)
}

#[derive(Clone)]
pub(super) struct Extra {
    pub kind: usize,
    pub depth: usize,
    pub shift: usize,
    pub associated: bool,
    pub spot: [f32; 4],
}
pub(super) struct Header {
    pub w: usize,
    pub h: usize,
    pub orientation: usize,
    pub depth: usize,
    pub exponent: usize,
    pub anim: bool,
    pub timecodes: bool,
    pub extra: Vec<Extra>,
    pub xyb: bool,
    pub grey: bool,
    pub opsin: [f32; 16],
    pub intensity: f32,
    pub kernels: [Vec<f32>; 3],
}
const OPSIN: [f32; 16] = [
    11.031567,
    -9.866944,
    -0.16462299,
    -3.2541473,
    4.4187703,
    -0.16462299,
    -3.6588514,
    2.712923,
    1.9459282,
    -0.0037930734,
    -0.0037930734,
    -0.0037930734,
    0.94534993,
    0.9299455,
    0.9500649,
    0.145,
];

fn size(b: &mut Bits<'_>, preview: bool) -> Result<(usize, usize)> {
    let compact = b.flag()?;
    let dim = |b: &mut Bits<'_>| -> Result<usize> {
        match (preview, compact) {
            (false, true) => Ok((1 + b.get(5)?) * 8),
            (false, false) => b.num([(1, 9), (1, 13), (1, 18), (1, 30)]),
            (true, true) => Ok(8 * b.num([(16, 0), (32, 0), (1, 5), (33, 9)])?),
            (true, false) => b.num([(1, 6), (65, 8), (321, 10), (1345, 12)]),
        }
    };
    let h = dim(b)?;
    if h > 65536 {
        return Err("JPEG XL height exceeds limit");
    }
    let w = match b.get(3)? {
        0 => dim(b)?,
        1 => h,
        2 => h * 12 / 10,
        3 => h * 4 / 3,
        4 => h * 3 / 2,
        5 => h * 16 / 9,
        6 => h * 5 / 4,
        _ => 2 * h,
    };
    area(w, h)?;
    Ok((w, h))
}

fn depth(b: &mut Bits<'_>) -> Result<(usize, usize)> {
    if b.flag()? {
        let n = b.num([(32, 0), (16, 0), (24, 0), (1, 6)])?;
        let e = 1 + b.get(4)?;
        if !(2..=8).contains(&e) || n < e + 3 || n > e + 24 {
            return Err("Bad JPEG XL float depth");
        }
        Ok((n, e))
    } else {
        let n = b.num([(8, 0), (10, 0), (12, 0), (1, 6)])?;
        if n > 31 {
            return Err("Bad JPEG XL bit depth");
        }
        Ok((n, 0))
    }
}
fn skip_name(b: &mut Bits<'_>) -> Result<()> {
    let n = b.num([(0, 0), (0, 4), (16, 5), (48, 10)])?;
    b.skip(8 * n)
}
impl Extra {
    fn read(b: &mut Bits<'_>) -> Result<Self> {
        let mut ec = Self {
            kind: 0,
            depth: 8,
            shift: 0,
            associated: false,
            spot: [0.; 4],
        };
        if !b.flag()? {
            ec.kind = b.choice()?;
            ec.depth = depth(b)?.0;
            ec.shift = b.num([(0, 0), (3, 0), (4, 0), (1, 3)])?;
            skip_name(b)?;
            match ec.kind {
                0 => ec.associated = b.flag()?,
                2 => {
                    for value in &mut ec.spot {
                        *value = b.half()?
                    }
                }
                5 => {
                    b.num([(1, 0), (0, 2), (3, 4), (19, 8)])?;
                }
                1..=7 => {}
                _ => return Err("Unknown JPEG XL extra channel"),
            }
        }
        Ok(ec)
    }
}

fn colour(b: &mut Bits<'_>) -> Result<(bool, bool)> {
    if b.flag()? {
        return Ok((false, false));
    }
    let icc = b.flag()?;
    let space = b.choice()?;
    if space > 3 {
        return Err(BAD);
    }
    if !icc {
        if space != 2 {
            for n in [2, 6] {
                if n == 6 && space == 1 {
                    break;
                }
                match b.choice()? {
                    2 => {
                        for _ in 0..n {
                            b.num([(0, 19), (0x80000, 19), (0x100000, 20), (0x200000, 21)])?;
                        }
                    }
                    1 | 11 => {}
                    10 if n == 2 => {}
                    9 if n == 6 => {}
                    _ => return Err(BAD),
                }
            }
        }
        if b.flag()? {
            b.skip(24)?
        } else if !matches!(b.choice()?, 1 | 2 | 8 | 13 | 16 | 17 | 18) {
            return Err(BAD);
        }
        if b.choice()? > 3 {
            return Err(BAD);
        }
    }
    Ok((icc, space == 1))
}
fn skip_icc(b: &mut Bits<'_>) -> Result<()> {
    let n = b.long()?;
    if n > 1 << 24 {
        return Err("JPEG XL ICC profile exceeds limit");
    }
    let code = Code::read(b, 41)?;
    let mut data = code.start(b, n as usize)?;
    let (mut a, mut prev) = (0u8, 0u8);
    let number = |v: u8| v.is_ascii_digit() || matches!(v, b',' | b'.');
    for i in 0..n {
        let ctx = if i <= 128 {
            0
        } else {
            let c1 = match a {
                0 => 3,
                1 => 4,
                2..=15 => 5,
                255 => 7,
                241..=254 => 6,
                _ if a.is_ascii_alphabetic() => 1,
                _ if number(a) => 2,
                _ => 8,
            };
            let c2 = match prev {
                0..=15 => 2,
                241..=255 => 3,
                _ if prev.is_ascii_alphabetic() => 0,
                _ if number(prev) => 1,
                _ => 4,
            };
            c1 + 8 * c2
        };
        prev = a;
        a = data.sym(ctx, 0)? as u8;
    }
    data.finish()
}

impl Header {
    pub fn read(b: &mut Bits<'_>) -> Result<Self> {
        if b.get(16)? != 0x0aff {
            return Err("Invalid JPEG XL signature");
        }
        let (w, h) = size(b, false)?;
        let mut preview = None;
        let mut icc = false;
        let mut result = Self {
            w,
            h,
            orientation: 1,
            depth: 8,
            exponent: 0,
            anim: false,
            timecodes: false,
            extra: vec![],
            xyb: true,
            grey: false,
            opsin: OPSIN,
            intensity: 255.,
            kernels: Default::default(),
        };
        if !b.flag()? {
            let metadata = b.flag()?;
            if metadata {
                result.orientation = 1 + b.get(3)?;
                if b.flag()? {
                    size(b, false)?;
                }
                if b.flag()? {
                    preview = Some(size(b, true)?);
                }
                result.anim = b.flag()?;
                if result.anim {
                    b.num([(100, 0), (1000, 0), (1, 10), (1, 30)])?;
                    b.num([(1, 0), (1001, 0), (1, 8), (1, 10)])?;
                    b.num([(0, 0), (0, 3), (0, 16), (0, 32)])?;
                    result.timecodes = b.flag()?;
                }
            }
            (result.depth, result.exponent) = depth(b)?;
            b.flag()?;
            let n = b.num([(0, 0), (1, 0), (2, 4), (1, 12)])?;
            if n > 256 || w * h > (64 * 1024 * 1024) / (3 + n) {
                return Err("JPEG XL channel limit exceeded");
            }
            for _ in 0..n {
                result.extra.push(Extra::read(b)?)
            }
            result.xyb = b.flag()?;
            (icc, result.grey) = colour(b)?;
            if metadata && !b.flag()? {
                result.intensity = b.half()?;
                if result.intensity <= 0. {
                    return Err(BAD);
                }
                b.half()?;
                b.flag()?;
                b.half()?;
            }
            extensions(b)?;
        }
        if !b.flag()? {
            if result.xyb {
                for value in &mut result.opsin {
                    *value = b.half()?
                }
            }
            let mask = b.get(3)?;
            for (idx, n) in [15, 55, 210].into_iter().enumerate() {
                if mask & (1 << idx) != 0 {
                    for _ in 0..n {
                        result.kernels[idx].push(b.half()?);
                    }
                }
            }
        }
        if icc {
            skip_icc(b)?
        }
        if let Some((pw, ph)) = preview {
            (result.w, result.h) = (pw, ph);
            let frame = Frame::read(b, &result)?;
            Toc::read(b, &frame)?;
            (result.w, result.h) = (w, h);
        }
        Ok(result)
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Blend {
    pub mode: usize,
    pub alpha: usize,
    pub clamp: bool,
    pub source: usize,
}
impl Blend {
    fn read(b: &mut Bits<'_>, partial: bool, n: usize) -> Result<Self> {
        let mode = b.num([(0, 0), (1, 0), (2, 0), (3, 2)])?;
        if mode > 4 {
            return Err("Bad JPEG XL blend mode");
        }
        let uses = n > 0 && matches!(mode, 2 | 3);
        let alpha = if uses {
            b.num([(0, 0), (1, 0), (2, 0), (3, 3)])?
        } else {
            0
        };
        if uses && alpha >= n {
            return Err(BAD);
        }
        let clamp = (uses || mode == 4) && b.flag()?;
        let source = if mode != 0 || partial { b.get(2)? } else { 0 };
        Ok(Self {
            mode,
            alpha,
            clamp,
            source,
        })
    }
}

pub(super) struct Frame {
    pub kind: usize,
    pub modular: bool,
    pub flags: u64,
    pub ycbcr: bool,
    pub jpeg: [usize; 3],
    pub up: usize,
    pub ec_up: Vec<usize>,
    pub group: usize,
    pub xqm: usize,
    pub bqm: usize,
    pub shifts: Vec<(usize, usize, usize)>,
    pub passes: Vec<usize>,
    pub level: usize,
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub blend: Vec<Blend>,
    pub duration: usize,
    pub last: bool,
    pub slot: usize,
    pub before: bool,
    pub gab: Option<[f32; 6]>,
    pub iters: usize,
    pub sharp: [f32; 8],
    pub scale: [f32; 3],
    pub sigma: [f32; 4],
    pub mod_sigma: f32,
}
impl Frame {
    pub fn normal(&self) -> bool {
        matches!(self.kind, 0 | 3)
    }
    pub fn dims(&self) -> (usize, usize) {
        let factor = self.up << (3 * self.level);
        (self.w.div_ceil(factor), self.h.div_ceil(factor))
    }
    pub fn read(b: &mut Bits<'_>, ih: &Header) -> Result<Self> {
        b.align()?;
        let n = ih.extra.len();
        let mut f = Self {
            kind: 0,
            modular: false,
            flags: 0,
            ycbcr: false,
            jpeg: [0; 3],
            up: 1,
            ec_up: vec![1; n],
            group: 256,
            xqm: if ih.xyb { 3 } else { 2 },
            bqm: 2,
            shifts: vec![(0, 0, 3)],
            passes: vec![0],
            level: 0,
            x: 0,
            y: 0,
            w: ih.w,
            h: ih.h,
            blend: vec![Blend::default(); n + 1],
            duration: 0,
            last: true,
            slot: 0,
            before: false,
            gab: Some(std::array::from_fn(|i| [0.115169525, 0.061248592][i % 2])),
            iters: 2,
            sharp: std::array::from_fn(|i| i as f32 / 7.),
            scale: [40., 5., 3.5],
            sigma: [0.46, 0.9, 6.5, 2. / 3.],
            mod_sigma: 1.,
        };
        if b.flag()? {
            return Ok(f);
        }
        f.kind = b.get(2)?;
        f.modular = b.flag()?;
        f.flags = b.long()?;
        f.ycbcr = !ih.xyb && b.flag()?;
        if f.flags & 32 == 0 {
            if f.ycbcr {
                for j in &mut f.jpeg {
                    *j = b.get(2)?;
                }
            }
            f.up = 1 << b.get(2)?;
            for v in &mut f.ec_up {
                *v = 1 << b.get(2)?
            }
        }
        if f.modular {
            f.group = 128 << b.get(2)?;
        }
        if ih.xyb && !f.modular {
            f.xqm = b.get(3)?;
            f.bqm = b.get(3)?
        } else {
            f.xqm = 2
        }
        if f.kind != 2 {
            let np = b.num([(1, 0), (2, 0), (3, 0), (4, 3)])?;
            if np > 1 {
                let nd = b.num([(0, 0), (1, 0), (2, 0), (3, 1)])?;
                if nd >= np {
                    return Err("JPEG XL invalid pass count");
                }
                f.passes.clear();
                f.shifts.clear();
                for _ in 1..np {
                    f.passes.push(b.get(2)?)
                }
                f.passes.push(0);
                let mut ds = [0; 4];
                for shift in &mut ds[..nd] {
                    *shift = b.get(2)?;
                }
                let mut high = 3;
                for &lo in &ds[..nd] {
                    let idx = b.num([(0, 0), (1, 0), (2, 0), (0, 3)])?;
                    if idx >= np || f.shifts.last().is_some_and(|p| p.0 >= idx) {
                        return Err(BAD);
                    }
                    f.shifts.push((idx, lo, high));
                    high = lo;
                }
                f.shifts.push((np - 1, 0, high));
            }
        }
        if f.kind == 1 {
            f.level = 1 + b.get(2)?
        }
        let crop = f.kind != 1 && b.flag()?;
        if crop {
            let field = [(0, 8), (256, 11), (2304, 14), (18688, 30)];
            if f.kind != 2 {
                f.x = signed(b.num(field)?);
                f.y = signed(b.num(field)?)
            }
            f.w = b.num(field)?;
            f.h = b.num(field)?;
            area(f.w, f.h)?;
            if f.w * f.h > 4 * ih.w * ih.h + 65536 || f.w * f.h > (64 * 1024 * 1024) / (n + 3) {
                return Err("JPEG XL frame too large");
            }
        }
        let partial = crop
            && !(f.x <= 0
                && f.y <= 0
                && f.w as i32 + f.x >= ih.w as i32
                && f.h as i32 + f.y >= ih.h as i32);
        if f.normal() {
            for mode in &mut f.blend {
                *mode = Blend::read(b, partial, n)?
            }
            if ih.anim {
                f.duration = b.num([(0, 0), (1, 0), (0, 8), (0, 32)])?
            }
            if ih.timecodes {
                b.skip(32)?
            }
        }
        f.last = f.normal() && b.flag()?;
        if f.kind != 1 && !f.last {
            f.slot = b.get(2)?
        }
        let resets = f.blend[0].mode == 0 && !partial;
        f.before = if f.kind == 2
            || resets && !f.last && (f.duration == 0 || f.slot != 0) && f.kind != 1
        {
            b.flag()?
        } else {
            !f.normal()
        };
        skip_name(b)?;
        if !b.flag()? {
            if !b.flag()? {
                f.gab = None
            } else if b.flag()? {
                for v in f.gab.as_mut().unwrap() {
                    *v = b.half()?
                }
            }
            f.iters = b.get(2)?;
            if f.iters > 0 {
                if !f.modular && b.flag()? {
                    for k in &mut f.sharp {
                        *k = b.half()?
                    }
                }
                if b.flag()? {
                    for k in &mut f.scale {
                        *k = b.half()?
                    }
                    b.skip(32)?;
                }
                if b.flag()? {
                    for k in &mut f.sigma[usize::from(f.modular)..] {
                        *k = b.half()?
                    }
                }
                if f.modular {
                    f.mod_sigma = b.half()?
                }
            }
            extensions(b)?;
        }
        extensions(b)?;
        Ok(f)
    }
}

pub(super) struct Toc<'a> {
    sections: Vec<Bits<'a>>,
    pub groups: usize,
    pub lf: usize,
}
impl<'a> Toc<'a> {
    pub fn read(b: &mut Bits<'a>, f: &Frame) -> Result<Self> {
        let (w, h) = f.dims();
        let number = |side| w.div_ceil(side) * h.div_ceil(side);
        let groups = number(f.group);
        let lf = number(f.group * 8);
        let n = if groups == 1 && f.passes.len() == 1 {
            1
        } else {
            2 + lf + f.passes.len() * groups
        };
        if n > 65536 {
            return Err("JPEG XL section limit exceeded");
        }
        let order = if b.flag()? {
            let code = Code::read(b, 8)?;
            let mut reader = code.start(b, n + 1)?;
            let p = reader.permutation(n, 0)?;
            reader.finish()?;
            Some(p)
        } else {
            None
        };
        b.align()?;
        let sizes = (0..n)
            .map(|_| b.num([(0, 10), (1024, 14), (17408, 22), (4211712, 30)]))
            .collect::<Result<Vec<_>>>()?;
        b.align()?;
        let mut slices = Vec::with_capacity(n);
        for size in sizes {
            let start = b.pos / 8;
            if size > b.bytes.len() - start {
                return Err("JPEG XL truncated section");
            }
            slices.push(&b.bytes[start..start + size]);
            b.skip(size * 8)?;
        }
        let sections = (0..n)
            .map(|i| Bits::new(slices[order.as_ref().map_or(i, |p| p[i])]))
            .collect();
        Ok(Self {
            sections,
            groups,
            lf,
        })
    }
    /// Each non-trivial group has its own byte-aligned entropy stream.
    /// A single-group, single-pass image shares section zero instead.
    pub fn pass(&mut self, p: usize) -> Result<&mut [Bits<'a>]> {
        let base = if self.sections.len() == 1 {
            0
        } else {
            2 + self.lf + p * self.groups
        };
        self.sections
            .get_mut(base..base + self.groups)
            .ok_or("JPEG XL missing pass")
    }
    pub fn at(&mut self, k: usize) -> Result<&mut Bits<'a>> {
        let index = if self.sections.len() == 1 { 0 } else { k };
        self.sections
            .get_mut(index)
            .ok_or("JPEG XL missing section")
    }
}
