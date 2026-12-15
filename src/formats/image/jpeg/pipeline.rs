//! Overlap the serial Huffman walk with independent strips of IDCT and
//! display conversion. A strip borrows its final output rows directly.
//! Sharing one coefficient row at either edge is enough for the vertical
//! chroma filter. Rendezvous channels put a hard limit on outstanding work.
use super::{Band, Bits, Frame, Huff, Metadata, Output, Result, transform::Colour};
use std::{
    sync::{Arc, mpsc},
    thread,
};

type Blocks = Arc<Vec<[i16; 64]>>;
type Order<'a> = (usize, &'a Huff, &'a Huff);

struct Strip<'a> {
    top: usize,
    start: usize,
    rows: Vec<Blocks>,
    dst: Vec<&'a mut [[u8; 4]]>,
    height: usize,
    orientation: u8,
}

fn reconstruct(
    frame: &mut Frame,
    order: &[(usize, usize)],
    writer: &mut Colour,
    mut strip: Strip<'_>,
    scratch: &mut [[u8; 4]],
) -> Result<()> {
    let step = frame.v * (8 / frame.den);
    let w = frame.width.div_ceil(frame.den);
    let height = strip.height;
    let mut draw = |frame: &Frame, y: usize| {
        let sy = strip.top * step + y;
        let dy = if matches!(strip.orientation, 3 | 4 | 6 | 7) {
            height - 1 - y
        } else {
            y
        };
        if strip.orientation < 5 {
            let line = &mut strip.dst[0][dy * w..(dy + 1) * w];
            writer.draw(frame, sy, line);
            if matches!(strip.orientation, 2 | 3) {
                line.reverse();
            }
        } else {
            writer.draw(frame, sy, scratch);
            for (col, px) in strip.dst.iter_mut().zip(scratch.iter()) {
                col[dy] = *px;
            }
        }
    };
    let bottom = strip.top + height.div_ceil(step);
    let halo = frame.rows(0).map(|r| r.vertical());
    for (i, coefficients) in strip.rows.iter().enumerate() {
        let row = i + strip.start;
        let outside = row < strip.top || row >= bottom;
        for (&(id, x), block) in order.iter().zip(coefficients.iter()) {
            if !outside || halo[id] {
                let c = &mut frame.parts[id];
                c.store(row * c.v * c.cols + x, block)?;
            }
        }
        if row <= strip.top {
            continue;
        }
        let start = (row - 1 - strip.top) * step;
        for y in start..(start + step).min(height) {
            draw(frame, y);
        }
    }
    // At the bottom of the image the filter replicates the last row.
    if strip.start + strip.rows.len() == bottom {
        for y in (bottom - strip.top - 1) * step..height {
            draw(frame, y);
        }
    }
    Ok(())
}

