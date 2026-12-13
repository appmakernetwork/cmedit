//! Operand stack, flow control and arithmetic. Only the supplied table
//! slices are addressable. Scanning past a branch or function definition
//! consumes fuel as well, including nested conditionals.
use super::*;
fn pushes(code: &[u8], pc: usize) -> Option<(usize, usize, usize)> {
    let op = *code.get(pc)?;
    let (at, count, width) = match op {
        0x40 | 0x41 => (pc + 2, *code.get(pc + 1)? as usize, (op - 0x3f) as usize),
        0xb0..=0xbf => (
            pc + 1,
            (op as usize & 7) + 1,
            if op >= 0xb8 { 2 } else { 1 },
        ),
        _ => (pc + 1, 0, 0),
    };
    (at + count * width <= code.len()).then_some((at, count, width))
}
impl Machine {
    fn skip(&mut self, code: &[u8], mut pc: usize, op: u8) -> Option<usize> {
        let mut level = 0;
        while let Some(&v) = code.get(pc) {
            self.charge(1)?;
            if matches!(op, 0x2c | 0x89) {
                if v == 0x2d {
                    return Some(pc + 1);
                }
                if matches!(v, 0x2c | 0x89) {
                    return None;
                }
            } else {
                match v {
                    0x58 => level += 1,
                    0x1b if level == 0 && op == 0x58 => return Some(pc + 1),
                    0x59 if level == 0 => return Some(pc + 1),
                    0x59 => level -= 1,
                    _ => (),
                }
            }
            let (at, n, w) = pushes(code, pc)?;
            pc = at + n * w;
        }
        None
    }
    fn call(&mut self, id: i64, count: i64, depth: usize) -> Option<()> {
        let body = self.definitions.get(&id)?.clone();
        if depth >= 64 {
            return None;
        }
        self.charge(count.max(0) as usize)?;
        for _ in 0..count {
            self.run(&body, depth + 1)?
        }
        Some(())
    }
    pub(super) fn run(&mut self, code: &[u8], depth: usize) -> Option<()> {
        let mut pc = 0;
        while let Some(&op) = code.get(pc) {
            self.charge(1)?;
            let start = pc;
            pc += 1;
            match op {
                0x40 | 0x41 | 0xb0..=0xbf => {
                    let (at, n, w) = pushes(code, start)?;
                    pc = at + n * w;
                    if n > 4096 - self.stack.len() {
                        return None;
                    }
                    for chunk in code[at..pc].chunks_exact(w) {
                        self.stack.push(if w == 1 {
                            chunk[0] as i64
                        } else {
                            i16::from_be_bytes([chunk[0], chunk[1]]) as i64
                        })
                    }
                }
                0x1b => pc = self.skip(code, pc, op)?,
                0x59 => (),
                0x58 => {
                    if self.pop() == 0 {
                        pc = self.skip(code, pc, op)?
                    }
                }
                0x1c | 0x78 | 0x79 => {
                    let jump = op == 0x1c || (self.pop() != 0) == (op == 0x78);
                    let offset = self.pop();
                    if jump {
                        if offset == 0 {
                            return None;
                        }
                        pc = (start as i64 + offset) as usize;
                        if pc > code.len() {
                            return None;
                        }
                    }
                }
                0x2c | 0x89 => {
                    let id = self.pop();
                    if self.range == Range::Glyph
                        || id < 0
                        || id >= if op == 0x2c { 65536 } else { 256 }
                    {
                        return None;
                    }
                    let end = self.skip(code, pc, op)?;
                    self.charge(end - pc)?;
                    let k = if op == 0x89 { 65536 + id } else { id };
                    Arc::make_mut(&mut self.definitions).insert(k, Arc::from(&code[pc..end - 1]));
                    pc = end
                }
                0x2d => return (depth > 0).then_some(()),
                0x2a | 0x2b => {
                    let id = self.pop();
                    if !(0..65536).contains(&id) {
                        return None;
                    }
                    let n = if op == 0x2a { self.pop() } else { 1 };
                    self.call(id, n, depth)?
                }
                _ => {
                    if !self.step(op)? {
                        self.call(65536 + op as i64, 1, depth)?
                    }
                }
            }
        }
        Some(())
    }
    fn step(&mut self, op: u8) -> Option<bool> {
        match op {
            0..=5 => {
                let v = if op & 1 == 1 { X } else { Y };
                if op <= 3 {
                    self.gs.proj = v;
                    self.gs.dual = v
                }
                if !(2..=3).contains(&op) {
                    self.gs.free = v
                }
            }
            6..=9 | 0x86 | 0x87 => {
                let i = self.index();
                let j = self.index();
                if let (Some(a), Some(b)) = (
                    self.zones[self.gs.zp[1]].get(j),
                    self.zones[self.gs.zp[2]].get(i),
                ) {
                    let vec = |p: V, perp| {
                        if p == V::default() {
                            X
                        } else if perp {
                            V(-p.1, p.0).unit()
                        } else {
                            p.unit()
                        }
                    };
                    let normal = op & 1 != 0;
                    let original = a.original - b.original;
                    let cur = vec(
                        a.current - b.current,
                        normal && (op < 0x86 || original != V::default()),
                    );
                    if matches!(op, 8 | 9) {
                        self.gs.free = cur
                    } else {
                        self.gs.proj = cur;
                        self.gs.dual = if op >= 0x86 {
                            vec(original, normal)
                        } else {
                            cur
                        }
                    }
                }
            }
            0x0a | 0x0b => {
                let y = self.pop() as i16 as i64;
                let x = self.pop() as i16 as i64;
                if x != 0 || y != 0 {
                    let v = V(x, y).unit();
                    if op == 10 {
                        self.gs.proj = v;
                        self.gs.dual = v
                    } else {
                        self.gs.free = v
                    }
                }
            }
            0x0c | 0x0d => {
                let v = if op == 12 { self.gs.proj } else { self.gs.free };
                self.push(v.0)?;
                self.push(v.1)?
            }
            0x0e => self.gs.free = self.gs.proj,
            0x10..=0x12 => self.gs.rp[(op - 16) as usize] = self.index(),
            0x13..=0x16 => {
                let z = self.index();
                if z <= 1 {
                    if op == 0x16 {
                        self.gs.zp = [z; 3]
                    } else {
                        self.gs.zp[(op - 0x13) as usize] = z
                    }
                }
            }
            0x17 => self.gs.loops = usize::try_from(self.pop()).ok()?.min(65535),
            0x18 | 0x19 | 0x3d | 0x7d | 0x7c | 0x7a => self.gs.round = op,
            0x76 | 0x77 => {
                let select = self.pop();
                self.gs.super_round(op, select)
            }
            0x1a => self.gs.minimum = self.pop(),
            0x1d => self.gs.cut = self.pop(),
            0x1e => self.gs.single_cut = self.pop(),
            0x1f => self.gs.single = fix(self.pop(), self.unit_scale),
            0x4d | 0x4e => self.gs.auto_flip = op == 0x4d,
            0x5e => self.gs.delta_base = self.pop(),
            0x5f => {
                let v = self.pop();
                if !(0..=6).contains(&v) {
                    return None;
                }
                self.gs.delta_shift = v as u32
            }
            0x85 | 0x8d | 0x7e | 0x7f | 0x4f | 0x21 => {
                self.pop();
            }
            0x8e => {
                let sel = self.pop();
                let v = self.pop();
                if self.range == Range::Prep && (1..=3).contains(&sel) {
                    let mask = 1 << (sel - 1);
                    self.gs.control = (self.gs.control & !mask) | if v != 0 { mask } else { 0 }
                }
            }
            0x20 => {
                let v = self.pop();
                self.push(v)?;
                self.push(v)?
            }
            0x22 => self.stack.clear(),
            0x23 | 0x8a => {
                let n = if op == 0x23 { 2 } else { 3 };
                if self.stack.len() < n {
                    self.stack
                        .splice(0..0, std::iter::repeat_n(0, n - self.stack.len()));
                }
                let k = self.stack.len() - n;
                self.stack[k..].rotate_left(1);
            }
            0x24 => self.push(self.stack.len() as i64)?,
            0x25 | 0x26 => {
                let k = self.index();
                let n = self.stack.len();
                if op == 0x25 {
                    self.push(if k > 0 && k <= n {
                        self.stack[n - k]
                    } else {
                        0
                    })?
                } else if k > 0 && k <= n {
                    self.charge(k / 4)?;
                    self.stack[n - k..].rotate_left(1)
                }
            }
            0x42 | 0x44 | 0x70 => {
                let v = self.pop();
                let i = self.index();
                let table = if op == 0x42 {
                    &mut self.storage
                } else {
                    &mut self.cvt
                };
                if let Some(t) = table.get_mut(i) {
                    *t = if op == 0x70 {
                        fix(v, self.unit_scale)
                    } else {
                        v
                    }
                }
            }
            0x43 | 0x45 => {
                let i = self.index();
                let table = if op == 0x43 { &self.storage } else { &self.cvt };
                self.push(table.get(i).copied().unwrap_or(0))?
            }
            0x4b => self.push(if self.gs.proj.1 != 0 {
                self.ppem.1
            } else {
                self.ppem.0
            })?,
            0x4c => self.push(self.ppem.1 * 64)?,
            0x88 => {
                let s = self.pop();
                self.push(if s & 1 != 0 { 40 } else { 0 } | ((s & 0x1c40) << 7))?
            }
            0x50..=0x55 | 0x5a | 0x5b | 0x60..=0x63 | 0x8b | 0x8c => {
                let b = self.pop();
                let a = self.pop();
                let v = match op {
                    0x50 => (a < b) as i64,
                    0x51 => (a <= b) as i64,
                    0x52 => (a > b) as i64,
                    0x53 => (a >= b) as i64,
                    0x54 => (a == b) as i64,
                    0x55 => (a != b) as i64,
                    0x5a => (a != 0 && b != 0) as i64,
                    0x5b => (a != 0 || b != 0) as i64,
                    0x60 => a + b,
                    0x61 => a - b,
                    0x62 => (a * 64).checked_div(b)?,
                    0x63 => muldiv(a, b, 64),
                    0x8b => a.max(b),
                    _ => a.min(b),
                };
                self.push(v)?
            }
            0x56 | 0x57 | 0x5c | 0x64..=0x6b => {
                let a = self.pop();
                let v = match op {
                    0x56 => (self.gs.distance(a) & 127 == 64) as i64,
                    0x57 => (self.gs.distance(a) & 127 == 0) as i64,
                    0x5c => (a == 0) as i64,
                    0x64 => a.abs(),
                    0x65 => -a,
                    0x66 => a & !63,
                    0x67 => (a + 63) & !63,
                    _ => self.gs.distance(a),
                };
                self.push(v)?
            }
            0x6c..=0x6f => (),
            0x0f
            | 0x27
            | 0x29
            | 0x2e..=0x3c
            | 0x3e
            | 0x3f
            | 0x46..=0x4a
            | 0x5d
            | 0x71..=0x75
            | 0x80..=0x82
            | 0xc0..=0xff => self.point_op(op)?,
            _ => return Some(false),
        }
        Some(true)
    }
}
