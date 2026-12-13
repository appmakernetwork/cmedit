//! Modular channels are shared with VarDCT, where the low frequencies,
//! metadata, dequantisation matrices and extra channels are modular streams.
use super::{Bits, Code, Frame, Result, Stop, bits::signed, check};
mod predict;
mod transform;
use predict::Tree;
use transform::Plan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Info {
    pub w: usize,
    pub h: usize,
    pub sx: i32,
    pub sy: i32,
}
impl Info {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, sx: 0, sy: 0 }
    }
    fn matches(self, rhs: Self) -> bool {
        self.w == rhs.w && self.h == rhs.h
    }
    fn len(self) -> usize {
        self.w * self.h
    }
}
pub(super) struct Channel {
    pub info: Info,
    pub pixels: Vec<i32>,
}
impl Channel {
    fn new(info: Info) -> Self {
        Self {
            info,
            pixels: vec![0; info.len()],
        }
    }
}
fn sample_count(layout: &[Info]) -> Result<usize> {
    let mut total = 0;
    for c in layout {
        if c.w > 131072
            || c.h > 131072
            || c.w
                .checked_mul(c.h)
                .is_none_or(|n| n > 64 * 1024 * 1024 - total)
        {
            return Err("JPEG XL modular sample limit");
        }
        total += c.len();
    }
    Ok(total)
}