pub(super) fn stream(
    frame: &Frame,
    meta: Metadata,
    scan: &[Order<'_>],
    restart: usize,
    input: &mut &[u8],
    stop: &dyn Fn() -> bool,
) -> Result<Option<super::Image>> {
    let large = frame.width * frame.height >= 512 * 1024;
    #[cfg(test)]
    let large = large || super::super::parallel::OVERRIDE.get().is_some();
    if scan.len() != 3 || !large || frame.den == 8 {
        return Ok(None);
    }
    let cols = frame.width.div_ceil(8 * frame.h);
    let count = frame.height.div_ceil(8 * frame.v);
    let per_mcu: usize = frame.parts.iter().map(|c| c.h * c.v).sum();
    let per_row = cols * per_mcu;
    if count < 8 || per_row > 4096 {
        return Ok(None);
    }
    let cores = thread::available_parallelism().map_or(1, |n| n.get());
    #[cfg(test)]
    let cores = super::super::parallel::OVERRIDE.get().unwrap_or(cores);
    let workers = cores.saturating_sub(1).min(3);
    if workers == 0 {
        return Ok(None);
    }
    let mut order = Vec::with_capacity(per_row);
    for col in 0..cols {
        for &(id, _, _) in scan {
            let c = &frame.parts[id];
            for y in 0..c.v {
                for x in 0..c.h {
                    order.push((id, y * c.cols + col * c.h + x));
                }
            }
        }
    }
    let mut output = Output::new(frame, meta);
    let width = frame.width.div_ceil(frame.den);
    let height = frame.height.div_ceil(frame.den);
    let orientation = meta.orientation;
    let step = frame.v * (8 / frame.den);
    let stripe = (8192 / per_row).clamp(2, 8);
    let rgb = output.rgb();
    let order = &order[..];
    let processed = thread::scope(|scope| -> Result<bool> {
        let mut channels = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..workers {
            let (tx, rx) = mpsc::sync_channel::<Strip<'_>>(0);
            // The frame has only descriptors at this point. Each worker
            // gets its own three-row ring, and no persistent coefficients.
            let mut local = Frame {
                width: frame.width,
                height: frame.height,
                h: frame.h,
                v: frame.v,
                den: frame.den,
                progressive: false,
                work: 0,
                parts: frame.parts.clone(),
                streamed: None,
            };
            local.prepare(true)?;
            let result = thread::Builder::new().spawn_scoped(scope, move || -> Result<()> {
                let mut writer = Colour::new(width, rgb);
                let mut scratch = vec![[0; 4]; width];
                for strip in rx {
                    reconstruct(&mut local, order, &mut writer, strip, &mut scratch)?;
                }
                Ok(())
            });
            let Ok(handle) = result else {
                break;
            };
            handles.push(handle);
            channels.push(tx);
        }
        if channels.is_empty() {
            return Ok(false);
        }
        let mut bits = Bits::new(input);
        let mut pred = [0; 4];
        let mut eob = 0;
        let band = Band {
            first: 0,
            last: 63,
            low: 0,
            high: 0,
        };
        let mut read = |y: usize| -> Result<Blocks> {
            let mut coefficients = vec![[0; 64]; per_row];
            for (x, unit) in coefficients.chunks_exact_mut(per_mcu).enumerate() {
                let n = y * cols + x;
                if n.is_multiple_of(512) && stop() {
                    return Err("Image decoding cancelled");
                }
                if restart != 0 && n != 0 && n.is_multiple_of(restart) {
                    bits.restart(n / restart - 1)?;
                    pred = [0; 4];
                    eob = 0;
                }
                let mut offset = 0;
                for &(id, dc, ac) in scan {
                    let c = &frame.parts[id];
                    let end = offset + c.h * c.v;
                    for block in &mut unit[offset..end] {
                        band.block(&mut bits, block, &mut pred[id], &mut eob, dc, ac)?;
                    }
                    offset = end;
                }
            }
            Ok(Arc::new(coefficients))
        };
        let mut previous = None;
        let mut lookahead = None;
        // Tear off disjoint complete rows for orientations 1-4 or
        // disjoint column intervals for turns. Rotated images need no
        // second raster and no writes shared between workers.
        let mut remaining: Vec<_> = if orientation < 5 {
            vec![output.image.pixels.as_mut_slice()]
        } else {
            output.image.pixels.chunks_mut(height).collect()
        };
        if matches!(orientation, 7 | 8) {
            remaining.reverse();
        }
        for k in 0..count.div_ceil(stripe) {
            if stop() {
                return Err("Image decoding cancelled");
            }
            let top = k * stripe;
            let end = (top + stripe).min(count);
            let mut rows = Vec::with_capacity(stripe + 2);
            if let Some(p) = previous.take() {
                rows.push(p);
            }
            for y in top..end {
                rows.push(if let Some(a) = lookahead.take() {
                    a
                } else {
                    read(y)?
                });
            }
            previous = rows.last().cloned();
            if end < count {
                let row = read(end)?;
                rows.push(row.clone());
                lookahead = Some(row);
            }
            let lines = (height - top * step).min(stripe * step);
            let length = if orientation < 5 {
                lines * width
            } else {
                lines
            };
            let dst = remaining
                .iter_mut()
                .map(|slot| {
                    let tail = std::mem::take(slot);
                    let (part, rest) = if matches!(orientation, 3 | 4 | 6 | 7) {
                        let (a, b) = tail.split_at_mut(tail.len() - length);
                        (b, a)
                    } else {
                        tail.split_at_mut(length)
                    };
                    *slot = rest;
                    part
                })
                .collect();
            let job = Strip {
                orientation,
                height: lines,
                top,
                start: top.saturating_sub(1),
                rows,
                dst,
            };
            channels[k % channels.len()]
                .send(job)
                .map_err(|_| "JPEG worker stopped")?;
        }
        *input = bits.finish()?;
        drop(channels);
        for handle in handles {
            handle.join().map_err(|_| "JPEG worker stopped")??;
        }
        Ok(true)
    })?;
    #[cfg(test)]
    if processed {
        super::super::original_bands::STREAMED.set(true);
    }
    Ok(processed.then_some(output.image))
}
