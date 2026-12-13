//! Bounded TrueType instruction interpreter, grayscale vertical hinting.
//! Coordinates are 26.6, vectors 2.14. No native code is generated. The
//! font and size programs produce a read-only snapshot, cloned for each
//! glyph so glyph order cannot affect output or share mutable memory.
mod execute;
mod outline;
mod points;
use super::{Face, glyf::Outline, u16_at};
use crate::vector::{Path, Point};
use std::{collections::HashMap, sync::Arc};
const STEPS: usize = 1_000_000;
const UNIT: i64 = 16384;
const X: V = V(UNIT, 0);
const Y: V = V(0, UNIT);
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct V(i64, i64);
impl std::ops::Sub for V {
    type Output = V;
    fn sub(self, r: V) -> V {
        V(self.0 - r.0, self.1 - r.1)
    }
}
impl std::ops::Add for V {
    type Output = V;
    fn add(self, r: V) -> V {
        V(wrap(self.0 + r.0), wrap(self.1 + r.1))
    }
}
fn wrap(x: i64) -> i64 {
    x as i32 as i64
}
fn pix(x: i64) -> i64 {
    (x + 32) & !63
}
fn muldiv(a: i64, b: i64, c: i64) -> i64 {
    if c == 0 {
        return if a ^ b < 0 { -0x7fffffff } else { 0x7fffffff };
    }
    let v = ((a as i128 * b as i128).abs() + (c as i128).abs() / 2) / (c as i128).abs();
    let n = v.min(1i128 << 48) as i64;
    if a ^ b ^ c < 0 { -n } else { n }
}
fn fix(a: i64, b: i64) -> i64 {
    wrap(muldiv(a, b, 65536))
}
impl V {
    fn scale(self, f: V) -> V {
        V(fix(self.0, f.0), fix(self.1, f.1))
    }
    fn vector(self, d: i64, k: i64) -> V {
        V(muldiv(d, self.0, k), muldiv(d, self.1, k))
    }
    fn dot(self, v: V) -> i64 {
        let n = self.0 * v.0 + self.1 * v.1;
        if n < 0 {
            -((-n + 8192) >> 14)
        } else {
            (n + 8192) >> 14
        }
    }
    fn unit(self) -> V {
        // Integer normalization with the same 32-bit intermediate wraps
        // used for TrueType vectors by the original font engine.
        let (x, y) = (self.0 as i32, self.1 as i32);
        if x == 0 {
            return V(0, UNIT * y.signum() as i64);
        }
        if y == 0 {
            return V(UNIT * x.signum() as i64, 0);
        }
        let (u, v) = (x.unsigned_abs(), y.unsigned_abs());
        let estimate = |a: u32, b: u32| a.max(b) + (a.min(b) >> 1);
        let l = estimate(u, v);
        let n = l.leading_zeros() as i32;
        let sh = n - 15 - i32::from(l >= (0xaaaaaaaau32 >> n));
        let (a, b, l) = if sh > 0 {
            let a = u << sh;
            let b = v << sh;
            (a, b, estimate(a, b))
        } else {
            (u >> -sh, v >> -sh, l >> -sh)
        };
        let mut corr = 65536 - l as i32;
        for _ in 0..32 {
            let corr1 =
                |value: u32| value.wrapping_add_signed((value as i32).wrapping_mul(corr) >> 16);
            let p = corr1(a);
            let q = corr1(b);
            let error =
                (p.wrapping_mul(p).wrapping_add(q.wrapping_mul(q)) as i32).wrapping_neg() / 512;
            let d = error.wrapping_mul(65536i32.wrapping_add(corr) >> 8) / 65536;
            if d <= 0 {
                return V(
                    (p / 4).min(UNIT as u32) as i64 * x.signum() as i64,
                    (q / 4).min(UNIT as u32) as i64 * y.signum() as i64,
                );
            }
            corr = corr.wrapping_add(d)
        }
        X
    }
}
#[derive(Clone, Copy, Default)]
struct Pt {
    current: V,
    original: V,
    units: V,
    touched: u8,
    on: bool,
}
#[derive(Clone, Copy)]
struct Graphics {
    proj: V,
    dual: V,
    free: V,
    rp: [usize; 3],
    zp: [usize; 3],
    loops: usize,
    minimum: i64,
    round: u8,
    period: i64,
    phase: i64,
    threshold: i64,
    auto_flip: bool,
    cut: i64,
    single_cut: i64,
    single: i64,
    delta_base: i64,
    delta_shift: u32,
    control: u8,
}
impl Default for Graphics {
    fn default() -> Self {
        Self {
            proj: X,
            dual: X,
            free: X,
            rp: [0; 3],
            zp: [1; 3],
            loops: 1,
            minimum: 64,
            round: 0x18,
            period: 64,
            phase: 0,
            threshold: 32,
            auto_flip: true,
            cut: 68,
            single_cut: 0,
            single: 0,
            delta_base: 9,
            delta_shift: 3,
            control: 0,
        }
    }
}
impl Graphics {
    fn distance(self, n: i64) -> i64 {
        let d = n.abs();
        let x = match self.round {
            0x18 => pix(d),
            0x19 => (d & !63) + 32,
            0x3d => (d + 16) & !31,
            0x7d => d & !63,
            0x7c => (d + 63) & !63,
            0x76 | 0x77 => {
                let v = d - self.phase + self.threshold;
                let k = if self.round == 0x76 {
                    v & -self.period
                } else {
                    v.div_euclid(self.period) * self.period
                };
                let x = k + self.phase;
                if x < 0 { self.phase } else { x }
            }
            _ => d,
        };
        if n < 0 { -x } else { x }
    }
    fn super_round(&mut self, op: u8, sel: i64) {
        self.round = op;
        let grid = if op == 0x76 { 0x4000 } else { 0x2d41 };
        let per = match sel >> 6 & 3 {
            0 => grid / 2,
            2 => grid * 2,
            _ => grid,
        };
        self.period = (per >> 8).max(1);
        self.phase = (per * ((sel >> 4) & 3)) >> 10;
        self.threshold = if sel & 15 == 0 {
            (per - 1) >> 8
        } else {
            (((sel & 15) - 4) * per) >> 11
        };
    }
    fn dot(self) -> i64 {
        let d = (self.free.0 * self.proj.0 + self.free.1 * self.proj.1) >> 14;
        if d.abs() < 1024 { UNIT } else { d }
    }
    fn axis(self) -> u8 {
        u8::from(self.free.0 != 0) | u8::from(self.free.1 != 0) << 1
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Range {
    Font,
    Prep,
    Glyph,
}
type Dictionary = HashMap<i64, Arc<[u8]>>;
#[derive(Clone)]
struct Machine {
    gs: Graphics,
    cvt: Vec<i64>,
    storage: Vec<i64>,
    definitions: Arc<Dictionary>,
    stack: Vec<i64>,
    zones: [Vec<Pt>; 2],
    ends: Vec<usize>,
    ppem: V,
    scale: V,
    unit_scale: i64,
    range: Range,
    iup: u8,
    composite: bool,
    fuel: usize,
}
pub struct Size {
    prepared: Machine,
    ppem_y: f64,
}
impl Size {
    /// Pixel dimensions of one em, before applying hinting.
    pub fn new(face: &Face, x: f64, y: f64) -> Option<Self> {
        if !x.is_finite() || x <= 0. || x > 384. || !(2.0..=96.).contains(&y) {
            return None;
        }
        let maxp = face.table(b"maxp");
        let font = face.table(b"fpgm");
        let prep = face.table(b"prep");
        if face.table(b"glyf").is_empty()
            || font.is_empty() && prep.is_empty() && u16_at(maxp, 26).unwrap_or(0) == 0
        {
            return None;
        }
        if font.len() + prep.len() > 1024 * 1024 {
            return None;
        }
        let integer = u16_at(face.table(b"head"), 16)? & 8 != 0;
        let ppem = V(
            (x.round_ties_even() as i64).max(1),
            y.round_ties_even() as i64,
        );
        let axis = |size: f64, n| {
            if integer {
                muldiv(n * 64, 65536, face.units as i64)
            } else {
                (size * 64. * 65536. / face.units as f64).round_ties_even() as i64
            }
        };
        let scale = V(axis(x, ppem.0), axis(y, ppem.1));
        let unit_scale = if ppem.0 >= ppem.1 { scale.0 } else { scale.1 };
        let cvt = face.table(b"cvt ");
        if cvt.len() > 131072 {
            return None;
        }
        let mut vm = Machine {
            gs: Graphics::default(),
            cvt: cvt
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| fix(i16::from_be_bytes(*b) as i64, unit_scale))
                .collect(),
            storage: vec![0; u16_at(maxp, 18).unwrap_or(0).min(65536)],
            definitions: Arc::default(),
            stack: vec![],
            zones: [
                vec![Pt::default(); u16_at(maxp, 16).unwrap_or(0).min(4096)],
                vec![],
            ],
            ends: vec![],
            ppem,
            scale,
            unit_scale,
            range: Range::Font,
            iup: 0,
            composite: false,
            fuel: STEPS,
        };
        vm.run(font, 0)?;
        vm.gs = Graphics::default();
        vm.stack.clear();
        vm.range = Range::Prep;
        vm.run(prep, 0)?;
        if vm.gs.control & 1 != 0 {
            return None;
        }
        if vm.gs.control & 2 != 0 {
            vm.gs = Graphics::default()
        }
        vm.gs.proj = X;
        vm.gs.dual = X;
        vm.gs.free = X;
        vm.gs.rp = [0; 3];
        vm.gs.zp = [1; 3];
        vm.gs.loops = 1;
        vm.iup = 0;
        vm.range = Range::Glyph;
        vm.stack.clear();
        vm.stack.shrink_to_fit();
        for p in &mut vm.zones[0] {
            p.touched = 0
        }
        Some(Self {
            prepared: vm,
            ppem_y: y,
        })
    }
    pub(crate) fn cost(&self) -> usize {
        let vm = &self.prepared;
        (vm.storage.len() + vm.cvt.len()) * 8
            + vm.zones[0].len() * size_of::<Pt>()
            + vm.definitions.values().map(|v| v.len() + 48).sum::<usize>()
    }
}
impl Machine {
    fn pop(&mut self) -> i64 {
        self.stack.pop().unwrap_or(0)
    }
    fn index(&mut self) -> usize {
        self.pop() as usize
    }
    fn push(&mut self, n: i64) -> Option<()> {
        if self.stack.len() >= 4096 {
            return None;
        }
        self.stack.push(wrap(n));
        Some(())
    }
    fn charge(&mut self, n: usize) -> Option<()> {
        self.fuel = self.fuel.checked_sub(n)?;
        Some(())
    }
    fn pts(&mut self) -> Option<usize> {
        let n = std::mem::replace(&mut self.gs.loops, 1).max(1);
        self.charge(n)?;
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_limits_isolation_and_original_vertical_metrics() {
        let face = crate::vector::font::bundled("monospace");
        for y in [0., 1., 97., f64::NAN, f64::MAX] {
            assert!(Size::new(&face, 12., y).is_none())
        }
        let size = Size::new(&face, 14., 14.).unwrap();
        let want = [
            0, 5, 640, 640, 635, 0, 0, 635, 640, 640, 5, 0, 256, 256, 192, 192,
        ];
        assert_eq!(size.vertical_points(&face, 34).unwrap(), want);
        for gid in 0..face.count {
            assert!(size.path(&face, gid).is_some())
        }
        assert_eq!(size.vertical_points(&face, 34).unwrap(), want);
    }
    #[test]
    fn truncated_programs_and_bad_control_flow_stop_within_the_budget() {
        let face = crate::vector::font::bundled("fine");
        let mut vm = Size::new(&face, 12., 12.).unwrap().prepared;
        for code in [
            &[0x40, 32][..],
            &[0xb8, 0],
            &[0x1c],
            &[0x62],
            &[0x58, 0x40, 0],
            &[0x2c, 0x2d],
        ] {
            vm.stack.clear();
            assert!(vm.run(code, 0).is_none());
        }
        vm.range = Range::Font;
        vm.definitions = Arc::default();
        vm.fuel = 128;
        assert!(
            vm.run(&[0xb0, 1, 0x2c, 0xb0, 1, 0x2b, 0x2d, 0xb0, 1, 0x2b], 0)
                .is_none()
        );
        let mut seed = 0x35d1655du32;
        for len in 1..512 {
            let bytes: Vec<_> = (0..len)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as u8
                })
                .collect();
            vm.fuel = 1024;
            vm.stack.clear();
            let _ = vm.run(&bytes, 0);
        }
    }
}
