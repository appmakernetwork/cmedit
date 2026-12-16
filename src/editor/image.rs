use super::{Editor, Effect};
use crate::{
    caps::Protocol,
    formats::image::{Image, Mode},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Playback {
    /// Every frame goes up once. Kitty owns the clock.
    Terminal,
    /// Pre-uploaded static images, one placement change per frame.
    Swap(u32),
    /// ASCII, half-block cells, sixel or a native window.
    Repaint(u32),
}
use crate::input::{Button, Key, Nav};

impl Editor {
    pub fn image_protocol(&self) -> Option<(crate::caps::Protocol, usize, usize)> {
        let (p, w, h) = self.caps.pixels()?;
        let v = self.layout().view;
        let width = w.checked_mul(v.width)?;
        let height = h.checked_mul(v.height)?;
        if width > 4096 || height > 4096 {
            return None;
        }
        // A Kitty image can use a smaller upload without changing the
        // cell geometry used to hit-test it. Sixel is always 1:1.
        (width * height <= crate::caps::STILL_PIXELS
            || self.can_graphics()
            || self.doc().showing_vector() && self.doc().pages().is_none())
        .then_some((p, w, h))
    }
    pub(crate) fn overlay_protocol(&self, img: &Image) -> Option<(Protocol, usize, usize)> {
        if self.loading.is_some() {
            return None;
        }
        let (protocol, cell_w, cell_h) = self.image_protocol()?;
        if (img.mode != Mode::Auto && !self.editing_picture())
            || !self.graphical_ui() && (self.menu.is_some() || self.has_modal())
            || self.panel.visible
            || self.rows < 4
            || self.cols < 8
        {
            return None;
        }
        Some((protocol, cell_w, cell_h))
    }
    pub(crate) fn playback(&self) -> Option<Playback> {
        let animation = self.doc().playing()?;
        let img = self.doc().image.as_ref()?;
        if self.loading.is_some() || self.rows < 4 || self.cols < 8 {
            return None;
        }
        let v = self.layout().view;
        if v.width == 0 || v.height == 0 {
            return None;
        }
        let delay = animation.delay();
        match self.overlay_protocol(img) {
            Some((Protocol::Kitty, cw, ch)) if !self.caps.windowed() => {
                let g = img.pixel_geometry(v.width, v.height, cw, ch);
                if g.width > v.width
                    || g.height > v.height
                    || self.doc().photo.as_ref().is_some_and(|p| p.crop.is_some())
                {
                    // Zoomed crops would need a full new transmission per tick.
                    None
                } else if self.caps.kitty_animation() {
                    Some(Playback::Terminal)
                } else {
                    Some(Playback::Swap(delay.max(50)))
                }
            }
            Some((Protocol::Sixel, cw, ch)) => {
                let floor = (v.width * cw * v.height * ch / 5000) as u32;
                Some(Playback::Repaint(delay.max(100).max(floor)))
            }
            _ => Some(Playback::Repaint(delay.max(50))),
        }
    }

    /// Timer identity includes the active document and frame. A stale timer
    /// cannot advance a newly loaded view, a pinned edit or a terminal loop.
    pub(crate) fn image_timer(&self) -> Option<(u64, usize, u32)> {
        let delay = match self.playback()? {
            Playback::Terminal => return None,
            Playback::Repaint(ms) | Playback::Swap(ms) => ms,
        };
        Some((self.doc().id, self.doc().playing()?.index(), delay))
    }
    pub(crate) fn tick_image(&mut self, timer: (u64, usize, u32)) -> bool {
        if self.image_timer() != Some(timer) {
            return false;
        }
        self.doc_mut().advance_frame();
        true
    }
    pub(super) fn image_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        if let Some(effects) = self.picture_key(key) {
            return Some(effects);
        }
        // Reuse the source-pixel crop for ordinary pictures too. A
        // 1:1 decode needs no refinement worker. Keep annotated pictures
        // on the annotation canvas so ink and pixels share a transform.
        if let Key::Mouse(m) = key
            && matches!(m.button, Button::WheelUp | Button::WheelDown)
            && self.doc().photo.is_none()
            && self.doc().picture.is_none()
            && let Some(img) = self.doc().image.as_ref().filter(|im| im.zoom == 0)
        {
            let l = self.layout();
            let dims = (img.width, img.height);
            if (l.left..l.left + l.view.width).contains(&m.x)
                && (l.top..l.top + l.view.height).contains(&m.y)
            {
                let _ = self.doc_mut().track_photo(dims, 1);
            }
        }
        if self.doc().photo.is_some()
            && !self.doc().picture.as_ref().is_some_and(|p| p.pinned())
            && self.photo_key(key)
        {
            return Some(vec![]);
        }
        let l = self.layout();
        let protocol = self.image_protocol();
        let pixels = protocol.is_some();
        let grid = self.vector_grid();
        let doc = self.doc_mut();
        let img = std::sync::Arc::make_mut(doc.image.as_mut()?);
        let (w, h) = (l.view.width, l.view.height);
        let g = match (protocol, img.mode) {
            (Some((_, cw, ch)), crate::formats::image::Mode::Auto) => {
                img.pixel_geometry(w, h, cw, ch)
            }
            _ => img.geometry(w, h),
        };
        img.x = g.left;
        img.y = g.top;
        match key {
            Key::Char('a' | 'A') => {
                img.mode = img.mode.next(pixels);
                self.status = match img.mode {
                    crate::formats::image::Mode::Ascii => "Image view: ASCII",
                    crate::formats::image::Mode::Colour => "Image view: colour (half-block)",
                    crate::formats::image::Mode::Auto => "Image view: pixels",
                }
                .into();
                return Some(vec![]);
            }
            Key::Char('w' | 'W') => img.fit(1),
            Key::Char('0' | 'f' | 'F') => img.fit(0),
            Key::Char('1') => img.fit(2),
            Key::Char('+' | '=') => img.fit(match img.zoom {
                0..=2 => 3,
                z => z + 1,
            }),
            Key::Char('-' | '_') => img.fit(match img.zoom {
                1..=3 => 0,
                z => z - 1,
            }),
            Key::Nav(Nav::Home, _) => {
                img.x = 0;
                img.y = 0;
            }
            Key::Nav(Nav::End, _) => img.y = g.height,
            Key::Nav(Nav::Down, _) => img.y += 1,
            Key::Nav(Nav::Up, _) => img.y = img.y.saturating_sub(1),
            Key::Nav(Nav::Right, _) => img.x += 2,
            Key::Nav(Nav::Left, _) => img.x = img.x.saturating_sub(2),
            Key::Nav(Nav::PageDown, m) if !m.ctrl => img.y += h,
            Key::Nav(Nav::PageUp, m) if !m.ctrl => img.y = img.y.saturating_sub(h),
            Key::Mouse(m)
                if (m.y == 0 || m.x < l.sidebar || m.y + 1 == l.rows)
                    && (m.pressed || doc.image_drag.is_none()) =>
            {
                return None;
            }
            Key::Mouse(m) if m.button == Button::WheelUp => img.y = img.y.saturating_sub(3),
            Key::Mouse(m) if m.button == Button::WheelDown => img.y += 3,
            Key::Mouse(m) if doc.picture.is_none() && (m.button == Button::Left || !m.pressed) => {
                use crate::vector::Point;
                let point = Point::new(
                    (m.x.saturating_sub(l.left) as f32 + 0.5) * grid.cw as f32,
                    (m.y.saturating_sub(l.top) as f32 + 0.5) * grid.ch as f32,
                );
                if m.pressed {
                    if !m.drag {
                        doc.image_drag = Some((point, point))
                    } else if let Some((_, b)) = &mut doc.image_drag {
                        *b = point
                    }
                } else if let Some((a, last)) = doc.image_drag.take() {
                    // Releasing in the footer completes the drag at its last
                    // image position. The shortcut under it owns no press.
                    let point = if m.y >= l.top + h || m.y < l.top || m.x < l.left {
                        last
                    } else {
                        point
                    };
                    let span = point - a;
                    if span.length() < 4. {
                        img.fit(0)
                    } else {
                        let (dx, dy) = (grid.cw as f32, grid.ch as f32);
                        let geom = |img: &crate::formats::image::Image| match (protocol, img.mode) {
                            (Some((_, cw, ch)), crate::formats::image::Mode::Auto) => {
                                img.pixel_geometry(w, h, cw, ch)
                            }
                            _ => img.geometry(w, h),
                        };
                        let k = (dx * w as f32 / span.x.abs().max(1.))
                            .min(dy * h as f32 / span.y.abs().max(1.));
                        let target = g.width as f32 * k;
                        img.fit(0);
                        let ratio = target / geom(img).width as f32;
                        img.fit(2 + (ratio.ln() / 1.25f32.ln()).round().clamp(1., 25.) as i8);
                        let new = geom(img);
                        let center = (point + a) * 0.5;
                        let left = |c: f32, pan: usize, old: usize, new: usize, n: usize| {
                            (((c + pan as f32 - (n.saturating_sub(old) / 2) as f32) * new as f32
                                / old as f32)
                                - n as f32 / 2.)
                                .round() as usize
                        };
                        img.x = left(center.x / dx, g.left, g.width, new.width, w);
                        img.y = left(center.y / dy, g.top, g.height, new.height, h);
                    }
                }
            }
            Key::Mouse(_) => return Some(vec![]),
            Key::Char(_)
            | Key::Alt('t' | 'T' | 'z' | 'Z')
            | Key::Function(3, _)
            | Key::Ctrl('f' | 'r' | 'g' | 'a' | 'v' | 'c' | 's' | 'x')
            | Key::CtrlShift('s')
            | Key::Nav(Nav::Insert | Nav::Delete, _)
            | Key::Paste(_)
            | Key::Truncated(_) => {
                self.status =
                    "Read-only image   W fit width   0 fit   1 actual   +/- zoom   Arrows pan"
                        .into();
                return Some(vec![]);
            }
            _ => return None,
        }
        let g = match (protocol, img.mode) {
            (Some((_, cw, ch)), crate::formats::image::Mode::Auto) => {
                img.pixel_geometry(w, h, cw, ch)
            }
            _ => img.geometry(w, h),
        };
        img.x = g.left;
        img.y = g.top;
        self.status.clear();
        Some(vec![])
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;
    use crate::{caps::Caps, render::Renderer};
    fn animated() -> Editor {
        let mut e = Editor::new(24, 80, Default::default());
        let imgs = [500, 5, 100]
            .into_iter()
            .enumerate()
            .map(|(i, ms)| {
                (
                    Image {
                        width: 64,
                        height: 32,
                        pixels: vec![[i as u8 * 99, 0, 0, 255]; 64 * 32],
                        mode: Mode::Auto,
                        kind: "GIF",
                        zoom: 0,
                        x: 0,
                        y: 0,
                    },
                    ms,
                )
            })
            .collect();
        e.doc_mut().load_frames(imgs);
        e.doc_mut().readonly = true;
        e
    }
    fn kitty(e: &mut Editor, name: &str) {
        for s in ["[6;16;8t", "_Gi=31;OK", &format!("P>|{name}")] {
            e.caps.receive(s)
        }
    }
    #[test]
    fn tick_advances_wraps_and_retains_view_without_copying() {
        let mut e = animated();
        let original = e.doc().image.as_ref().unwrap().pixels.as_ptr();
        e.update(Key::Char('a'));
        e.update(Key::Char('w'));
        for (i, delay) in [500, 50, 100].into_iter().enumerate() {
            let key = e.image_timer().unwrap();
            assert_eq!(key, (e.doc().id, i, delay));
            assert!(e.tick_image(key));
            assert!(!e.tick_image(key));
            let img = e.doc().image.as_ref().unwrap();
            assert_eq!(img.pixels[0][0], ((i + 1) % 3 * 99) as u8);
            assert_eq!(img.mode, Mode::Ascii);
            assert_eq!(img.zoom, 1);
        }
        assert_eq!(e.doc().image.as_ref().unwrap().pixels.as_ptr(), original);
        let prev = e.image_timer().unwrap();
        e.doc_mut().id += 1;
        assert!(!e.tick_image(prev));
        let snapshot = (**e.doc().image.as_ref().unwrap()).clone();
        e.doc_mut().load_frames(vec![(snapshot, 0)]);
        assert!(e.image_timer().is_none());
    }

    #[test]
    fn only_real_kitty_runs_a_native_loop() {
        let mut e = animated();
        let stale = e.image_timer().unwrap();
        e.caps.receive("P>|kitty(0.32.2)");
        assert!(e.image_timer().is_some());
        kitty(&mut e, "KiTTY(0.40.0)");
        assert_eq!(e.playback(), Some(Playback::Terminal));
        assert!(!e.tick_image(stale));
        let mut r = Renderer::default();
        let initial = r.frame(&e);
        assert_eq!(initial.matches("\x1b_Ga=f,i=1,").count(), 2);
        assert!(initial.contains("Ga=a,i=1,q=2,r=1,z=500"));
        assert!(initial.contains("Ga=a,i=1,q=2,s=3,v=1"));
        assert!(initial.contains("Ga=f,q=2,m=0;"));
        assert!(!r.frame(&e).contains("_Ga="));
        std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap()).fit(27);
        assert_eq!(e.playback(), None);
        let still = r.frame(&e);
        assert!(still.contains("Ga=T,"));
        assert!(!still.contains("Ga=f,"));
        kitty(&mut e, "Ghostty 1.1");
        assert!(e.image_timer().is_none());
        e.update(Key::Char('a'));
        assert!(e.image_timer().is_some());
    }
    #[test]
    fn static_kitty_reuses_payload_and_pins_an_edit() {
        let mut e = animated();
        for name in ["ghostty 1.1", "WezTerm", "Konsole"] {
            kitty(&mut e, name);
            assert_eq!(e.playback(), Some(Playback::Swap(500)));
        }
        let mut r = Renderer::default();
        let upload = r.frame(&e);
        assert_eq!(upload.matches("Ga=t,f=32").count(), 3);
        assert!(upload.contains("Ga=p,q=2,i=1,C=1,"));
        assert!(e.tick_image(e.image_timer().unwrap()));
        let swap = r.frame(&e);
        assert!(swap.contains("Ga=d,d=i,q=2,i=1"));
        assert!(swap.contains("Ga=p,q=2,i=2,C=1,"));
        assert!(!swap.contains("d=A") && !swap.contains("Ga=t") && swap.len() < 256);
        let stale = e.image_timer().unwrap();
        e.update(Key::Char('e'));
        assert!(e.editing_picture());
        assert!(!e.tick_image(stale));
        assert!(r.frame(&e).contains("Ga=T,"));
        e.update(Key::Esc);
        assert_eq!(e.image_timer(), Some(stale));
        e.doc_mut().picture.as_mut().unwrap().saved();
        assert_eq!(e.image_timer(), None);
    }
    #[test]
    fn sixel_and_desktop_repaint_on_frame_changes() {
        let mut e = animated();
        e.caps.receive("[?62;4;22c");
        e.caps.receive("[6;16;8t");
        let mut r = Renderer::default();
        assert!(r.frame(&e).contains("\x1bP0;"));
        assert!(e.tick_image(e.image_timer().unwrap()));
        assert!(e.image_timer().unwrap().2 >= 100);
        assert!(r.frame(&e).contains("\x1bP0;"));
        e.caps = Caps::window((8, 16));
        assert_eq!(e.playback(), Some(Playback::Repaint(50)));
    }
}
