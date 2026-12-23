//! Read the scans of a progressive or multi-scan image into its stored
//! coefficients. A later scan may refine what an earlier one left behind,
//! but only within the same block. So several scans can run at once, each
//! following the ones it depends on by at least one row of MCUs.
use super::{
    Component, Frame, Result, Scan,
    bands::{self, Stop, check},
    entropy::{Band, Bits, Huff},
};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

pub(super) type Row<'a> = Mutex<&'a mut [[i16; 64]]>;

/// A scan whose header has been checked, with tables that later markers
/// may already have replaced. The data end at the next marker.
pub(super) struct Pending<'a> {
    pub order: Vec<(usize, Arc<Huff>, Arc<Huff>)>,
    pub band: Band,
    pub cols: usize,
    pub rows: usize,
    pub restart: usize,
    pub data: &'a [u8],
}

struct Reader<'a, 's> {
    scan: Scan<'s>,
    bits: Bits<'a>,
    pred: [i32; 4],
    eob: usize,
}

impl<'a, 's> Reader<'a, 's> {
    fn new(scan: Scan<'s>, data: &'a [u8]) -> Self {
        let mut bits = Bits::new(data);
        bits.recover = scan.recover;
        Self {
            scan,
            bits,
            pred: [0; 4],
            eob: 0,
        }
    }
    /// Rows of MCUs of the image touched by the scan. A lone component
    /// may not reach the padding of the last one.
    fn count(&self, parts: &[Component]) -> usize {
        match self.scan.order {
            [(id, _, _)] => self.scan.rows.div_ceil(parts[*id].v),
            _ => self.scan.rows,
        }
    }
    fn row(
        &mut self,
        parts: &[Component],
        rows: &[Vec<Row<'_>>],
        row: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        let Self {
            scan,
            bits,
            pred,
            eob,
        } = self;
        let lock = |id: usize| -> MutexGuard<'_, &mut [[i16; 64]]> {
            // A panic is passed on when the threads are joined.
            rows[id][row].lock().unwrap_or_else(|e| e.into_inner())
        };
        if let &[(id, dc, ac)] = scan.order {
            let Component { v, cols, .. } = parts[id];
            let mut blocks = lock(id);
            let lines = blocks.chunks_exact_mut(cols).enumerate();
            for (dy, line) in lines.take(scan.rows - row * v) {
                let first = (row * v + dy) * scan.cols;
                for (col, block) in line[..scan.cols].iter_mut().enumerate() {
                    scan.begin(first + col, bits, pred, eob, stop)?;
                    scan.band.block(bits, block, &mut pred[id], eob, dc, ac)?;
                }
            }
            return Ok(());
        }
        // Two scans which share a component here never reach the same row
        // together, as both hold its DC levels. The order of locking does
        // not matter.
        let mut lines: Vec<_> = scan.order.iter().map(|&(id, _, _)| lock(id)).collect();
        for col in 0..scan.cols {
            scan.begin(row * scan.cols + col, bits, pred, eob, stop)?;
            for (&(id, dc, ac), line) in scan.order.iter().zip(&mut lines) {
                let Component { h, v, cols, .. } = parts[id];
                for dy in 0..v {
                    for block in &mut line[dy * cols + col * h..][..h] {
                        scan.band.block(bits, block, &mut pred[id], eob, dc, ac)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Read one scan now and move the data past it.
pub(super) fn read(
    frame: &mut Frame,
    scan: Scan<'_>,
    data: &mut &[u8],
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    let rows = frame.store.rows(&frame.parts);
    let mut reader = Reader::new(scan, data);
    for row in 0..reader.count(&frame.parts) {
        reader.row(&frame.parts, &rows, row, stop)?;
    }
    *data = reader.bits.finish()?;
    Ok(())
}

/// Rows finished by each scan. A failed scan releases those waiting.
struct Progress {
    rows: Mutex<(Vec<usize>, bool)>,
    changed: Condvar,
}
struct Turn<'a> {
    progress: &'a Progress,
    index: usize,
    complete: bool,
}
impl Turn<'_> {
    fn reach(&self, row: usize) {
        let mut state = self.progress.rows.lock().unwrap_or_else(|e| e.into_inner());
        state.0[self.index] = row;
        self.progress.changed.notify_all();
    }
    /// Wait for earlier scans to reach this row, polling @stop@ meanwhile:
    /// on the calling thread it is the only check of the caller's stop.
    fn wait(&self, earlier: &[usize], row: usize, stop: &dyn Fn() -> bool) -> Result<()> {
        let mut state = self.progress.rows.lock().unwrap_or_else(|e| e.into_inner());
        while !state.1 && earlier.iter().any(|&i| state.0[i] <= row) {
            state = self
                .progress
                .changed
                .wait_timeout(state, bands::POLL)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if stop() {
                return Err(bands::CANCELLED);
            }
        }
        if state.1 {
            return Err("Earlier JPEG scan failed");
        }
        Ok(())
    }
}
impl Drop for Turn<'_> {
    // This also runs when the thread panics.
    fn drop(&mut self) {
        if !self.complete {
            let mut state = self.progress.rows.lock().unwrap_or_else(|e| e.into_inner());
            state.1 = true;
            self.progress.changed.notify_all();
        }
    }
}

/// The order in which threads take the scans. Each comes after all those
/// it depends on, so it can only ever wait for scans which have finished or
/// are being read. Otherwise prefer the start of the longest chain.
fn schedule(earlier: &[Vec<usize>], mut length: Vec<usize>) -> Vec<usize> {
    for index in (0..earlier.len()).rev() {
        let own = length[index];
        // A chain through this scan ends with one that depends on it.
        let after = (index + 1..earlier.len())
            .filter(|&i| earlier[i].contains(&index))
            .map(|i| length[i])
            .max();
        length[index] = own + after.unwrap_or(0);
    }
    let mut order: Vec<usize> = vec![];
    let mut left: Vec<_> = (0..earlier.len()).collect();
    while let Some(at) = (0..left.len())
        .filter(|&at| earlier[left[at]].iter().all(|i| order.contains(i)))
        .max_by_key(|&at| (length[left[at]], std::cmp::Reverse(left[at])))
    {
        order.push(left.remove(at));
    }
    order
}

/// Read all scans together.
pub(super) fn together(frame: &mut Frame, scans: &[Pending<'_>], stop: Stop<'_>) -> Result<()> {
    let parts = &frame.parts;
    let rows = frame.store.rows(parts);
    let earlier: Vec<Vec<usize>> = (0..scans.len())
        .map(|index| {
            let b = &scans[index];
            let depends = |a: &Pending<'_>| {
                a.band.first <= b.band.last
                    && b.band.first <= a.band.last
                    && a.order.iter().any(|x| b.order.iter().any(|y| x.0 == y.0))
            };
            (0..index).filter(|&i| depends(&scans[i])).collect()
        })
        .collect();
    let order = schedule(&earlier, scans.iter().map(|s| s.data.len()).collect());
    let progress = Progress {
        rows: Mutex::new((vec![0; scans.len()], false)),
        changed: Condvar::new(),
    };
    bands::crew(
        order.into_iter(),
        true,
        stop,
        || Ok(()),
        |index, _, stop| {
            let pending = &scans[index];
            let mut turn = Turn {
                progress: &progress,
                index,
                complete: false,
            };
            let order: Vec<_> = pending
                .order
                .iter()
                .map(|(id, dc, ac)| (*id, &**dc, &**ac))
                .collect();
            let scan = Scan {
                recover: false,
                order: &order,
                band: pending.band,
                cols: pending.cols,
                rows: pending.rows,
                restart: pending.restart,
            };
            let mut reader = Reader::new(scan, pending.data);
            for row in 0..reader.count(parts) {
                turn.wait(&earlier[index], row, stop)?;
                reader.row(parts, &rows, row, stop)?;
                turn.reach(row + 1);
            }
            if !reader.bits.finish()?.is_empty() {
                return Err("Extra JPEG scan data");
            }
            turn.reach(usize::MAX);
            turn.complete = true;
            check(stop)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::schedule;

    #[test]
    fn scans_are_taken_after_their_sources_and_long_chains_first() {
        // The usual progressive script for one luma and two chroma planes.
        let earlier = [
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![1, 4],
            vec![0],
            vec![2],
            vec![3],
            vec![1, 4, 5],
        ];
        let order = schedule(&earlier, vec![5, 12, 1, 2, 4, 9, 1, 1, 1, 14]);
        assert_eq!(order, [1, 4, 5, 9, 0, 3, 2, 6, 7, 8]);
        assert!(schedule(&[], vec![]).is_empty());
        let chain: Vec<Vec<_>> = (0..128).map(|i| (0..i).collect()).collect();
        assert!(schedule(&chain, vec![0; 128]).into_iter().eq(0..128));
    }
}
