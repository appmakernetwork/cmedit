//! Modular prediction. Each channel has its own neighbourhood; context
//! properties may also refer back to a previously decoded compatible plane.
use super::super::entropy::Symbols;
use super::{Bits, Channel, Code, Result, Stop, check, signed};

pub(super) type Params = [i64; 11];

// Encoded properties are unsigned 32-bit symbols, thresholds and
// offsets are signed 32-bit values. The tree and multiplier limits
// below fit the same storage. Widen before doing prediction arithmetic.
#[derive(Clone, Copy)]
struct Leaf {
    cluster: u32,
    pred: u8,
    offset: i32,
    mul: i32,
}
#[derive(Clone, Copy)]
enum Node {
    Test {
        property: u32,
        threshold: i32,
        yes: u32,
    },
    Value(Leaf),
}
pub(crate) struct Tree {
    nodes: Vec<Node>,
    code: Code,
}

impl Tree {
    pub(super) fn small(&self) -> bool {
        self.nodes.len() <= 16384
    }
    pub(super) fn small_local(&self) -> bool {
        self.small() && self.code.small_tables()
    }
    pub(super) fn read(b: &mut Bits<'_>, limit: usize, stop: Stop<'_>) -> Result<Self> {
        let meta = Code::read(b, 6)?;
        let mut rd = meta.start(b, 4096)?;
        let mut nodes = Vec::new();
        let mut contexts = 0;
        let mut total = 1;
        let mut depth = 0;
        let mut next = 1;
        while nodes.len() < total {
            if total > limit.min(1 << 19) || depth > 128 {
                return Err("JPEG XL prediction tree limit");
            }
            if nodes.len() == next {
                depth += 1;
                next = total;
            }
            if nodes.len() & 4095 == 0 {
                check(stop)?
            }
            let p = rd.sym(1, 0)?;
            let node = if p != 0 {
                let threshold = signed(rd.sym(0, 0)?);
                let yes = total as u32;
                total += 2;
                Node::Test {
                    property: (p - 1) as u32,
                    threshold,
                    yes,
                }
            } else {
                let pred = rd.sym(2, 0)?;
                let offset = signed(rd.sym(3, 0)?);
                let shift = rd.sym(4, 0)?;
                let value = rd.sym(5, 0)?;
                if pred > 13 || shift > 30 || value as u64 + 1 >= 1u64 << (31 - shift) {
                    return Err("Invalid JPEG XL prediction leaf");
                }
                let cluster = contexts as u32;
                contexts += 1;
                Node::Value(Leaf {
                    cluster,
                    pred: pred as u8,
                    offset,
                    mul: (value as i32 + 1) << shift,
                })
            };
            nodes.push(node);
        }
        rd.finish()?;
        let code = Code::read(b, contexts)?;
        for node in &mut nodes {
            if let Node::Value(leaf) = node {
                leaf.cluster = code.cluster(leaf.cluster as usize)? as u32;
            }
        }
        Ok(Self { nodes, code })
    }

    // Remove the decisions which have constant answers for this channel,
    // then look for weighted prediction only on the reachable branches.
    fn specialize(&self, channel: usize, stream: usize, previous: usize) -> (Vec<Node>, bool) {
        let resolve = |mut i: usize| {
            while let Node::Test {
                property,
                threshold,
                yes,
            } = self.nodes[i]
            {
                let value = match property {
                    0 => channel as i64,
                    1 => stream as i64,
                    p if p as usize >= 16 + 4 * previous => 0,
                    _ => break,
                };
                i = yes as usize + usize::from(value <= i64::from(threshold));
            }
            i
        };
        let mut queue = vec![resolve(0)];
        let mut nodes = Vec::new();
        let mut wp = false;
        while nodes.len() < queue.len() {
            let mut node = self.nodes[queue[nodes.len()]];
            match &mut node {
                Node::Test { property, yes, .. } => {
                    wp |= *property == 15;
                    let idx = *yes as usize;
                    *yes = queue.len() as u32;
                    queue.push(resolve(idx));
                    queue.push(resolve(idx + 1));
                }
                Node::Value(leaf) => wp |= leaf.pred == 6,
            }
            nodes.push(node);
        }
        (nodes, wp)
    }

