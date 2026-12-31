//! A codec stays one supervised job. Large independent groups and row
//! bands can share that job across at most four cores. No detached tasks,
//! unbounded output queue or thread per compressed section.
use super::Result;
use std::{
    sync::{LazyLock, Mutex},
    thread,
};

static CORES: LazyLock<usize> =
    LazyLock::new(|| thread::available_parallelism().map_or(1, |n| n.get().min(4)));

#[cfg(test)]
thread_local! {
    pub(super) static OVERRIDE:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
}

pub(crate) fn cores() -> usize {
    #[cfg(test)]
    if let Some(n) = OVERRIDE.get() {
        return n;
    }
    *CORES
}

/// Bind task i to scratch slot i % n through the entire callback,
/// including the consumer. Disjoint slices need no such restriction.
/// Never hold the shared queue lock while waiting for a previous band.
#[cfg(test)]
pub(super) fn leased<T: Send, S: Send>(
    tasks: impl ExactSizeIterator<Item = T> + Send,
    init: impl Fn() -> S,
    process: impl Fn(T, &mut S) -> Result<()> + Sync,
) -> Result<()> {
    let slots: Vec<_> = (0..cores().min(tasks.len()))
        .map(|_| Mutex::new(init()))
        .collect();
    run(tasks.enumerate(), true, |(i, task)| {
        let mut slot = slots[i % slots.len()].lock().unwrap();
        process(task, &mut slot)
    })
}

pub(super) fn run<T: Send>(
    tasks: impl ExactSizeIterator<Item = T> + Send,
    large: bool,
    f: impl Fn(T) -> Result<()> + Sync,
) -> Result<()> {
    run_bands(tasks, large, &|| false, thread::Builder::new, |t, _| f(t))
}

/// A non-Sync cancellation callback belongs to the initiating thread.
/// Check it between bounded jobs there and relay a stop to the helpers.
pub(crate) fn run_checked<T: Send>(
    tasks: impl ExactSizeIterator<Item = T> + Send,
    large: bool,
    stop: &dyn Fn() -> bool,
    f: impl Fn(T, &dyn Fn() -> bool) -> Result<()> + Sync,
) -> Result<()> {
    run_bands(tasks, large, stop, row_worker, f)
}

// Only for row, scan and checksum helpers with bounded stack work. A
// joined helper's stack mapping can outlive the thread. Three default
// stacks can crowd out the next image even after its predecessor closes.
// Keep document parsing and recursive codec work on the normal stack.
pub(super) fn row_worker() -> thread::Builder {
    thread::Builder::new().stack_size(512 * 1024)
}

