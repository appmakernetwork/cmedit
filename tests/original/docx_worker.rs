//! Feed a completed job through the real identity, cancellation, error
//! and publication paths without starting a filesystem layout operation.
use super::{Book, Editor, Pagination};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};
pub(in crate::app) fn wanted(e: &Editor) -> Option<(u64, u64)> {
    Pagination::wanted(e)
}
pub(in crate::app) fn deliver(e: &mut Editor, key: (u64, u64), result: Result<Book, &'static str>) {
    let mut p = Pagination {
        active: Some(key),
        ..Default::default()
    };
    let (wake, ready) = mpsc::channel();
    p.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    p.task.start(move |_, tx| tx.send(result).unwrap());
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    // A stale result is discarded before receive. The replacement job
    // has no file stamp and cannot open the synthetic path.
    p.tick(e);
    p.task.cancel();
}
