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

pub(super) fn run<T: Send>(
    mut tasks: impl ExactSizeIterator<Item = T> + Send,
    large: bool,
    f: impl Fn(T) -> Result<()> + Sync,
) -> Result<()> {
    if !large || tasks.len() < 2 || *CORES == 1 {
        return tasks.try_for_each(f);
    }
    let workers = tasks.len().min(*CORES);
    let queue = Mutex::new(Ok(tasks));
    let work = || loop {
        let task = {
            let mut q = queue.lock().unwrap();
            let Ok(ref mut tasks) = *q else {
                return;
            };
            let Some(task) = tasks.next() else {
                return;
            };
            task
        };
        if let Err(e) = f(task) {
            *queue.lock().unwrap() = Err(e);
            return;
        }
    };
    thread::scope(|scope| {
        for _ in 1..workers {
            // The decoding thread drains remaining work if a helper
            // cannot be started, e.g. near a process's thread limit.
            if thread::Builder::new().spawn_scoped(scope, work).is_err() {
                break;
            }
        }
        work()
    });
    queue.into_inner().unwrap().map(|_| ())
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
