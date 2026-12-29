//! The editor owns the requested scale and visible crop. The worker only
//! supplies a replacement raster after verifying the source on disk.
use super::{Editor, Effect};
use crate::{
    document::photo::Size,
    formats::image::{Image, Mode},
    input::{Button, Key, Nav},
    picture::Action,
};
use std::sync::Arc;

impl Editor {
    fn photo_view(&self) -> (Size, Option<Size>) {
        let v = self.layout().view;
        let cell = self
            .image_protocol()
            .filter(|_| {
                self.doc()
                    .image
                    .as_ref()
                    .is_some_and(|i| i.mode == Mode::Auto)
            })
            .map(|(_, w, h)| (w, h));
        ((v.width, v.height), cell)
    }
    pub(super) fn photo_note(&self) -> String {
        let Some(p) = &self.doc().photo else {
            return String::new();
        };
        let (v, c) = self.photo_view();
        if p.failed {
            format!(" (1/{} scale) · changed since opening", p.den)
        } else if p.den > p.need(v, c) || p.finest() > 1 {
            format!(" (1/{} scale)", p.den)
        } else {
            String::new()
        }
    }
    pub(crate) fn photo_want(&self) -> Option<usize> {
        let p = self.doc().photo.as_ref()?;
        let need = self.photo_need()?;
        (need < p.den).then_some(need)
    }
    fn photo_need(&self) -> Option<usize> {
        let p = self.doc().photo.as_ref()?;
        if self.loading.is_some()
            || self.picture_busy
            || self.doc().picture.as_ref().is_some_and(|edit| {
                edit.written || edit.pinned() && (!p.annotating || edit.dragging)
            })
            || p.failed
            || p.den <= p.finest()
            || p.refinements >= 2 && p.pending.is_none() && !p.annotating
        {
            return None;
        }
        let (v, c) = self.photo_view();
        Some(p.need(v, c))
    }
    /// Editing or exporting a normal JPEG must never use a thumbnail.
    pub(super) fn defer_picture(&mut self, action: Action) -> bool {
        if self.doc().picture.as_ref().is_some_and(|edit| edit.written) {
            return false;
        }
        let Some(p) = &mut self.doc_mut().photo else {
            return false;
        };
        if p.den <= p.finest() {
            return false;
        }
        if p.failed && !p.invalid_dimensions {
            return false;
        }
        if p.annotating && !p.failed {
            if action == Action::Edit {
                return false;
            }
            self.error("Picture detail is still being read — please try again".into());
            return true;
        }
        if p.failed {
            self.status = "Cannot use the full picture — Revert to reload the file".into();
        } else {
            p.pending = Some(action);
            self.status = if action == Action::Edit {
                "Picture detail is still being read — choose a drawing tool or Esc to cancel"
            } else {
                "Picture detail is still being read — Esc cancels"
            }
            .into();
        }
        true
    }
    pub(crate) fn refined(&mut self, den: usize, result: Result<Image, String>) -> Vec<Effect> {
        let Some(wanted) = self.photo_need() else {
            return vec![];
        };
        let p = self.doc().photo.as_ref().unwrap();
        // A finer valid result satisfies an outstanding coarser request.
        // Never install a downgrade, a cancelled result, or a failed
        // unsolicited decode. The driver also checks the document stamp.
        if wanted >= p.den && (p.refinements == 0 || p.cancelled)
            || den > wanted
            || den >= p.den
            || !den.is_power_of_two()
            || den < p.finest()
            || (den != wanted && result.is_err())
        {
            return vec![];
        }
        let doc = self.doc_mut();
        let (Some(p), Some(old)) = (&mut doc.photo, &mut doc.image) else {
            return vec![];
        };
        let action = p.pending.take();
        let mut img = match result {
            Ok(im) if (im.width, im.height) == (p.full.0.div_ceil(den), p.full.1.div_ceil(den)) => {
                im
            }
            other => {
                p.invalid_dimensions = other.is_ok();
                p.failed = true;
                p.annotating = false;
                self.status = other
                    .err()
                    .unwrap_or_else(|| "Image dimensions changed — Revert to reload".into());
                return vec![];
            }
        };
        img.mode = old.mode;
        img.zoom = old.zoom;
        img.x = old.x;
        img.y = old.y;
        let promoted = p.annotating;
        if promoted && let Some(edit) = &mut doc.picture {
            edit.refine_vectors(p.den, den, (img.width, img.height));
            p.annotating = false;
        }
        *old = img.into();
        p.den = den;
        p.cancelled = false;
        p.refinements += 1;
        if promoted {
            self.status = "Full picture ready".into();
        }
        if let Some(a) = action {
            self.status.clear();
            return self.picture_action(a);
        }
        vec![]
    }
    pub(super) fn photo_key(&mut self, key: &Key) -> bool {
        let (view, cell) = self.photo_view();
        let l = self.layout();
        let doc = self.doc_mut();
        let (Some(p), Some(img)) = (&mut doc.photo, &mut doc.image) else {
            return false;
        };
        let mut zoom = 3;
        let mut at_limit = false;
        match key {
            Key::Mouse(m)
                if m.x >= l.left
                    && m.x < l.left + view.0
                    && m.y >= l.top
                    && m.y < l.top + view.1
                    && matches!(m.button, Button::WheelUp | Button::WheelDown) =>
            {
                let previous = p.crop;
                p.wheel(
                    view,
                    cell,
                    (m.x - l.left, m.y - l.top),
                    m.button == Button::WheelUp,
                );
                at_limit = m.button == Button::WheelUp && previous == p.crop;
            }
            Key::Char('+' | '=' | '-' | '_') => {
                p.wheel(
                    view,
                    cell,
                    (view.0 / 2, view.1 / 2),
                    matches!(key, Key::Char('+' | '=')),
                );
            }
            Key::Mouse(m)
                if (m.button == Button::Left || !m.pressed)
                    && (doc.image_drag.is_some()
                        || m.y >= l.top
                            && m.y < l.top + view.1
                            && m.x >= l.left
                            && m.x < l.left + view.0) =>
            {
                let (cw, ch) = cell.unwrap_or((8, 16));
                let point = crate::vector::Point::new(
                    (m.x.saturating_sub(l.left) as f32 + 0.5) * cw as f32,
                    (m.y.saturating_sub(l.top) as f32 + 0.5) * ch as f32,
                );
                if m.pressed {
                    if !m.drag {
                        doc.image_drag = Some((point, point));
                    } else if let Some((_, b)) = &mut doc.image_drag {
                        *b = point;
                    }
                    return true;
                }
                let Some((a, _)) = doc.image_drag.take() else {
                    return true;
                };
                if (point - a).length() < 4. {
                    p.crop = None;
                } else {
                    p.box_zoom(view, cell, a, point);
                }
            }
            Key::Char('1') => {
                zoom = 2;
                p.actual(view, cell, false);
            }
            Key::Char('w' | 'W') => {
                zoom = 1;
                p.actual(view, cell, true);
            }
            Key::Char('0' | 'f' | 'F') => p.crop = None,
            Key::Nav(k, m) if !m.ctrl => {
                zoom = img.zoom;
                let (x, y) = match k {
                    Nav::Up => (0, -1),
                    Nav::Down => (0, 1),
                    Nav::Left => (-2, 0),
                    Nav::Right => (2, 0),
                    Nav::Home => (isize::MIN, isize::MIN),
                    Nav::End => (0, isize::MAX),
                    Nav::PageDown => (0, view.1 as isize),
                    Nav::PageUp => (0, -(view.1 as isize)),
                    _ => return false,
                };
                p.pan(view, x, y);
            }
            _ => return false,
        }
        Arc::make_mut(img).fit(if p.crop.is_some() { zoom } else { 0 });
        if at_limit {
            self.status = "Maximum zoom".into();
        } else {
            self.status.clear();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn raster(den: usize) -> Image {
        let (width, height) = (1200 / den, 800 / den);
        Image {
            width,
            height,
            pixels: vec![[128, 128, 128, 255]; width * height],
            kind: "JPEG",
            mode: Mode::Auto,
            zoom: 0,
            x: 0,
            y: 0,
        }
    }
    fn reduced() -> Editor {
        let mut e = Editor::new(14, 48, Default::default());
        e.doc_mut().image = Some(raster(2).into());
        e.doc_mut().track_photo((1200, 800), 2).unwrap();
        e.doc_mut().readonly = true;
        e
    }
    #[test]
    fn writing_or_pinning_a_picture_invalidates_an_inflight_decode() {
        let mut e = reduced();
        e.update(Key::CtrlShift('s'));
        assert_eq!(e.photo_want(), Some(1));
        e.picture_busy = true;
        e.refined(1, Ok(raster(1)));
        assert_eq!(e.doc().image.as_ref().unwrap().width, 600);
        e.picture_busy = false;
        e.doc_mut()
            .picture
            .get_or_insert_with(Default::default)
            .saved();
        assert_eq!(e.photo_want(), None);
        e.refined(1, Ok(raster(1)));
        assert_eq!(e.doc().image.as_ref().unwrap().width, 600);
    }
    #[test]
    fn save_as_preserves_annotation_scale_and_frees_the_saved_copy_for_writes() {
        let mut e = reduced();
        e.doc_mut().photo.as_mut().unwrap().failed = true;
        assert!(e.doc().reduced_source());
        e.picture_saved(
            "/tmp/copy.jpg".into(),
            crate::document::Stamp {
                modified: std::time::UNIX_EPOCH,
                len: 100,
            },
            "JPEG",
        );
        assert_eq!(e.doc().photo.as_ref().unwrap().den, 2);
        assert!(!e.doc().reduced_source());
        assert!(!e.defer_picture(Action::Save));
        assert_eq!(e.photo_want(), None);
    }
    #[test]
    fn never_export_a_preview_or_publish_a_cancelled_result() {
        let mut e = reduced();
        assert!(e.update(Key::CtrlShift('s')).is_empty());
        assert_eq!(e.photo_want(), Some(1));
        assert!(e.dialog.is_none());
        e.update(Key::Esc);
        assert!(e.photo_want().is_none());
        e.refined(1, Ok(raster(1)));
        assert_eq!(e.doc().image.as_ref().unwrap().width, 600);
        e.update(Key::CtrlShift('s'));
        e.refined(1, Ok(raster(1)));
        assert_eq!(e.doc().image.as_ref().unwrap().width, 1200);
        assert_eq!(
            e.dialog.as_ref().unwrap().kind,
            crate::dialog::Kind::PictureSaveAs
        );
    }
    #[test]
    fn early_annotations_and_their_undo_stack_promote_together() {
        use crate::picture::{Point, Shape, Style, Tool};
        let mut e = reduced();
        e.caps.receive("[6;16;8t");
        e.caps.receive("_Gi=31;OK");
        e.update(Key::Char('e'));
        e.update(Key::Char('r'));
        assert!(e.editing_picture());
        let p = e.doc_mut().picture.as_mut().unwrap();
        for x in [8., 20.] {
            p.place(Shape::new(
                Tool::Pen,
                Style::default().decoded(2),
                Point::new(x, 10.),
            ));
        }
        assert!(e.update(Key::Ctrl('s')).is_empty());
        assert_eq!(e.photo_want(), Some(1));
        e.refined(1, Ok(raster(1)));
        let first = e.doc().picture.as_ref().unwrap().layers[0].clone();
        assert_eq!((first.a(), first.style.width), (Point::new(16., 20.), 3.));
        e.update(Key::Ctrl('z'));
        assert!(Arc::ptr_eq(
            &first,
            &e.doc().picture.as_ref().unwrap().layers[0]
        ));
        e.update(Key::Ctrl('y'));
        assert_eq!(
            e.doc().picture.as_ref().unwrap().layers[1].a(),
            Point::new(40., 20.)
        );
        assert_eq!(e.photo_want(), None);
    }
    #[test]
    fn invalid_or_changed_raster_cannot_start_an_edit() {
        let mut e = reduced();
        e.caps.receive("[6;16;8t");
        e.caps.receive("_Gi=31;OK");
        e.update(Key::Char('e'));
        assert_eq!(e.photo_want(), Some(1));
        assert!(!e.editing_picture());
        e.refined(1, Ok(raster(2)));
        assert!(e.doc().photo.as_ref().unwrap().failed);
        assert!(e.photo_want().is_none());
        e.update(Key::Char('e'));
        assert!(!e.editing_picture());
        assert!(e.status.contains("Revert"));
    }
    #[test]
    fn completing_a_deferred_edit_pins_the_fine_pixels() {
        let mut e = reduced();
        e.caps.receive("[6;16;8t");
        e.caps.receive("_Gi=31;OK");
        e.update(Key::Char('e'));
        e.refined(1, Ok(raster(1)));
        assert!(e.editing_picture());
        e.doc_mut().park_photo();
        assert_eq!(e.doc().image.as_ref().unwrap().width, 1200);
        assert_eq!(e.photo_want(), None);
    }
}
