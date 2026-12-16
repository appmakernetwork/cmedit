//! Bounded read-only recovery for display. No document image, encoder,
//! coefficient or raw-sample interface uses a padded entropy stream.
use super::{Frame, Result, Target, parse_as, scaled, transform};
use crate::formats::image::Viewed;

pub(super) const SCANS: usize = 1000;
const VISITS: u64 = 64;
const WARNING: &str = "Recovered JPEG — incomplete scan data";

pub(crate) fn view(bytes: &[u8], den: usize, stop: &(dyn Fn() -> bool + Sync)) -> Result<Viewed> {
    match scaled(bytes, den, stop) {
        Ok(image) => Ok(Viewed {
            image,
            warning: None,
        }),
        Err(
            "Invalid JPEG Huffman code"
            | "Unexpected JPEG marker in scan"
            | "Invalid JPEG scan header",
        ) => {
            let (frame, meta) = parse_as(bytes, den, Target::Recover(stop))?;
            let image = transform::display(frame, meta, stop)?;
            Ok(Viewed {
                image,
                warning: Some(WARNING),
            })
        }
        Err(reason) => Err(reason),
    }
}

/// Bound block visits *before* allocating coefficient planes. Count every
/// reachable SOS marker, including zero-length scans. No selector can charge
/// or decode a component twice in the same scan. The coefficient-work guard
/// in Frame::scan also applies during reconstruction.
pub(super) fn preflight(frame: &Frame, bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<()> {
    let blocks = frame
        .parts
        .iter()
        .map(|c| (c.cols * c.rows) as u64)
        .sum::<u64>();
    let mut left = VISITS * blocks + 1_000_000;
    let mut count = 0;
    let mut pos = 0;
    while pos < bytes.len() {
        if stop() {
            return Err("Image decoding cancelled");
        }
        let end = (pos + 65536).min(bytes.len());
        let Some(offset) = bytes[pos..end].iter().position(|&x| x == 255) else {
            pos = end;
            continue;
        };
        pos += offset + 1;
        if bytes.get(pos) != Some(&0xda) {
            continue;
        }
        count += 1;
        if count > SCANS {
            return Err("Too many JPEG scans");
        }
        let Some(&n) = bytes.get(pos + 3) else {
            return Err("Truncated JPEG scan header");
        };
        let mut used = [false; 4];
        let mut visits = 0u64;
        for i in 0..usize::from(n.min(4)) {
            let Some(&id) = bytes.get(pos + 4 + 2 * i) else {
                return Err("Truncated JPEG scan header");
            };
            if let Some((index, c)) = frame
                .parts
                .iter()
                .enumerate()
                .find(|(j, c)| !used[*j] && c.id == id)
            {
                used[index] = true;
                visits += if n == 1 {
                    (c.width.div_ceil(8) * c.height.div_ceil(8)) as u64
                } else {
                    (c.cols * c.rows) as u64
                };
            }
        }
        left = left
            .checked_sub(visits)
            .ok_or("JPEG scan work limit exceeded")?;
    }
    Ok(())
}
