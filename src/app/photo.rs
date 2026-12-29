//! Single-flight re-decodes. Reject a changed file both before reading it
//! and when publishing. A revert assigns a fresh identity, even on the same
//! path, so a pending result can never replace a reloaded image.
use super::Editor;
use crate::{
    document::Stamp,
    editor::Effect,
    file,
    formats::image::{self, Image},
    jobs::{Cancellation, Worker},
};
use std::{fs::File, io::Read, path::PathBuf};

const CHANGED: &str = "Image changed since opening — Revert to reload";
#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    doc: u64,
    path: PathBuf,
    stamp: Stamp,
    full: (usize, usize),
    den: usize,
}
impl Request {
    fn current(e: &Editor) -> Option<Self> {
        let den = e.photo_want()?;
        let d = e.doc();
        Some(Self {
            doc: d.id,
            path: d.path.clone()?,
            stamp: d.stamp?,
            full: d.photo.as_ref()?.full,
            den,
        })
    }
    fn unchanged(&self) -> bool {
        file::stamp(&self.path).ok() == Some(Some(self.stamp))
    }
    fn decode(&self, stop: &Cancellation) -> Result<Image, String> {
        if !self.unchanged() {
            return Err(CHANGED.into());
        }
        let mut buf = Vec::with_capacity((self.stamp.len as usize).min(image::MAX_FILE));
        let input = File::open(&self.path).map_err(|e| e.to_string())?;
        file::Checked(input, Some(stop))
            .take(image::MAX_FILE as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        if image::jpeg_dimensions(&buf) != Some(self.full) || !self.unchanged() {
            return Err(CHANGED.into());
        }
        image::jpeg_scaled(&buf, self.den, &|| stop.stopped()).map_err(str::to_owned)
    }
}

#[derive(Default)]
pub(super) struct Driver {
    worker: Worker<Result<Image, String>>,
    active: Option<Request>,
    pub started: usize,
    pub cancelled: usize,
}
impl Driver {
    pub fn running(&self) -> bool {
        self.active.is_some()
    }
    pub fn tick(&mut self, e: &mut Editor) -> (bool, Vec<Effect>) {
        let want = Request::current(e);
        if self.active != want {
            if self.active.is_some() {
                self.cancelled += 1;
                self.worker.cancel();
            }
            if let Some(r) = want.clone() {
                self.started += 1;
                self.worker.start(move |stop, tx| {
                    let result = r.decode(&stop);
                    if !stop.stopped() {
                        let _ = tx.send(result);
                    }
                });
            }
            self.active = want;
        }
        if let Some(request) = &self.active {
            let mut result = match self.worker.receive() {
                Some(r) => r,
                None if self.worker.running() => return (false, vec![]),
                None => Err("Image decoder stopped".to_owned()),
            };
            if !request.unchanged() {
                result = Err(CHANGED.into());
            }
            let effects = e.refined(request.den, result);
            self.active = None;
            return (true, effects);
        }
        (false, vec![])
    }
}

#[cfg(test)]
#[path = "../../tests/original/photo.rs"]
pub(crate) mod original_photo;
