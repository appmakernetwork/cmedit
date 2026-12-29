//! Scoped image workers and the original cancellation and ordering guards.
//! Jobs write disjoint output slices in Rust. Completion publishes the
//! entire slice. Cancellation is cooperative, so stop at a known point
//! with the real task still in flight instead of guessing a sleep interval.
use super::{jpeg_scaled, parallel};
use crate::{jobs::Worker, original::Checks};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::Duration,
};
const CANCEL: &str = "Image decoding cancelled";
const WAIT: Duration = Duration::from_secs(10);
thread_local! {
    // Only retain the selected JPEGs while testing EXIF dispatch. This
    // distinguishes an embedded decode from resizing the camera image.
    pub(crate) static DECODED:RefCell<Option<Vec<Vec<u8>>>>=const{RefCell::new(None)};
    pub(crate) static STREAMED:Cell<bool>=const{Cell::new(false)};
    static HELPER:RefCell<Option<Live>>=const{RefCell::new(None)};
}
pub(crate) fn with_cores<T>(n: usize, run: impl FnOnce() -> T) -> T {
    struct Reset(Option<usize>);
    impl Drop for Reset {
        fn drop(&mut self) {
            parallel::OVERRIDE.set(self.0);
        }
    }
    let _reset = Reset(parallel::OVERRIDE.replace(Some(n)));
    run()
}
struct Live(Arc<AtomicUsize>);
impl Live {
    fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, SeqCst);
        Self(counter.clone())
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}
#[derive(Default)]
struct Gate(Mutex<bool>, Condvar);
impl Gate {
    fn wait(&self) {
        let ready = self.0.lock().unwrap();
        let (after, _) = self
            .1
            .wait_timeout_while(ready, WAIT, |open| !*open)
            .unwrap();
        assert!(*after, "image worker failed to reach the test gate");
    }
    fn release(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}
fn interrupt(lookahead: usize) -> (super::Result<()>, usize, usize) {
    let live = Arc::new(AtomicUsize::new(0));
    let threads = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Gate::default());
    let (entered, waiting) = mpsc::channel();
    let (done, results) = mpsc::channel();
    let mut caller = Worker::<()>::default();
    caller.start({
        let gate = gate.clone();
        let live = live.clone();
        let threads = threads.clone();
        move |stop, _| {
            let owner = thread::current().id();
            let first = Gate::default();
            let lease = Mutex::new(());
            let answer = with_cores(4, || {
                parallel::run(0..64usize, true, |i| {
                    if thread::current().id() != owner {
                        // The TLS guard stays alive until this helper exits,
                        // even after the last callback has returned.
                        HELPER.with_borrow_mut(|g| {
                            g.get_or_insert_with(|| Live::new(&threads));
                        });
                    }
                    // With one slot, only the first job enters. Its peers
                    // wait to borrow its slot until the consumer yields it.
                    if lookahead == 1 && i != 0 {
                        first.wait();
                        entered.send(i).unwrap();
                        let _waiting_for_slot = lease.lock().unwrap();
                    } else {
                        let _held = (lookahead == 1).then(|| lease.lock().unwrap());
                        let _job = Live::new(&live);
                        entered.send(i).unwrap();
                        first.release();
                        gate.wait();
                    }
                    if stop.stopped() { Err(CANCEL) } else { Ok(()) }
                })
            });
            done.send((answer, live.load(SeqCst), threads.load(SeqCst)))
                .unwrap();
        }
    });
    // Force all four participants to start before cancelling. Each is
    // either in its job or at the boundary waiting for the available slot.
    for _ in 0..4 {
        waiting.recv_timeout(WAIT).unwrap();
    }
    caller.request_stop();
    gate.release();
    let (answer, jobs, alive) = results.recv_timeout(WAIT).unwrap();
    drop(caller);
    (answer, jobs, alive)
}
#[test]
fn helper_cleanup_precedes_cancellation() {
    for lookahead in [1, 8].into_iter().cycle().take(32) {
        assert_eq!(interrupt(lookahead), (Err(CANCEL), 0, 0));
    }
}
fn interrupted(t: &mut Checks, id: usize, lookahead: usize) {
    let (answer, jobs, alive) = interrupt(lookahead);
    t.eq(id, answer, Err(CANCEL));
    t.eq(id + 1, jobs, 0);
    t.eq(id + 2, alive, 0);
}
fn ordered(t: &mut Checks) {
    let mut out = [usize::MAX; 40];
    with_cores(4, || {
        parallel::run(out.iter_mut().enumerate(), true, |(i, x)| {
            thread::sleep(Duration::from_micros(((37 * i) % 11 * 100) as u64));
            *x = i;
            Ok(())
        })
    })
    .unwrap();
    t.eq(359, out, std::array::from_fn(|i| i));
    let later = Gate::default();
    let err = with_cores(4, || {
        parallel::run(0..40usize, true, |i| match i {
            3 => {
                later.wait();
                Err("job 3")
            }
            7 => {
                later.release();
                Err("job 7")
            }
            _ => Ok(()),
        })
    });
    t.eq(360, err, Err("job 3"));
    interrupted(t, 361, 8);
    interrupted(t, 364, 1);
    let mut again = [0; 16];
    with_cores(4, || {
        parallel::run(again.iter_mut().enumerate(), true, |(i, x)| {
            *x = i;
            Ok(())
        })
    })
    .unwrap();
    t.eq(367, again.iter().sum::<usize>(), (0..16).sum::<usize>());

    // Haskell leases slot i mod 4 until the consumer returns. Keep the
    // first consumer busy while its three peers progress into the next
    // group. Use the same leased scratch path as JPEG colour conversion.
    let slots: [AtomicUsize; 4] = std::array::from_fn(|_| AtomicUsize::new(usize::MAX));
    let first = Gate::default();
    let reused = Gate::default();
    let intact = std::sync::atomic::AtomicBool::new(true);
    with_cores(4, || {
        parallel::leased(
            0..40usize,
            || (),
            |i, _| {
                if i > 0 {
                    first.wait();
                }
                let slot = &slots[i % 4];
                slot.store(i, SeqCst);
                if i == 0 {
                    first.release();
                    // A worker with bounded lookahead would not admit #4 here.
                    // Let the consumer return normally after a short overlap.
                    let guard = reused.0.lock().unwrap();
                    drop(
                        reused
                            .1
                            .wait_timeout_while(guard, WAIT, |ready| !*ready)
                            .unwrap(),
                    );
                }
                if i == 4 {
                    reused.release();
                }
                if slot.load(SeqCst) != i {
                    intact.store(false, SeqCst);
                }
                Ok(())
            },
        )
    })
    .unwrap();
    t.ok(368, intact.load(SeqCst));
}
fn jpeg(t: &mut Checks) {
    let a = include_bytes!("../fixtures/images/interleaved.jpg").as_slice();
    let b = include_bytes!("../fixtures/images/separate.jpg").as_slice();
    let decode = |n, s: &[u8], threshold: usize| {
        let polls = AtomicUsize::new(0);
        STREAMED.set(false);
        let result = with_cores(n, || {
            jpeg_scaled(s, 1, &|| polls.fetch_add(1, SeqCst) >= threshold)
        });
        (
            result.map(|im| (im.width, im.height, im.pixels)),
            polls.load(SeqCst),
            STREAMED.get(),
        )
    };
    let (one, _, sequential) = decode(1, a, usize::MAX);
    let (parallel, streamed, worker) = decode(4, a, usize::MAX);
    t.ok(722, one.is_ok() && one == parallel && !sequential && worker);
    let (_, whole, _) = decode(4, b, usize::MAX);
    for (id, s, n) in [(724, a, streamed), (726, b, whole)] {
        for (i, tenth) in [3, 6].into_iter().enumerate() {
            let (first, _, _) = decode(4, s, n * tenth / 10);
            let (resumed, _, _) = decode(4, s, usize::MAX);
            t.eq(id + i, (first.err(), resumed == one), (Some(CANCEL), true));
        }
    }
}
pub(crate) fn run(t: &mut Checks) {
    ordered(t);
    super::jxl::original_filters::run(t);
    jpeg(t);
    resume(t);
}

