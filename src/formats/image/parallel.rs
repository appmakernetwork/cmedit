//! A decode stays one supervised job. Large independent groups and row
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

pub(super) fn cores() -> usize {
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
    mut tasks: impl ExactSizeIterator<Item = T> + Send,
    large: bool,
    f: impl Fn(T) -> Result<()> + Sync,
) -> Result<()> {
    if !large || tasks.len() < 2 || cores() == 1 {
        return tasks.try_for_each(f);
    }
    let workers = tasks.len().min(cores());
    // An earlier task may still be running when a later one fails. Stop
    // taking work immediately, but report the earliest failing input.
    let queue = Mutex::new((tasks.enumerate(), None));
    let work = || loop {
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
        if let Err(e) = f(task) {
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
        for _ in 1..workers {
            // The decoding thread drains remaining work if a helper
            // cannot be started, e.g. near a process's thread limit.
            let Ok(helper) = thread::Builder::new().spawn_scoped(scope, work) else {
                break;
            };
            helpers.push(helper);
        }
        work();
        for handle in helpers {
            if let Err(panic) = handle.join() {
                std::panic::resume_unwind(panic);
            }
        }
    });
    queue
        .into_inner()
        .unwrap()
        .1
        .map_or(Ok(()), |(_, err)| Err(err))
}

#[cfg(test)]
mod tests {
    use super::*;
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
