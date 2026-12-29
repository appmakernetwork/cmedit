//! ISO 18181-1 variable fields. All selectors and payloads are LSB first.
use super::{Bits, Result};

pub fn nbits(n: usize) -> usize {
    (usize::BITS - n.leading_zeros()) as usize
}
pub fn signed(x: usize) -> i32 {
    ((x as u32 >> 1) as i32) ^ -((x & 1) as i32)
}
impl Bits<'_> {
    #[inline]
    pub fn num(&mut self, fields: [(usize, usize); 4]) -> Result<usize> {
        let (offset, bits) = fields[self.get(2)?];
        Ok(offset + self.get(bits)?)
    }
    pub fn choice(&mut self) -> Result<usize> {
        self.num([(0, 0), (1, 0), (2, 4), (18, 6)])
    }
    pub fn long(&mut self) -> Result<u64> {
        match self.get(2)? {
            0 => Ok(0),
            1 => Ok(1 + self.get(4)? as u64),
            2 => Ok(17 + self.get(8)? as u64),
            _ => {
                let mut x = self.get(12)? as u64;
                for shift in (12..=60).step_by(8) {
                    if !self.flag()? {
                        break;
                    }
                    x |= (self.get(if shift == 60 { 4 } else { 8 })? as u64) << shift;
                }
                Ok(x)
            }
        }
    }
    pub fn half(&mut self) -> Result<f32> {
        let v = self.get(16)?;
        let m = v & 1023;
        let e = (v >> 10) & 31;
        let x = match e {
            31 => return Err("JPEG XL non-finite half"),
            0 => m as f32 / 16777216.,
            _ => f32::from_bits(((e as u32 + 112) << 23) | ((m as u32) << 13)),
        };
        Ok(if v & 0x8000 != 0 { -x } else { x })
    }
    pub fn align(&mut self) -> Result<()> {
        self.skip(self.pos.wrapping_neg() & 7)
    }
}

pub(super) fn extensions(b: &mut Bits<'_>) -> Result<()> {
    let flags = b.long()?;
    let mut total = 0u64;
    for _ in 0..flags.count_ones() {
        total = total
            .checked_add(b.long()?)
            .ok_or("JPEG XL extension length overflow")?;
    }
    b.skip(usize::try_from(total).map_err(|_| "JPEG XL extension too long")?)
}
