//! Byte stuffing, canonical Huffman code lengths, spectral selection and
//! successive approximation for sequential and progressive JPEG scans.
use super::{Result, ZZ, take};

pub(super) struct Bits<'a> {
    pub data: &'a [u8],
    byte: u8,
    left: u8,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte: 0,
            left: 0,
        }
    }
    pub fn restart(&mut self, index: usize) -> Result<()> {
        self.left = 0;
        if take(&mut self.data, 1)?[0] != 255 {
            return Err("Missing JPEG restart");
        }
        while self.data.first() == Some(&255) {
            self.data = &self.data[1..]
        }
        if take(&mut self.data, 1)?[0] != 0xd0 + (index % 8) as u8 {
            return Err("Wrong JPEG restart marker");
        }
        Ok(())
    }
    fn bit(&mut self) -> Result<u32> {
        if self.left == 0 {
            self.byte = take(&mut self.data, 1)?[0];
            if self.byte == 255 && take(&mut self.data, 1)?[0] != 0 {
                return Err("Unexpected JPEG marker in scan");
            }
            self.left = 8;
        }
        self.left -= 1;
        Ok((self.byte >> self.left & 1) as u32)
    }
    fn get(&mut self, n: u8) -> Result<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit()?
        }
        Ok(v)
    }
    fn delta(&mut self, n: u8) -> Result<i32> {
        if n == 0 {
            return Ok(0);
        }
        if n > 11 {
            return Err("Oversize JPEG coefficient");
        }
        let bits = self.get(n)? as i32;
        Ok(if bits < (1 << (n - 1)) {
            bits + 1 - (1 << n)
        } else {
            bits
        })
    }
}
#[derive(Default)]
pub(super) struct Huff {
    start: [u32; 16],
    offset: [usize; 16],
    counts: [u8; 16],
    symbols: Vec<u8>,
}
impl Huff {
    pub fn parse(data: &mut &[u8]) -> Result<Self> {
        let counts: [u8; 16] = take(data, 16)?.try_into().unwrap();
        let mut h = Self {
            counts,
            ..Default::default()
        };
        let (mut code, mut count) = (0, 0usize);
        for (i, &n) in counts.iter().enumerate() {
            h.start[i] = code;
            h.offset[i] = count;
            count += n as usize;
            code += n as u32;
            if code > (1 << (i + 1)) || count > 256 {
                return Err("Oversubscribed JPEG Huffman table");
            }
            code *= 2;
        }
        h.symbols = take(data, count)?.to_vec();
        Ok(h)
    }
    fn symbol(&self, b: &mut Bits) -> Result<u8> {
        let mut code = 0;
        for i in 0..16 {
            code = (code << 1) | b.bit()?;
            let index = code.wrapping_sub(self.start[i]);
            if index < self.counts[i] as u32 {
                return Ok(self.symbols[self.offset[i] + index as usize]);
            }
        }
        Err("Invalid JPEG Huffman code")
    }
}
#[derive(Clone, Copy)]
pub(super) struct Band {
    pub first: usize,
    pub last: usize,
    pub high: u8,
    pub low: u8,
}
fn refine(b: &mut Bits, c: &mut i16, bit: i16) -> Result<()> {
    if b.bit()? != 0 && *c & bit == 0 {
        *c = c
            .checked_add(if *c < 0 { -bit } else { bit })
            .ok_or("JPEG coefficient overflow")?;
    }
    Ok(())
}
impl Band {
    pub fn block(
        self,
        b: &mut Bits,
        c: &mut [i16; 64],
        pred: &mut i32,
        eob: &mut usize,
        dc: &Huff,
        ac: &Huff,
    ) -> Result<()> {
        let bit = 1i16 << self.low;
        if self.first == 0 {
            if self.high == 0 {
                let n = dc.symbol(b)?;
                *pred = pred.checked_add(b.delta(n)?).ok_or("JPEG DC overflow")?;
                c[0] = i16::try_from((*pred as i64) << self.low)
                    .map_err(|_| "Excessive JPEG DC value")?;
            } else if b.bit()? != 0 {
                c[0] |= bit
            }
            if self.last == 0 {
                return Ok(());
            }
        }
        let mut k = self.first.max(1);
        while *eob == 0 && k <= self.last {
            let sym = ac.symbol(b)?;
            let (mut skip, size) = (sym >> 4, sym & 15);
            if size == 0 && skip != 15 {
                *eob = (1usize << skip) + b.get(skip)? as usize;
                break;
            }
            if self.high == 0 {
                k += skip as usize;
                if k > self.last {
                    return Err("JPEG AC run exceeds block");
                }
                if size != 0 {
                    let val = b.delta(size)?;
                    c[ZZ[k]] =
                        i16::try_from(val << self.low).map_err(|_| "Excessive JPEG AC value")?;
                }
                k += 1;
            } else {
                let new = match size {
                    0 => 0,
                    1 => {
                        if b.bit()? == 0 {
                            -bit
                        } else {
                            bit
                        }
                    }
                    _ => return Err("Bad JPEG refinement"),
                };
                loop {
                    if k > self.last {
                        return Err("Invalid JPEG refinement run");
                    }
                    let p = &mut c[ZZ[k]];
                    k += 1;
                    if *p != 0 {
                        refine(b, p, bit)?
                    } else if skip > 0 {
                        skip -= 1
                    } else {
                        *p = new;
                        break;
                    }
                }
            }
        }
        if *eob > 0 {
            *eob -= 1;
            if self.high > 0 {
                for &index in &ZZ[k..=self.last] {
                    if c[index] != 0 {
                        refine(b, &mut c[index], bit)?
                    }
                }
            }
        }
        Ok(())
    }
}