    pub(super) fn decode(
        &self,
        b: &mut Bits<'_>,
        params: &Params,
        stream: usize,
        channels: &mut [Channel],
        stop: Stop<'_>,
    ) -> Result<()> {
        let hint = channels.iter().map(|c| c.pixels.len()).sum();
        let dm = channels.iter().map(|c| c.info.w).max().unwrap_or(0);
        let mut reader = self.code.start(b, hint)?;
        if channels.len().saturating_mul(self.nodes.len()) > 1 << 26 {
            return Err("JPEG XL channel tree work limit");
        }
        for i in 0..channels.len() {
            let (prev, rest) = channels.split_at_mut(i);
            let dst = &mut rest[0];
            if dst.pixels.is_empty() {
                continue;
            }
            let prev: Vec<_> = prev.iter().rev().filter(|p| p.info == dst.info).collect();
            let (tree, weighted) = self.specialize(i, stream, prev.len());
            let mut wp = weighted.then(|| Weighted::new(dst.info.w, *params));
            let fast = weighted
                && tree.iter().all(|node| {
                    matches!(
                        node,
                        Node::Test {
                            property: 9..=12 | 15,
                            ..
                        } | Node::Value(Leaf { pred: 5 | 6, .. })
                    )
                });
            if fast {
                decode::<true>(&mut reader, dm, dst, &prev, &tree, wp.as_mut(), stop)?;
            } else {
                decode::<false>(&mut reader, dm, dst, &prev, &tree, wp.as_mut(), stop)?;
            }
        }
        reader.finish()
    }
}

fn decode<const SIMPLE: bool>(
    rd: &mut Symbols<'_, '_, '_>,
    dm: usize,
    ch: &mut Channel,
    prev: &[&Channel],
    tree: &[Node],
    mut wp: Option<&mut Weighted>,
    stop: Stop<'_>,
) -> Result<()> {
    let width = ch.info.w;
    let buf = &mut ch.pixels;
    for y in 0..ch.info.h {
        check(stop)?;
        for x in 0..width {
            let i = y * width + x;
            let nb = Neighbours::get(buf, width, x, y);
            let err = wp.as_mut().map_or(0, |v| v.predict(&nb, x, y));
            let simple = [
                nb.w + nb.n - nb.nw,
                nb.w - nb.nw,
                nb.nw - nb.n,
                nb.n - nb.ne,
                0,
                0,
                err,
            ];
            let mut index = 0;
            let leaf = loop {
                match tree[index] {
                    Node::Value(v) => break v,
                    Node::Test {
                        property,
                        threshold,
                        yes,
                    } => {
                        let property = property as usize;
                        let value = if SIMPLE {
                            simple[property - 9]
                        } else if property < 16 {
                            nb.property(property, x, y, err)
                        } else {
                            let p = prev[(property - 16) / 4];
                            let mut val = p.pixels[i] as i64;
                            if property & 2 != 0 {
                                val -= Neighbours::get(&p.pixels, width, x, y).gradient();
                            }
                            if property & 1 == 0 { val.abs() } else { val }
                        };
                        index = yes as usize + usize::from(value <= i64::from(threshold));
                    }
                }
            };
            let prediction = if leaf.pred == 6 {
                wp.as_ref().unwrap().value()
            } else if SIMPLE {
                nb.gradient()
            } else {
                nb.predict(leaf.pred as usize)
            };
            let delta = signed(rd.by_cluster(leaf.cluster as usize, dm)?) as i64;
            let value = prediction + delta * i64::from(leaf.mul) + i64::from(leaf.offset);
            buf[i] = value as i32;
            if let Some(state) = wp.as_mut() {
                state.update(x, y, value as i32 as i64);
            }
        }
    }
    Ok(())
}

