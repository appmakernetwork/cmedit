//! One running task and at most one pending replacement per worker. Dropping
//! the receiver interrupts a full result channel. Replacing a pending job
//! releases its captured inputs immediately.
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
    mpsc::{self, Receiver, SyncSender, TryRecvError},
};
use std::thread::{self, JoinHandle};

static STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) fn started() -> u64 {
    STARTED.load(Ordering::Relaxed)
}

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;
#[derive(Clone, Default)]
pub struct Cancellation(Arc<JobState>);
#[derive(Default)]
struct JobState {
    phase: AtomicU8,
    done: AtomicBool,
}
impl Cancellation {
    pub fn stopped(&self) -> bool {
        self.0.phase.load(Ordering::Acquire) == CANCELLED
    }
    /// Output is ready for publication. Exactly one of this operation and
    /// a concurrent user cancellation can acquire the job.
    pub(crate) fn begin_commit(&self) -> bool {
        self.0
            .phase
            .compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

type Task = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Slot {
    task: Option<Task>,
    closed: bool,
}

/// Optional completion signal for an IO loop that can wait on descriptors.
/// The bounded result channel remains the only source of worker data.
pub(crate) type Notify = Arc<dyn Fn() + Send + Sync>;
pub struct Worker<T> {
    notify: Option<Notify>,
    slot: Arc<(Mutex<Slot>, Condvar)>,
    handle: Option<JoinHandle<()>>,
    result: Option<Receiver<T>>,
    stop: Option<Cancellation>,
}
impl<T> Default for Worker<T> {
    fn default() -> Self {
        Self {
            slot: Default::default(),
            handle: None,
            notify: None,
            result: None,
            stop: None,
        }
    }
}
impl<T> Worker<T> {
    pub(crate) fn notify_on_finish(&mut self, notify: Notify) {
        self.notify = Some(notify)
    }
    /// Ask a running job to stop while retaining its cleanup acknowledgement.
    pub fn request_stop(&self) {
        if let Some(stop) = &self.stop {
            stop.0.phase.store(CANCELLED, Ordering::Release)
        }
    }
    /// Leave the receiver and acknowledgement intact after a handoff.
    pub(crate) fn cancel_before_commit(&mut self) -> bool {
        if let Some(stop) = &self.stop
            && stop.0.phase.compare_exchange(
                RUNNING,
                CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) == Err(COMMITTING)
        {
            return false;
        }
        self.cancel();
        true
    }
    pub fn cancel(&mut self) {
        if let Some(c) = self.stop.take() {
            c.0.phase.store(CANCELLED, Ordering::Release)
        }
        self.result = None;
        self.slot.0.lock().unwrap().task = None;
    }
    /// Whether this generation is still queued or computing. The result
    /// mailbox can outlive execution and must still be drained by the UI.
    pub fn executing(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|c| !c.0.done.load(Ordering::Acquire))
    }
    /// Work or undelivered results may remain.
    pub fn running(&self) -> bool {
        self.result.is_some()
    }
    pub fn receive(&mut self) -> Option<T> {
        match self.result.as_ref()?.try_recv() {
            Ok(value) => Some(value),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.result = None;
                self.stop = None;
                None
            }
        }
    }
}

impl<T: Send + 'static> Worker<T> {
    pub fn start(&mut self, job: impl FnOnce(Cancellation, SyncSender<T>) + Send + 'static) {
        self.cancel();
        if self.handle.is_none() {
            let shared = self.slot.clone();
            self.handle = Some(thread::spawn(move || {
                let (lock, ready) = &*shared;
                loop {
                    let mut slot = lock.lock().unwrap();
                    while !slot.closed && slot.task.is_none() {
                        slot = ready.wait(slot).unwrap()
                    }
                    if slot.closed {
                        break;
                    }
                    let run = slot.task.take().unwrap();
                    drop(slot);
                    run();
                }
            }));
        }
        let (tx, rx) = mpsc::sync_channel(4);
        self.result = Some(rx);
        let stop = Cancellation::default();
        self.stop = Some(stop.clone());
        let notify = self.notify.clone();
        self.slot.0.lock().unwrap().task = Some(Box::new(move || {
            STARTED.fetch_add(1, Ordering::Relaxed);
            job(stop.clone(), tx);
            stop.0.done.store(true, Ordering::Release);
            if let Some(signal) = notify {
                signal()
            }
        }));
        self.slot.1.notify_one();
    }
}

impl<T> Drop for Worker<T> {
    fn drop(&mut self) {
        self.cancel();
        self.slot.0.lock().unwrap().closed = true;
        self.slot.1.notify_one();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_and_publication_are_mutually_exclusive() {
        for cancel_first in [true, false] {
            let mut worker = Worker::<u8>::default();
            let (tx, rx) = mpsc::channel();
            worker.start(move |token, reply| tx.send((token, reply)).unwrap());
            let (token, reply) = rx.recv().unwrap();
            if cancel_first {
                assert!(worker.cancel_before_commit());
                assert!(!token.begin_commit());
                assert!(reply.send(1).is_err());
            } else {
                assert!(token.begin_commit());
                assert!(!worker.cancel_before_commit());
                assert!(!token.stopped());
                reply.send(2).unwrap();
                assert_eq!(worker.receive(), Some(2));
            }
        }
    }
    #[test]
    fn wake_occurs_after_result_publication() {
        let mut worker = Worker::default();
        let (wake, rx) = std::sync::mpsc::channel();
        worker.notify_on_finish(Arc::new(move || {
            let _ = wake.send(());
        }));
        worker.start(|_, out| out.send(123).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(worker.receive(), Some(123));
        assert_eq!(worker.receive(), None);
        assert!(!worker.running());
    }
    #[test]
    fn replacing_a_blocked_producer_drops_its_queue() {
        let mut worker = Worker::default();
        let (tx, rx) = mpsc::channel();
        worker.start(move |_, send| {
            for _ in 0..4 {
                send.send(1).unwrap()
            }
            tx.send(()).unwrap();
            assert!(send.send(1).is_err());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        worker.start(|_, send| send.send(2).unwrap());
        assert_eq!(
            worker
                .result
                .as_ref()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
            2
        );
    }
}