struct Data {
    plan: Plan,
    planes: Vec<Channel>,
    global_count: usize,
}
impl Data {
    fn read(
        b: &mut Bits<'_>,
        tree: Option<&Tree>,
        stream: usize,
        info: &[Info],
        dim: usize,
        stop: Stop<'_>,
    ) -> Result<Self> {
        check(stop)?;
        sample_count(info)?;
        let plan = Plan::read(b, info)?;
        let count = sample_count(&plan.layout)?;
        let global_count = plan
            .layout
            .iter()
            .enumerate()
            .take_while(|&(i, c)| i < plan.meta || (c.w <= dim && c.h <= dim))
            .count();
        let owned;
        let tree = if plan.global {
            tree.ok_or("JPEG XL missing global prediction tree")?
        } else {
            owned = Tree::read(b, count + 1024, stop)?;
            &owned
        };
        let mut planes: Vec<_> = plan.layout.iter().copied().map(Channel::new).collect();
        tree.decode(b, &plan.params, stream, &mut planes[..global_count], stop)?;
        Ok(Self {
            plan,
            planes,
            global_count,
        })
    }
    fn finish(self, depth: usize, stop: Stop<'_>) -> Result<Vec<Channel>> {
        self.plan.inverse(self.planes, depth, stop)
    }
}
pub(super) fn stream(
    b: &mut Bits<'_>,
    tree: Option<&Tree>,
    depth: usize,
    index: usize,
    info: &[Info],
    stop: Stop<'_>,
) -> Result<Vec<Channel>> {
    let out = Data::read(b, tree, index, info, usize::MAX, stop)?.finish(depth, stop)?;
    if out.len() != info.len() || out.iter().zip(info).any(|(p, &i)| !p.info.matches(i)) {
        return Err("JPEG XL transformed channel mismatch");
    }
    Ok(out)
}
pub(super) struct Global {
    pub tree: Option<Tree>,
    data: Option<Data>,
}
#[derive(Clone, Copy)]
pub(super) struct Group {
    pub index: usize,
    pub stream: usize,
    pub cols: usize,
    pub dim: usize,
    pub shifts: (usize, usize),
}
impl Group {
    pub fn lf(f: &Frame, nlf: usize, index: usize) -> Self {
        let dim = f.group * 8;
        Self {
            index,
            stream: 1 + nlf + index,
            cols: f.dims().0.div_ceil(dim),
            dim,
            shifts: (3, 31),
        }
    }
    pub fn pass(
        f: &Frame,
        nlf: usize,
        offset: usize,
        index: usize,
        shifts: (usize, usize),
    ) -> Self {
        Self {
            index,
            stream: 18 + 3 * nlf + offset + index,
            cols: f.dims().0.div_ceil(f.group),
            dim: f.group,
            shifts,
        }
    }
}
impl Global {
    pub fn read(b: &mut Bits<'_>, frame: &Frame, info: &[Info], stop: Stop<'_>) -> Result<Self> {
        let (w, h) = frame.dims();
        let tree = if b.flag()? {
            Some(Tree::read(
                b,
                1024 + (w * h / 16).saturating_mul(info.len()),
                stop,
            )?)
        } else {
            None
        };
        let data = if info.is_empty() {
            None
        } else {
            Some(Data::read(b, tree.as_ref(), 0, info, frame.group, stop)?)
        };
        Ok(Self { tree, data })
    }
    pub fn group(
        &mut self,
        b: &mut Bits<'_>,
        depth: usize,
        g: Group,
        stop: Stop<'_>,
    ) -> Result<()> {
        self.groups(std::slice::from_mut(b), depth, |_| g, stop)
    }
    pub fn groups(
        &mut self,
        sections: &mut [Bits<'_>],
        depth: usize,
        group: impl Fn(usize) -> Group + Sync,
        stop: Stop<'_>,
    ) -> Result<()> {
        use std::sync::Mutex;
        let Some(data) = &mut self.data else {
            return Ok(());
        };
        if data.global_count == data.planes.len() {
            return Ok(());
        }
        let layout = &data.plan.layout;
        let tree = self.tree.as_ref();
        // Independent entropy streams write to disjoint rectangles. Publish
        // only complete groups, never retain a pass worth of decoded tiles.
        let output = Mutex::new(&mut data.planes);
        let wide = Mutex::new(());
        let many = sections.len() > 1 && layout.len() <= 16 && tree.is_some_and(Tree::small);
        super::parallel::run(sections.iter_mut().enumerate(), many, |(index, b)| {
            check(stop)?;
            let g = group(index);
            let (gx, gy) = (g.index % g.cols, g.index / g.cols);
            let mut dest = Vec::new();
            let mut shapes = Vec::new();
            for (idx, &c) in layout.iter().enumerate().skip(data.global_count) {
                let sh = c.sx.min(c.sy);
                if sh < g.shifts.0 as i32 || sh >= g.shifts.1 as i32 {
                    continue;
                }
                let (w, h) = (g.dim >> c.sx, g.dim >> c.sy);
                let (x, y) = (gx * w, gy * h);
                let (w, h) = (w.min(c.w.saturating_sub(x)), h.min(c.h.saturating_sub(y)));
                if w != 0 && h != 0 {
                    shapes.push(Info { w, h, ..c });
                    dest.push((idx, x, y));
                }
            }
            if shapes.is_empty() {
                return Ok(());
            }
            // Do not multiply a large local tree, palette or transformed
            // sample allocation by the number of workers. Inspect the small
            // header before allowing concurrent allocation of scratch planes.
            let _serial = if many {
                let plan = Plan::read(&mut b.clone(), &shapes)?;
                let bounded = plan.global
                    && plan.layout.len() <= 32
                    && sample_count(&shapes)? <= 1 << 20
                    && sample_count(&plan.layout)? <= 1 << 20;
                (!bounded).then(|| wide.lock().unwrap())
            } else {
                None
            };
            let values = stream(b, tree, depth, g.stream, &shapes, stop)?;
            let mut out = output.lock().unwrap();
            for ((idx, x, y), plane) in dest.into_iter().zip(values) {
                let dst = &mut out[idx];
                for (row, src) in plane.pixels.chunks_exact(plane.info.w).enumerate() {
                    let at = (y + row) * dst.info.w + x;
                    dst.pixels[at..at + src.len()].copy_from_slice(src);
                }
            }
            Ok(())
        })
    }
    pub fn finish(self, depth: usize, stop: Stop<'_>) -> Result<Vec<Channel>> {
        if let Some(data) = self.data {
            data.finish(depth, stop)
        } else {
            Ok(Vec::new())
        }
    }
}
