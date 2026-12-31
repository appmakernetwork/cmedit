//! Overlap the serial Huffman walk with independent strips of IDCT and
//! display conversion. A strip borrows its final output rows directly.
//! Sharing one coefficient row at either edge is enough for the vertical
//! chroma filter. Rendezvous channels put a hard limit on outstanding work.
use super::{
    Frame, Result, Scan,
    bands::{Band, Raster, check},
    entropy::{Band as Spectrum, Bits},
};
use std::{
    sync::{Arc, mpsc},
    thread,
};

type Blocks = Arc<Vec<[i16; 64]>>;

/// A band of output with the coefficients of its rows and neighbours.
struct Strip<'a, T> {
    band: Band<'a, T>,
    start: usize,
    rows: Vec<Blocks>,
}

pub(super) fn stream<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
    frame: &Frame,
    info: Scan<'_>,
    input: &mut &[u8],
    raster: Raster<'_, T>,
    stop: &dyn Fn() -> bool,
    line: impl Fn() -> L + Sync,
) -> Result<bool> {
    let (scan, restart) = (info.order, info.restart);
    let large = frame.width * frame.height >= 512 * 1024;
    #[cfg(test)]
    let large = large || super::super::parallel::OVERRIDE.get().is_some();
    if !large || frame.den == 8 {
        return Ok(false);
    }
    let (cols, count) = (info.cols, info.rows);
    let per_mcu: usize = frame.parts.iter().map(|c| c.h * c.v).sum();
    let per_row = cols * per_mcu;
    if count < 8 || per_row > 4096 {
        return Ok(false);
    }
    let cores = thread::available_parallelism().map_or(1, |n| n.get());
    #[cfg(test)]
    let cores = super::super::parallel::OVERRIDE.get().unwrap_or(cores);
    let workers = cores.saturating_sub(1).min(3);
    if workers == 0 {
        return Ok(false);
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
    let orientation = raster.orientation;
    let step = frame.v * (8 / frame.den);
    let stripe = (8192 / per_row).clamp(2, 8);
    let ring = frame.ring()?;
    let halo = ring.halo();
    let order = &order[..];
    let line = &line;
    let processed = thread::scope(|scope| -> Result<bool> {
        let mut channels = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..workers {
            let (tx, rx) = mpsc::sync_channel::<Strip<'_, T>>(0);
            // Each worker gets its own three-row ring, and no persistent
            // coefficients.
            let mut local = ring.ring()?;
            let result =
                super::super::parallel::row_worker().spawn_scoped(scope, move || -> Result<()> {
                    let mut line = line();
                    for Strip { band, start, rows } in rx {
                        let load = |frame: &mut Frame, row: usize, owned: bool| {
                            for (&(id, x), block) in order.iter().zip(rows[row - start].iter()) {
                                if owned || halo[id] {
                                    let c = &mut frame.parts[id];
                                    c.store(row * c.v * c.cols + x, block)?;
                                }
                            }
                            Ok(())
                        };
                        band.paint(&mut local, orientation, count, load, &mut line)?;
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
        let mut read = |y: usize| -> Result<Blocks> {
            let mut coefficients = vec![[0; 64]; per_row];
            for (x, unit) in coefficients.chunks_exact_mut(per_mcu).enumerate() {
                let n = y * cols + x;
                if n.is_multiple_of(512) {
                    check(stop)?;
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
                        Spectrum::SEQUENTIAL.block(
                            &mut bits,
                            block,
                            &mut pred[id],
                            &mut eob,
                            dc,
                            ac,
                        )?;
                    }
                    offset = end;
                }
            }
            Ok(Arc::new(coefficients))
        };
        let mut previous = None;
        let mut lookahead = None;
        // Rotated images need no second raster and no writes shared
        // between workers.
        let bands = raster.bands(count, stripe, step);
        for (k, band) in bands.enumerate() {
            check(stop)?;
            let (top, end) = (band.top, band.end);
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
            let job = Strip {
                band,
                start: top.saturating_sub(1),
                rows,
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
    Ok(processed)
}
