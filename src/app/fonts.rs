//! Prepare the configured fixed-width face and a bounded fallback chain in
//! the background. Plain terminal sessions never start font discovery.
use crate::{editor::Editor, jobs::Worker, platform::fonts, vector::font::text::TextFaces};

#[derive(Default)]
pub(super) struct Driver {
    job: Worker<TextFaces>,
    name: String,
    fallbacks: bool,
}
impl Driver {
    pub(super) fn notify_on_finish(&mut self, notify: crate::jobs::Notify) {
        self.job.notify_on_finish(notify)
    }
    pub fn running(&self) -> bool {
        self.job.running()
    }
    pub fn tick(&mut self, e: &mut Editor, missing: bool) -> bool {
        self.tick_with(e, missing, |family, b, i| {
            if family.is_empty() {
                fonts::warm_catalog();
                None
            } else {
                fonts::resolve(family, b, i)
            }
        })
    }
    fn tick_with(
        &mut self,
        e: &mut Editor,
        missing: bool,
        resolve: impl FnOnce(&str, bool, bool) -> Option<std::sync::Arc<crate::vector::font::Face>>
        + Send
        + 'static,
    ) -> bool {
        if !e.graphics() && !e.caps.windowed() {
            if self.name.is_empty() {
                return false;
            }
            self.job.cancel();
            self.name.clear();
            self.fallbacks = false;
            e.faces = TextFaces {
                version: e.faces.version.wrapping_add(1),
                ..Default::default()
            };
            return true;
        }
        let initial = self.name.is_empty();
        let changed = self.name != e.config.text_font;
        if changed || missing && !self.fallbacks {
            self.job.cancel();
            self.name.clone_from(&e.config.text_font);
            self.fallbacks |= missing;
            if self.name == "builtin" && !self.fallbacks {
                // Warm only the shared directory index in a graphical
                // session. The bundled face remains active throughout.
                // A previous font request is already populating this index.
                if initial {
                    self.job.start(move |cancel, _| {
                        if !cancel.stopped() {
                            let _ = resolve("", false, false);
                        }
                    });
                }
                if e.faces.primary.is_some() {
                    e.faces = TextFaces {
                        version: e.faces.version.wrapping_add(1),
                        ..Default::default()
                    };
                    return true;
                }
                return false;
            }
            let name = self.name.clone();
            let fallback = self.fallbacks;
            self.job.start(move |cancel, tx| {
                let mut faces = TextFaces::default();
                if name != "builtin" {
                    let family = if name == "system" { "monospace" } else { &name };
                    faces.primary =
                        resolve(family, false, false).filter(|f| f.bytes() <= 8 * 1024 * 1024);
                }
                if fallback && !cancel.stopped() {
                    faces.fallback = fonts::fallbacks(&|| cancel.stopped());
                }
                if !cancel.stopped() {
                    let _ = tx.send(faces);
                }
            })
        }
        if let Some(mut faces) = self.job.receive() {
            faces.version = e.faces.version.wrapping_add(1);
            e.faces = faces;
            e.ensure_visible();
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "../../tests/original/discovery.rs"]
pub(crate) mod original_discovery;
