//! Horizontal bands of a decode, shared between at most four threads.
//! Each thread owns one small ring of component samples and writes output
//! rows directly to their final place. A band repeats the inverse
//! transform of one MCU row at either edge when a chroma filter needs it.
use super::{super::parallel, Frame, Result};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Duration,
};

pub(super) const CANCELLED: &str = "Image decoding cancelled";

/// Samples each thread may hold when several share a decode.
pub(super) const RING: usize = 4 * 1024 * 1024;

/// How often a calling thread that is waiting for others polls the caller.
pub(super) const POLL: Duration = Duration::from_millis(1);

/// Only display decodes may poll the caller from several threads. The
/// others poll on the calling thread and share its answer, including while
/// that thread waits for the helpers to finish.
#[derive(Clone, Copy)]
pub(super) struct Stop<'a> {
    pub here: &'a dyn Fn() -> bool,
    pub shared: Option<&'a (dyn Fn() -> bool + Sync)>,
}

/// Run every job once. The calling thread takes part, and drains the queue
/// alone if no helper can be started. Report the failure of the earliest
/// job that failed.
pub(super) fn crew<J: Send, S>(
    jobs: impl ExactSizeIterator<Item = J> + Send,
    large: bool,
    stop: Stop<'_>,
    init: impl Fn() -> Result<S> + Sync,
    work: impl Fn(J, &mut S, &dyn Fn() -> bool) -> Result<()> + Sync,
) -> Result<()> {
    let workers = if large {
        parallel::cores().min(jobs.len())
    } else {
        1
    };
    let queue = Mutex::new((jobs.enumerate(), None));
    // A thread halted by the failure of another reports a cancellation
    // too. Keep that apart from one requested by the caller.
    let halted = AtomicBool::new(false);
    let cancelled = AtomicBool::new(false);
    let fail = |index: usize, reason: &'static str| {
        halted.store(true, Relaxed);
        if reason == CANCELLED {
            return;
        }
        let mut q = queue.lock().unwrap();
        if q.1.is_none_or(|(old, _)| index < old) {
            q.1 = Some((index, reason));
        }
    };
    let run = |poll: &dyn Fn() -> bool| {
        let poll = || {
            if poll() {
                cancelled.store(true, Relaxed);
                halted.store(true, Relaxed);
            }
            halted.load(Relaxed)
        };
        let mut state = None;
        loop {
            let (index, job) = {
                let mut q = queue.lock().unwrap();
                if halted.load(Relaxed) {
                    return;
                }
                let Some(job) = q.0.next() else {
                    return;
                };
                job
            };
            // Start no scratch storage for a thread that finds no work.
            let result = match &mut state {
                Some(state) => work(job, state, &poll),
                empty => init().and_then(|s| work(job, empty.insert(s), &poll)),
            };
            if let Err(reason) = result {
                return fail(index, reason);
            }
        }
    };
    // Each helper reports its end, also when it panics.
    struct Done(mpsc::Sender<()>);
    impl Drop for Done {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (done, ended) = mpsc::channel();
    thread::scope(|scope| {
        let helpers: Vec<_> = (1..workers)
            .map_while(|_| {
                let run = &run;
                let done = Done(done.clone());
                let helper = move || {
                    let _done = done;
                    run(&|| stop.shared.is_some_and(|f| f()))
                };
                thread::Builder::new().spawn_scoped(scope, helper).ok()
            })
            .collect();
        drop(done);
        run(stop.here);
        // The queue may be empty while helpers still read long jobs. Keep
        // polling the caller for them, since they cannot.
        let mut left = helpers.len();
        while left > 0 {
            match ended.recv_timeout(POLL) {
                Ok(()) => left -= 1,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !halted.load(Relaxed) && (stop.here)() {
                        cancelled.store(true, Relaxed);
                        halted.store(true, Relaxed);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        for helper in helpers {
            if let Err(panic) = helper.join() {
                std::panic::resume_unwind(panic);
            }
        }
    });
    match queue.into_inner().unwrap().1 {
        _ if cancelled.into_inner() => Err(CANCELLED),
        Some((_, reason)) => Err(reason),
        // A job may hand on a cancellation it found by other means.
        None if halted.into_inner() => Err(CANCELLED),
        None => Ok(()),
    }
}

/// Output rows top..end in MCU rows, as one slice for upright images and
/// one interval of every output row for quarter turns.
pub(super) struct Band<'a, T> {
    pub top: usize,
    pub end: usize,
    lines: usize,
    dst: Vec<&'a mut [T]>,
}

/// The final raster and the way in which source rows are stored in it.
pub(super) struct Raster<'a, T> {
    pub pixels: &'a mut [T],
    pub width: usize,
    pub height: usize,
    pub orientation: u8,
}

impl<'a, T> Raster<'a, T> {
    pub fn again(&mut self) -> Raster<'_, T> {
        Raster {
            pixels: self.pixels,
            ..*self
        }
    }
    /// Tear off disjoint bands of `rows` MCU rows, `step` lines each. Make
    /// them on demand, as a quarter turn needs one slice per column.
    pub fn bands(
        self,
        count: usize,
        rows: usize,
        step: usize,
    ) -> impl ExactSizeIterator<Item = Band<'a, T>> + Send
    where
        T: Send,
    {
        let turned = self.orientation >= 5;
        let mut rest: Vec<_> = if turned {
            self.pixels.chunks_mut(self.height).collect()
        } else {
            vec![self.pixels]
        };
        if matches!(self.orientation, 7 | 8) {
            rest.reverse();
        }
        let backwards = matches!(self.orientation, 3 | 4 | 6 | 7);
        (0..count).step_by(rows).map(move |top| {
            let lines = (self.height - top * step).min(rows * step);
            let length = if turned { lines } else { lines * self.width };
            let dst = rest
                .iter_mut()
                .map(|slot| {
                    let tail = std::mem::take(slot);
                    let (part, rest) = if backwards {
                        let (a, b) = tail.split_at_mut(tail.len() - length);
                        (b, a)
                    } else {
                        tail.split_at_mut(length)
                    };
                    *slot = rest;
                    part
                })
                .collect();
            Band {
                top,
                end: (top + rows).min(count),
                lines,
                dst,
            }
        })
    }
}

