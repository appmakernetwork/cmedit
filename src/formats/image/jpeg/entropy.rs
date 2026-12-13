//! Byte stuffing, canonical Huffman code lengths, spectral selection and
//! successive approximation for sequential and progressive JPEG scans.
use super::{Result, ZZ, take};

pub(super) struct Bits<'a> {
    pub data: &'a [u8],
    reservoir: u64,
    left: u8,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            reservoir: 0,
            left: 0,
        }
    }
    pub fn finish(self) -> Result<&'a [u8]> {
        if self.left >= 8 {
            return Err("Extra JPEG scan data");
        }
        Ok(self.data)
    }
    pub fn restart(&mut self, index: usize) -> Result<()> {
        if self.left >= 8 {
            return Err("Extra data before JPEG restart");
        }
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
    // Read ahead only through entropy bytes. Leave the marker itself
    // attached to the input, including a restart exactly at scan end.
    #[inline]
    fn fill(&mut self, want: u8) {
        if let Some(chunk) = self.data.first_chunk::<4>()
            && !chunk.contains(&255)
        {
            self.reservoir = (self.reservoir << 32) | u32::from_be_bytes(*chunk) as u64;
            self.left += 32;
            self.data = &self.data[4..];
            return;
        }
        while self.left < want {
            let Some((&byte, rest)) = self.data.split_first() else {
                break;
            };
            self.data = if byte == 255 {
                let Some(tail) = rest.strip_prefix(&[0]) else {
                    break;
                };
                tail
            } else {
                rest
            };
            self.reservoir = (self.reservoir << 8) | byte as u64;
            self.left += 8;
        }
    }
    #[inline]
    fn bit(&mut self) -> Result<u32> {
        self.get(1)
    }
    #[inline]
    fn get(&mut self, n: u8) -> Result<u32> {
        if self.left < n {
            self.fill(n);
            if self.left < n {
                return Err("Unexpected JPEG marker in scan");
            }
        }
        self.left -= n;
        Ok((self.reservoir >> self.left) as u32 & ((1u32 << n) - 1))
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
const LOOK: u8 = 10;
#[derive(Default)]
pub(super) struct Huff {
    start: [u32; 16],
    offset: [usize; 16],
    counts: [u8; 16],
    symbols: Vec<u8>,
    prefix: Vec<u16>,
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
        if count != 0 {
            h.prefix = vec![0; 1 << LOOK];
            for (index, &n) in counts[..LOOK as usize].iter().enumerate() {
                let length = index + 1;
                let copies = 1 << (LOOK as usize - length);
                for j in 0..n as usize {
                    let start = (h.start[index] as usize + j) * copies;
                    let value = h.symbols[h.offset[index] + j] as u16;
                    h.prefix[start..start + copies].fill(((length as u16) << 8) | value);
                }
            }
        }
        Ok(h)
    }
    #[inline]
    fn symbol(&self, b: &mut Bits) -> Result<u8> {
        if b.left < LOOK {
            b.fill(LOOK);
        }
        if b.left >= LOOK && !self.prefix.is_empty() {
            let key = (b.reservoir >> (b.left - LOOK)) as usize & ((1 << LOOK) - 1);
            let e = self.prefix[key];
            if e != 0 {
                b.left -= (e >> 8) as u8;
                return Ok(e as u8);
            }
        }
        self.long_code(b)
    }
    fn long_code(&self, b: &mut Bits) -> Result<u8> {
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
