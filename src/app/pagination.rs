//! One background typesetter. Dropping a request disconnects its sender
//! and stops work between blocks and pages. Partial results own a resumption
//! cursor, so switching tabs does not throw away the pages already set.
use crate::{editor::Editor, file, formats::docx::Book, jobs::Worker};
#[derive(Default)]
pub(super) struct Pagination {
    task: Worker<Result<Book, &'static str>>,
    active: Option<(u64, u64)>,
}
impl Pagination {
    pub(super) fn notify_on_finish(&mut self, notify: crate::jobs::Notify) {
        self.task.notify_on_finish(notify)
    }
    pub fn running(&self) -> bool {
        self.active.is_some()
    }
    fn wanted(e: &Editor) -> Option<(u64, u64)> {
        let d = e.doc();
        let p = d.pages()?;
        let book = p.source.docx()?;
        if !book.pending() || e.loading.is_some() || e.panel.visible {
            return None;
        }
        Some((d.id, d.revision))
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let want = Self::wanted(e);
        if want != self.active {
            self.task.cancel();
            self.active = want;
            if want.is_none() {
                return false;
            }
            let doc = e.doc();
            let book = doc.pages().unwrap().source.docx().unwrap().clone();
            let path = doc.path.clone();
            let expected = doc.stamp;
            self.task.start(move |stop, tx| {
                let run = || {
                    let path = path.as_deref().ok_or("Missing DOCX path")?;
                    let verify = || {
                        if expected.is_some() && file::stamp(path).ok().flatten() == expected {
                            Ok(())
                        } else {
                            Err("DOCX changed on disk — reopen before viewing pages")
                        }
                    };
                    verify()?;
                    let input = std::fs::File::open(path).map_err(|_| "Cannot read DOCX")?;
                    let mut changed = false;
                    let result = book.paginate(
                        input,
                        &crate::platform::fonts::resolve,
                        &|| stop.stopped(),
                        |prefix| {
                            if verify().is_err() {
                                changed = true;
                                return false;
                            }
                            !stop.stopped() && tx.send(Ok(prefix)).is_ok()
                        },
                    );
                    if changed {
                        verify()?
                    }
                    result
                };
                if let Err(msg) = run()
                    && !stop.stopped()
                {
                    let _ = tx.send(Err(msg));
                }
            });
            return false;
        }
        if want.is_none() {
            return false;
        }
        let mut newest = None;
        while let Some(msg) = self.task.receive() {
            newest = Some(msg)
        }
        if newest.is_none() && self.task.running() {
            return false;
        }
        match newest.unwrap_or(Err("Stopped DOCX worker")) {
            Ok(book) => {
                if !book.pending() && e.status == "DOCX · laying out pages…" {
                    e.status.clear();
                }
                if !book.pending() {
                    self.active = None;
                    self.task.cancel();
                    if let Some(note) = book.warnings.first() {
                        e.status = note.clone()
                    }
                }
                e.doc_mut().layout_update(book);
                e.park_word_books();
            }
            Err(msg) => {
                self.active = None;
                self.task.cancel();
                e.status = if e.doc_mut().layout_failure(msg) {
                    format!("{msg} · Reading view")
                } else {
                    msg.into()
                };
                e.ensure_visible()
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "../../tests/original/docx_worker.rs"]
pub(super) mod original_docx_worker;