fn resume(t: &mut Checks) {
    let gate = Arc::new(Gate::default());
    let (ready, at) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    let stage = Arc::new(std::array::from_fn::<_, 8, _>(|_| {
        AtomicUsize::new(usize::MAX)
    }));
    let run =
        |stage: &[AtomicUsize; 8], wait: &(dyn Fn() + Sync), stop: &crate::jobs::Cancellation| {
            // Only index 2 of the first attempt waits. The same stage can
            // be invoked again after the first scope has completely joined.

            with_cores(4, || {
                parallel::run(stage.iter().enumerate(), true, |(i, slot)| {
                    if i == 2 {
                        wait();
                    }
                    if stop.stopped() {
                        return Err(CANCEL);
                    }
                    slot.store(i, SeqCst);
                    Ok(())
                })
            })
        };
    let mut worker = Worker::<()>::default();
    worker.start({
        let stage = stage.clone();
        let gate = gate.clone();
        move |stop, _| {
            let result = run(
                &stage,
                &|| {
                    ready.send(()).unwrap();
                    gate.wait()
                },
                &stop,
            );
            tx.send(result).unwrap();
        }
    });
    at.recv_timeout(WAIT).unwrap();
    worker.request_stop();
    gate.release();
    t.eq(728, rx.recv_timeout(WAIT).unwrap(), Err(CANCEL));
    let rerun = run(&stage, &|| {}, &Default::default());
    t.ok(
        729,
        rerun.is_ok() && stage.iter().enumerate().all(|(i, x)| x.load(SeqCst) == i),
    );
    let clean = std::array::from_fn(|_| AtomicUsize::new(usize::MAX));
    t.eq(730, run(&clean, &|| {}, &Default::default()), Ok(()));
}