/// Lines converted together before a quarter turn, so that each output
/// row receives a run of pixels.
const TURN: usize = 8;

impl<T: Copy + Default> Band<'_, T> {
    /// Fill the band. `load` stores one MCU row of samples in the ring of
    /// `frame`. Its flag is false for a neighbouring row, of which only the
    /// components with a vertical filter are needed.
    pub fn paint(
        mut self,
        frame: &mut Frame,
        orientation: u8,
        count: usize,
        mut load: impl FnMut(&mut Frame, usize, bool) -> Result<()>,
        mut line: impl FnMut(&Frame, usize, &mut [T]),
    ) -> Result<()> {
        let step = frame.v * (8 / frame.den);
        let halo = frame.halo().contains(&true);
        let backwards = matches!(orientation, 3 | 4 | 6 | 7);
        let height = self.lines;
        let mut scratch = vec![];
        if orientation >= 5 {
            scratch.resize(TURN * self.dst.len(), T::default());
        }
        let mut draw = |frame: &Frame, from: usize, to: usize| {
            let base = self.top * step;
            if orientation < 5 {
                let w = self.dst[0].len() / height;
                for y in from..to {
                    let dy = if backwards { height - 1 - y } else { y };
                    let dst = &mut self.dst[0][dy * w..(dy + 1) * w];
                    line(frame, base + y, dst);
                    if matches!(orientation, 2 | 3) {
                        dst.reverse();
                    }
                }
                return;
            }
            let w = self.dst.len();
            for from in (from..to).step_by(TURN) {
                let n = TURN.min(to - from);
                for (i, row) in scratch.chunks_exact_mut(w).take(n).enumerate() {
                    line(frame, base + from + i, row);
                }
                for (x, col) in self.dst.iter_mut().enumerate() {
                    if backwards {
                        let run = &mut col[height - from - n..height - from];
                        for (i, px) in run.iter_mut().rev().enumerate() {
                            *px = scratch[i * w + x];
                        }
                    } else {
                        for (i, px) in col[from..from + n].iter_mut().enumerate() {
                            *px = scratch[i * w + x];
                        }
                    }
                }
            }
        };
        if halo && self.top > 0 {
            load(frame, self.top - 1, false)?;
        }
        for row in self.top..self.end {
            load(frame, row, true)?;
            // Without a vertical filter every row stands alone.
            let y = (row - self.top) * step;
            if !halo {
                draw(frame, y, (y + step).min(height));
            } else if row > self.top {
                draw(frame, y - step, y);
            }
        }
        if halo {
            // At the bottom of the image the filter repeats the last row.
            if self.end < count {
                load(frame, self.end, false)?;
            }
            draw(frame, (self.end - 1 - self.top) * step, height);
        }
        Ok(())
    }
}

/// Poll between MCU rows.
pub(super) fn check(stop: &dyn Fn() -> bool) -> Result<()> {
    if stop() { Err(CANCELLED) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_caller_with_no_work_left_still_cancels_its_helpers() {
        if parallel::cores() < 2 {
            return; // no helper to strand
        }
        // Only the calling thread can see the stop request. Its own job ends
        // at once, while a helper reads a long one that ends only when told.
        let caller = thread::current().id();
        let helping = AtomicBool::new(false);
        let start = Instant::now();
        let here = || start.elapsed() > Duration::from_millis(20);
        let result = crew(
            [0usize, 1].into_iter(),
            true,
            Stop {
                here: &here,
                shared: None,
            },
            || Ok(()),
            |_, _, poll| {
                let begun = Instant::now();
                if thread::current().id() == caller {
                    // Leave the other job to a helper.
                    while !helping.load(Relaxed) && begun.elapsed() < Duration::from_secs(1) {
                        thread::sleep(Duration::from_micros(100));
                    }
                    return Ok(());
                }
                helping.store(true, Relaxed);
                while !poll() {
                    if begun.elapsed() > Duration::from_secs(5) {
                        return Err("never halted");
                    }
                    thread::sleep(Duration::from_micros(100));
                }
                Err(CANCELLED)
            },
        );
        assert_eq!(result, Err(CANCELLED));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }
}