pub(super) struct Neighbours {
    w: i64,
    n: i64,
    nw: i64,
    ne: i64,
    nn: i64,
    nee: i64,
    ww: i64,
    nww: i64,
}
impl Neighbours {
    #[inline(always)]
    pub fn get(p: &[i32], width: usize, x: usize, y: usize) -> Self {
        let i = y * width + x;
        let at = |i: usize| p[i] as i64;
        let w = if x != 0 {
            at(i - 1)
        } else if y != 0 {
            at(i - width)
        } else {
            0
        };
        let n = if y > 0 { at(i - width) } else { w };
        let nw = if x > 0 && y > 0 { at(i - width - 1) } else { w };
        let ne = if y > 0 && x + 1 < width {
            at(i - width + 1)
        } else {
            n
        };
        let nn = if y > 1 { at(i - 2 * width) } else { n };
        let nee = if y > 0 && x + 2 < width {
            at(i - width + 2)
        } else {
            ne
        };
        let ww = if x > 1 { at(i - 2) } else { w };
        let nww = if x > 1 && y > 0 {
            at(i - width - 2)
        } else {
            ww
        };
        Self {
            w,
            n,
            nw,
            ne,
            nn,
            nee,
            ww,
            nww,
        }
    }
    #[inline]
    fn property(&self, k: usize, x: usize, y: usize, err: i64) -> i64 {
        let Self {
            w,
            n,
            nw,
            ne,
            nn,
            ww,
            nww,
            ..
        } = *self;
        match k {
            2 => y as i64,
            3 => x as i64,
            4 => n.abs(),
            5 => w.abs(),
            6 => n,
            7 => w,
            8 => {
                w - if x > 1 {
                    if y > 0 { ww + nw - nww } else { ww }
                } else if x == 1 && y > 0 {
                    nw
                } else {
                    0
                }
            }
            9 => w + n - nw,
            10 => w - nw,
            11 => nw - n,
            12 => n - ne,
            13 => n - nn,
            14 => w - ww,
            15 => err,
            _ => 0,
        }
    }
    #[inline]
    fn gradient(&self) -> i64 {
        (self.w + self.n - self.nw).clamp(self.w.min(self.n), self.w.max(self.n))
    }
    #[inline]
    pub fn predict(&self, mode: usize) -> i64 {
        let Self {
            w,
            n,
            nw,
            ne,
            nn,
            nee,
            ww,
            ..
        } = *self;
        match mode {
            0 => 0,
            1 => w,
            2 => n,
            3 => (w + n) / 2,
            4 => {
                if (n - nw).abs() < (w - nw).abs() {
                    w
                } else {
                    n
                }
            }
            5 => self.gradient(),
            7 => ne,
            8 => nw,
            9 => ww,
            10 => (w + nw) / 2,
            11 => (n + nw) / 2,
            12 => (n + ne) / 2,
            13 => (6 * n - 2 * nn + 7 * w + ww + nee + 3 * ne + 8) / 16,
            _ => 0,
        }
    }
}

const RECIP: [i64; 64] = {
    let mut a = [0; 64];
    let mut i = 0;
    while i < 64 {
        a[i] = (1 << 24) / (i as i64 + 1);
        i += 1;
    }
    a
};

#[inline(always)]
fn weight(scale: i64, sum: i64) -> i64 {
    // Most neighbouring residuals are small enough to index the
    // reciprocal table directly. At 63 the exponent of sum + 1 changes.
    if sum < 63 {
        4 + scale * RECIP[sum as usize]
    } else {
        let sh = (sum + 1).ilog2() - 5;
        4 + ((scale * RECIP[(sum >> sh) as usize]) >> sh)
    }
}

