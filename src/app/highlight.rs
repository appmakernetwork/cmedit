//! A single cancellable recovery scan shared by the two front ends.
//! No IO or worker lifecycle belongs to the lexer or the renderer.
use crate::{
    jobs::Worker,
    render::highlight::{Answer, Highlight, Request},
};

#[derive(Default)]
pub(super) struct Driver {
    worker: Worker<Answer>,
    active: Option<Request>,
}

impl Driver {
    pub fn running(&self) -> bool {
        self.worker.running()
    }

    pub fn tick(&mut self, cache: &mut Highlight) -> bool {
        if let Some(active) = &self.active {
            if !cache.relevant(active) {
                self.worker.cancel();
                self.active = None;
            } else if let Some(points) = self.worker.receive() {
                self.worker.cancel();
                let accepted = cache.accept(active, points);
                self.active = None;
                return accepted;
            } else if self.worker.running() {
                return false;
            } else {
                self.active = None
            }
        }
        if let Some(request) = cache.request() {
            self.active = Some(request.clone());
            self.worker.start(move |stop, tx| {
                if let Some(answer) = request.run(|| stop.stopped()) {
                    let _ = tx.send(answer);
                }
            });
        }
        false
    }
}