fn run_bands<T: Send>(
    mut tasks: impl ExactSizeIterator<Item = T> + Send,
    large: bool,
    stop: &dyn Fn() -> bool,
    worker: fn() -> thread::Builder,
    f: impl Fn(T, &dyn Fn() -> bool) -> Result<()> + Sync,
) -> Result<()> {
    use std::sync::atomic::{AtomicBool, Ordering};
    if !large || tasks.len() < 2 || cores() == 1 {
        return tasks.try_for_each(|t| f(t, stop));
    }
    let cancelled = AtomicBool::new(false);
    let check = || {
        if stop() {
            cancelled.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    };
    if check() {
        return Err("Cancelled");
    }
    let workers = tasks.len().min(cores());
    // An earlier task may still be running when a later one fails. Stop
    // taking work immediately, but report the earliest failing input.
    let queue = Mutex::new((tasks.enumerate(), None));
    let work = |stopped: &dyn Fn() -> bool| loop {
        let (index, task) = {
            let mut q = queue.lock().unwrap();
            if q.1.is_some() {
                return;
            }
            let Some(task) = q.0.next() else {
                return;
            };
            task
        };
        if let Err(e) = f(task, stopped) {
            let mut q = queue.lock().unwrap();
            if q.1.is_none_or(|(old, _)| index < old) {
                q.1 = Some((index, e));
            }
            return;
        }
    };
    thread::scope(|scope| {
        // A scope alone may finish before thread-local destructors run.
        // Join explicitly so cancellation also waits for that cleanup.
        let mut helpers = Vec::with_capacity(workers - 1);
        // Keeping a sender alive means a helper is still working. The
        // owner must keep relaying cancellation if it finishes its own
        // band early, e.g. a drawing with all the detail in one corner.
        let (running, finished) = std::sync::mpsc::channel::<()>();
        for _ in 1..workers {
            // The decoding thread drains remaining work if a helper
            // cannot be started, e.g. near a process's thread limit.
            let (task, flag, signal) = (&work, &cancelled, running.clone());
            let Ok(helper) = worker().spawn_scoped(scope, move || {
                task(&|| flag.load(Ordering::Relaxed));
                drop(signal);
            }) else {
                break;
            };
            helpers.push(helper);
        }
        drop(running);
        work(&check);
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
            finished.recv_timeout(std::time::Duration::from_millis(2))
        {
            if check() {
                break;
            }
        }
        for handle in helpers {
            if let Err(panic) = handle.join() {
                std::panic::resume_unwind(panic);
            }
        }
    });
    if cancelled.load(Ordering::Relaxed) || stop() {
        return Err("Cancelled");
    }
    queue
        .into_inner()
        .unwrap()
        .1
        .map_or(Ok(()), |(_, err)| Err(err))
}

/// Run independent encoder batches on scoped helpers. The caller owns the
/// writer, cancellation callback and one spare buffer. Give that spare to
/// the next helper before writing its result, so we retain at most one
/// batch per core and never need an out-of-order results queue.
pub(super) fn ordered<T: Default + Send>(
    count: usize,
    large: bool,
    prepare: impl Fn(usize, &mut T) + Sync,
    mut write: impl FnMut(&T) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::{io, sync::mpsc};
    let workers = cores().saturating_sub(1).min(count);
    let mut spare = T::default();
    if large && workers > 0 && count > 1 {
        let result = thread::scope(|scope| {
            let mut pipes = Vec::with_capacity(workers);
            let mut helpers = Vec::with_capacity(workers);
            let prepare = &prepare;
            for k in 0..workers {
                let (send, ready) = mpsc::sync_channel(1);
                let (recycle, free) = mpsc::sync_channel(1);
                let Ok(helper) = row_worker().spawn_scoped(scope, move || {
                    let mut batch = T::default();
                    for i in (k..count).step_by(workers) {
                        prepare(i, &mut batch);
                        if send.send(batch).is_err() {
                            break;
                        }
                        let Ok(next) = free.recv() else { break };
                        batch = next;
                    }
                }) else {
                    break;
                };
                helpers.push(helper);
                pipes.push((ready, recycle));
            }
            // No bytes have been written if a helper could not be started.
            let result = (pipes.len() == workers).then(|| {
                let stopped = || io::Error::other("Image encoder stopped");
                (0..count).try_for_each(|i| {
                    let (ready, recycle) = &pipes[i % workers];
                    let batch = ready.recv().map_err(|_| stopped())?;
                    recycle
                        .send(std::mem::take(&mut spare))
                        .map_err(|_| stopped())?;
                    write(&batch)?;
                    spare = batch;
                    Ok(())
                })
            });
            drop(pipes);
            for helper in helpers {
                if let Err(panic) = helper.join() {
                    std::panic::resume_unwind(panic);
                }
            }
            result
        });
        if let Some(result) = result {
            return result;
        }
    }
    for i in 0..count {
        prepare(i, &mut spare);
        write(&spare)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_batches_reuse_buffers_and_stop_at_the_first_write_error() {
        use std::{
            io,
            sync::atomic::{AtomicUsize, Ordering},
        };
        for cores in 1..=4 {
            OVERRIDE.set(Some(cores));
            let prepared = AtomicUsize::new(0);
            let allocations = AtomicUsize::new(0);
            let mut written = 0;
            let result = ordered(
                1000,
                true,
                |i, buffer: &mut Vec<usize>| {
                    prepared.fetch_add(1, Ordering::Relaxed);
                    if buffer.is_empty() {
                        allocations.fetch_add(1, Ordering::Relaxed);
                        buffer.push(i);
                    } else {
                        buffer[0] = i;
                    }
                },
                |buffer| {
                    assert_eq!(buffer[0], written);
                    if written == 123 {
                        return Err(io::ErrorKind::BrokenPipe.into());
                    }
                    written += 1;
                    Ok(())
                },
            );
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            assert_eq!(written, 123);
            assert!(prepared.load(Ordering::Relaxed) <= written + cores);
            assert!(allocations.load(Ordering::Relaxed) <= cores);
            OVERRIDE.set(None);
        }
    }

    #[test]
    fn band_cancellation_keeps_a_local_callback_on_its_owner() {
        let main = thread::current().id();
        for n in [1, 4] {
            OVERRIDE.set(Some(n));
            let polls = std::cell::Cell::new(0);
            let stop = || {
                assert_eq!(thread::current().id(), main);
                polls.set(polls.get() + 1);
                polls.get() >= 2
            };
            let result = run_checked(0..1000, true, &stop, |_, check| {
                if check() { Err("Cancelled") } else { Ok(()) }
            });
            assert_eq!(result, Err("Cancelled"));
            OVERRIDE.set(None);
        }
    }

    #[test]
    fn a_finished_owner_can_still_cancel_a_busy_helper() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        OVERRIDE.set(Some(2));
        let owner = thread::current().id();
        let helper_running = AtomicBool::new(false);
        let helper_cancelled = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(2);
        let stop = || {
            assert_eq!(thread::current().id(), owner);
            helper_running.load(Ordering::Acquire)
        };
        let result = run_checked(0..2, true, &stop, |_, check| {
            if thread::current().id() == owner {
                while !helper_running.load(Ordering::Acquire) && Instant::now() < deadline {
                    thread::yield_now();
                }
            } else {
                helper_running.store(true, Ordering::Release);
                while !check() && Instant::now() < deadline {
                    thread::yield_now();
                }
                helper_cancelled.store(check(), Ordering::Release);
            }
            Ok(())
        });
        OVERRIDE.set(None);
        if helper_running.load(Ordering::Acquire) {
            assert_eq!(result, Err("Cancelled"));
            assert!(helper_cancelled.load(Ordering::Acquire));
        }
    }

    #[test]
    fn worker_errors_stop_the_queue_and_scope_joins_every_helper() {
        let mut values = vec![0; 1000];
        run(values.iter_mut().enumerate(), true, |(i, v)| {
            *v = i;
            Ok(())
        })
        .unwrap();
        assert!(values.into_iter().eq(0..1000));
        assert_eq!(
            run(0..50usize, true, |v| if v == 5 {
                Err("stop")
            } else {
                Ok(())
            }),
            Err("stop")
        );
    }
}