pub(super) struct Weighted {
    width: usize,
    params: Params,
    errors: Vec<[i64; 5]>,
    prediction: [i64; 5],
}
impl Weighted {
    pub fn new(width: usize, params: Params) -> Self {
        Self {
            width,
            params,
            errors: vec![[0; 5]; 2 * width + 1],
            prediction: [0; 5],
        }
    }
    pub fn value(&self) -> i64 {
        (self.prediction[4] + 3) >> 3
    }
    #[inline(always)]
    pub fn predict(&mut self, nb: &Neighbours, x: usize, y: usize) -> i64 {
        let width = self.width;
        let z = width * 2;
        let cur = (y & 1) * width + x;
        let last = ((y + 1) & 1) * width + x;
        let n = if y > 0 { last } else { z };
        let w = if x > 0 { cur - 1 } else { z };
        let nw = if x > 0 && y > 0 { last - 1 } else { n };
        let ne = if x + 1 < width && y > 0 { last + 1 } else { n };
        let ww = if x > 1 { cur - 2 } else { z };
        let w2 = if x + 1 < width { z } else { w };
        let [tw, tn, tnw, tne] = [w, n, nw, ne].map(|k| self.errors[k][4]);
        // On a flat patch with zero neighbouring prediction errors all
        // four candidates agree. The final clamp also forces this value,
        // independently of weights and fixed-point reciprocal rounding.
        if tw | tn | tnw | tne == 0
            && nb.w == nb.n
            && nb.w == nb.nw
            && nb.w == nb.ne
            && nb.w == nb.nn
        {
            self.prediction.fill(nb.w * 8);
            return 0;
        }
        let p = &self.params;
        let mut weights = [0; 4];
        for (k, v) in weights.iter_mut().enumerate() {
            let sum = [n, w, nw, ww, ne, w2]
                .iter()
                .map(|&j| self.errors[j][k])
                .sum::<i64>();
            *v = weight(p[k + 7], sum);
        }
        let Neighbours {
            w, n, nw, ne, nn, ..
        } = *nb;
        let pred = &mut self.prediction;
        pred[0] = (w + ne - n) * 8;
        pred[1] = n * 8 - (((tw + tn + tne) * p[0]) >> 5);
        pred[2] = w * 8 - (((tw + tn + tnw) * p[1]) >> 5);
        pred[3] = n * 8
            - ((tnw * p[2] + tn * p[3] + tne * p[4] + (nn - n) * 8 * p[5] + (nw - w) * 8 * p[6])
                >> 5);
        let log = weights.iter().sum::<i64>().ilog2() - 4;
        let (mut sum, mut total) = (0, 0);
        for k in 0..4 {
            let v = weights[k] >> log;
            total += v;
            sum += v * pred[k];
        }
        // Use a wide product for deliberately extreme residuals.
        let mut v =
            (((sum + total / 2 - 1) as i128 * RECIP[total as usize - 1] as i128) >> 24) as i64;
        if ((tn ^ tw) | (tn ^ tnw)) <= 0 {
            v = v.clamp(w.min(n).min(ne) * 8, w.max(n).max(ne) * 8)
        }
        pred[4] = v;
        let mut err = tw;
        for val in [tn, tnw, tne] {
            if err.abs() < val.abs() {
                err = val
            }
        }
        err
    }
    pub fn update(&mut self, x: usize, y: usize, value: i64) {
        let row = &mut self.errors[(y & 1) * self.width + x];
        for (k, e) in row[..4].iter_mut().enumerate() {
            *e = ((self.prediction[k] - value * 8).abs() + 3) >> 3;
        }
        row[4] = (self.prediction[4] - value * 8).clamp(-(1 << 40), 1 << 40);
    }
}

#[test]
fn weights_match_the_normalized_formula_at_each_exponent_boundary() {
    for scale in 0..16 {
        for sum in (0..128).chain((7..48).flat_map(|i| (1i64 << i) - 2..=(1i64 << i) + 1)) {
            let shift = (sum + 1).ilog2().saturating_sub(5);
            let reciprocal = (1 << 24) / ((sum >> shift) + 1);
            assert_eq!(weight(scale, sum), 4 + ((scale * reciprocal) >> shift));
        }
    }
}
