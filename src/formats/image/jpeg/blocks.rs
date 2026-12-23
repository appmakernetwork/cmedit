//! Coefficients of images with several scans. One allocation holds every
//! component's blocks for a band of MCU rows, so that rendering can release
//! the memory of finished rows while the output raster fills.
use super::{
    Frame, Result, ZZ,
    bands::{self, Raster, Stop, check},
    scans::Row,
};
use std::sync::{Arc, Mutex};

// Not a vector of arrays: a flat one of zeros is known to need no writes.
type Blocks = Vec<i16>;

#[derive(Default)]
pub(super) struct Store {
    bands: Vec<Blocks>,
    /// MCU rows in every band but the last, and in the image.
    rows: usize,
    count: usize,
}

impl Store {
    /// The caller has checked the total number of blocks. Untouched
    /// zeroed pages cost no memory until a scan writes to them.
    pub fn allocate(&mut self, frame: &[super::Component], count: usize) {
        if !self.bands.is_empty() {
            return;
        }
        let row: usize = frame.iter().map(|c| c.cols * c.v).sum();
        // Many bands release memory sooner, but the allocator only returns
        // blocks of a fair size to the system.
        self.rows = count.div_ceil(32).max(2048usize.div_ceil(row)).max(2);
        self.count = count;
        self.bands = (0..count)
            .step_by(self.rows)
            .map(|top| vec![0; 64 * row * self.rows.min(count - top)])
            .collect();
    }
    /// The blocks of every component in every MCU row, for the scans.
    pub fn rows(&mut self, parts: &[super::Component]) -> Vec<Vec<Row<'_>>> {
        let mut rows: Vec<Vec<_>> = parts.iter().map(|_| vec![]).collect();
        let mut left = self.count;
        for band in &mut self.bands {
            let height = self.rows.min(left);
            left -= height;
            let mut rest = band.as_chunks_mut::<64>().0;
            for (c, rows) in parts.iter().zip(&mut rows) {
                let size = c.cols * c.v;
                let (blocks, tail) = rest.split_at_mut(size * height);
                rest = tail;
                rows.extend(blocks.chunks_exact_mut(size).map(Mutex::new));
            }
        }
        rows
    }
}

/// The start of a component's block row within its band.
fn position(parts: &[super::Component], id: usize, row: usize, rows: usize, count: usize) -> usize {
    let c = &parts[id];
    let top = row / c.v / rows * rows;
    let height = rows.min(count - top);
    let before: usize = parts[..id].iter().map(|c| c.cols * c.v * height).sum();
    before + (row - top * c.v) * c.cols
}

pub(super) struct Fill<'a> {
    pub store: Store,
    pub stop: Stop<'a>,
}
impl super::Fill for Fill<'_> {
    /// Transform and convert all rows, in parallel for a large image.
    fn run<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
        self,
        frame: &Frame,
        raster: Raster<'_, T>,
        line: impl Fn() -> L + Sync,
    ) -> Result<()> {
        let Self { store, stop } = self;
        let (rows, count) = (store.rows, store.count);
        let orientation = raster.orientation;
        let ring = frame.ring()?;
        let halo = ring.halo();
        // One ring may be a large part of a file with odd proportions.
        let large = raster.width * raster.height >= 256 * 1024 && ring.samples() <= bands::RING;
        let progressive = frame.progressive;
        // Transform the wanted components of one MCU row of a band.
        let transform = |frame: &mut Frame, blocks: &Blocks, row: usize, wanted: [bool; 4]| {
            let ids = 0..frame.parts.len();
            for (id, _) in ids.zip(wanted).filter(|(_, wanted)| *wanted) {
                let (cols, v) = (frame.parts[id].cols, frame.parts[id].v);
                let start = position(&frame.parts, id, row * v, rows, count);
                let part = &mut frame.parts[id];
                let blocks = &blocks.as_chunks::<64>().0[start..start + cols * v];
                for (i, block) in blocks.iter().enumerate() {
                    let index = row * v * cols + i;
                    if progressive && part.needs_order() {
                        // Successive approximation kept blocks in spectral
                        // order. Match the natural-order quantizer.
                        let mut natural = [0; 64];
                        for (&i, &v) in ZZ.iter().zip(block) {
                            natural[i & 63] = v;
                        }
                        part.store(index, &natural)?;
                    } else {
                        part.store(index, block)?;
                    }
                }
            }
            Ok(())
        };
        let step = frame.v * (8 / frame.den);
        if orientation < 5 {
            let mut blocks: Vec<_> = store.bands.into_iter().map(|b| Some(Arc::new(b))).collect();
            // The neighbours supply a row for vertical filters. Let go of
            // each part once the last band which needs it has been queued.
            let jobs = raster
                .bands(count, rows, step)
                .enumerate()
                .map(move |(i, band)| {
                    let near =
                        [i.checked_sub(1), Some(i), Some(i + 1)].map(|i| blocks.get(i?)?.clone());
                    if let Some(old) = i.checked_sub(1) {
                        blocks[old] = None;
                    }
                    (i, band, near)
                });
            return bands::crew(
                jobs,
                large,
                stop,
                || Ok((ring.ring()?, line())),
                |(index, band, near), (local, line), stop| {
                    let load = |frame: &mut Frame, row: usize, owned: bool| {
                        check(stop)?;
                        let blocks = near[row / rows + 1 - index]
                            .as_ref()
                            .ok_or("Missing JPEG coefficients")?;
                        transform(frame, blocks, row, if owned { [true; 4] } else { halo })
                    };
                    band.paint(local, orientation, count, load, line)
                },
            );
        }
        // An output row of a quarter turn crosses every band, so the whole
        // raster is in use from the start. First exchange the coefficients
        // for samples of at most half their size.
        let row_size: usize = ring.parts.iter().map(|c| c.plane.row_size(c.v)).sum();
        let mut samples: Vec<Vec<u8>> = store.bands.iter().map(|_| vec![]).collect();
        bands::crew(
            store.bands.into_iter().zip(&mut samples).enumerate(),
            large,
            stop,
            || ring.ring(),
            |(index, (blocks, out)), local, stop| {
                let top = index * rows;
                let end = (top + rows).min(count);
                out.reserve_exact(row_size * (end - top));
                for row in top..end {
                    check(stop)?;
                    transform(local, &blocks, row, [true; 4])?;
                    for c in &mut local.parts {
                        out.extend_from_slice(c.plane.mcu(row, c.v));
                    }
                }
                Ok(())
            },
        )?;
        bands::crew(
            raster.bands(count, rows, step),
            large,
            stop,
            || Ok((ring.ring()?, line())),
            |band, (local, line), stop| {
                let load = |frame: &mut Frame, row: usize, _: bool| {
                    check(stop)?;
                    let mut rest = &samples[row / rows][row % rows * row_size..];
                    for c in &mut frame.parts {
                        let dst = c.plane.mcu(row, c.v);
                        let (src, tail) = rest.split_at(dst.len());
                        dst.copy_from_slice(src);
                        rest = tail;
                    }
                    Ok(())
                };
                band.paint(local, orientation, count, load, line)
            },
        )
    }
}
