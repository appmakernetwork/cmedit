//! Small independent sprites for brush, aligned source and blinking caret.
//! Kitty repositions a cached sprite. Sixel replaces only the touched cells,
//! restoring the pixels underneath on movement, hiding and focus loss.
use super::{Editor, Image, Mode, Placement, Transport};
use crate::picture::{Picture, Point, Tool, paint::Canvas};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::render) enum Icon {
    Ring(usize),
    Cross,
    Caret(usize, bool),
    /// The badge the number tool would place: diameter, number, colour,
    /// digit outline and its stroke.
    Stamp(usize, u32, crate::picture::Pixel, u8, i8),
}
impl Icon {
    fn id(self) -> u32 {
        match self {
            Self::Ring(_) => 99993,
            Self::Stamp(..) => 99992,
            Self::Cross => 99994,
            Self::Caret(_, empty) => {
                if empty {
                    99970
                } else {
                    99971
                }
            }
        }
    }
    fn size(self) -> (usize, usize) {
        match self {
            Self::Ring(d) | Self::Stamp(d, ..) => (d + 5, d + 5),
            Self::Cross => (17, 17),
            Self::Caret(h, _) => (3, h),
        }
    }
    pub(in crate::render) fn image(self) -> Image {
        let (w, h) = self.size();
        let mut img = Image {
            mode: Mode::Auto,
            kind: "Sprite",
            pixels: vec![[0; 4]; w * h],
            width: w,
            height: h,
            x: 0,
            y: 0,
            zoom: 0,
        };
        if let Self::Stamp(d, number, color, badge_outline, badge_stroke) = self {
            // Draw the badge itself, translucent, inside the usual ring.
            let mut badge = crate::picture::Shape::new(
                Tool::Number,
                crate::picture::Style {
                    color,
                    width: d as f32 / 8.,
                    badge_outline,
                    badge_stroke,
                    ..Default::default()
                },
                Point::new((w / 2) as f32, (h / 2) as f32),
            );
            badge.text = number.to_string();
            Canvas::new(&mut img).shape(&badge, None);
            for p in &mut img.pixels {
                p[3] = (u16::from(p[3]) * 3 / 5) as u8
            }
        }
        for y in 0..h {
            for x in 0..w {
                let dx = x.abs_diff(w / 2) as f32;
                let dy = y.abs_diff(h / 2) as f32;
                let distance = match self {
                    Self::Ring(d) | Self::Stamp(d, ..) => (dx.hypot(dy) - d as f32 * 0.5).abs(),
                    Self::Cross => dx.min(dy),
                    Self::Caret(..) => dx,
                };
                if distance < 0.66 {
                    img.pixels[y * w + x] = [255; 4]
                } else if distance < 1.65 {
                    img.pixels[y * w + x] = [0, 0, 0, 220]
                }
            }
        }
        img
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    icon: Icon,
    x: i32,
    y: i32,
}
impl Mark {
    fn clipped(self, p: Placement) -> Option<(usize, usize, usize, usize)> {
        let (w, h) = self.icon.size();
        let x = self.x.max(0) as usize;
        let y = self.y.max(0) as usize;
        let right = ((self.x + w as i32).max(0) as usize).min(p.w * p.cell_w);
        let bottom = ((self.y + h as i32).max(0) as usize).min(p.h * p.cell_h);
        if x >= right || y >= bottom {
            return None;
        }
        Some((x, y, right - x, bottom - y))
    }
    fn place(self, p: Placement, out: &mut String) {
        if let Some((x, y, w, h)) = self.clipped(p) {
            let id = self.icon.id();
            let (cw, ch) = (p.cell_w, p.cell_h);
            let (sx, sy) = (x as i32 - self.x, y as i32 - self.y);
            let _ = write!(
                out,
                "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={id},p=1,x={sx},y={sy},w={w},h={h},X={},Y={},z=5\x1b\\\x1b8",
                p.y + y / ch + 1,
                p.x + x / cw + 1,
                x % cw,
                y % ch
            );
        }
    }
    fn damage(self, p: Placement) -> Option<crate::dialog::Rect> {
        let (x, y, w, h) = self.clipped(p)?;
        let (cw, ch) = (p.cell_w, p.cell_h);
        let (dx, dy) = (x / cw, y / ch);
        Some(crate::dialog::Rect {
            x: dx,
            y: dy,
            w: (x + w).div_ceil(cw) - dx,
            h: (y + h).div_ceil(ch) - dy,
        })
    }
    fn patch(
        r: crate::dialog::Rect,
        p: Placement,
        img: &Image,
        edit: &Picture,
        live: Option<&super::Live>,
        draw: &[Option<Self>; 3],
        out: &mut String,
    ) {
        let (cw, ch) = (p.cell_w, p.cell_h);
        let (dx, dy) = (r.x, r.y);
        let sub = Placement {
            x: p.x + dx,
            y: p.y + dy,
            pan_x: p.pan_x + dx,
            pan_y: p.pan_y + dy,
            w: r.w,
            h: r.h,
            ..p
        };
        let mut surface = sub.composite(img, edit, false, live);
        let mut canvas = Canvas::new(&mut surface);
        for marker in draw.iter().flatten() {
            let stamp = marker.icon.image();
            for (i, pixel) in stamp.pixels.iter().enumerate() {
                if pixel[3] > 0 {
                    canvas.dot(
                        marker.x + (i % stamp.width) as i32 - (dx * cw) as i32,
                        marker.y + (i / stamp.width) as i32 - (dy * ch) as i32,
                        *pixel,
                        1.,
                    )
                }
            }
        }
        // Transparent sixels do not erase existing ink. Clear exactly
        // the cells of this patch, then put the composed pixels back.
        out.push_str("\x1b7\x1b[0m");
        for row in 0..sub.h {
            let _ = write!(
                out,
                "\x1b[{};{}H\x1b[{}X",
                sub.y + 1 + row,
                sub.x + 1,
                sub.w
            );
        }
        let _ = write!(out, "\x1b[{};{}H", sub.y + 1, sub.x + 1);
        Placement::tile(
            &surface,
            crate::dialog::Rect {
                x: 0,
                y: 0,
                w: sub.w,
                h: sub.h,
            },
            cw,
            ch,
            out,
        );
        out.push_str("\x1b8")
    }
}
#[derive(Default)]
pub(in crate::render) struct Sprites {
    cache: [Option<Icon>; 3],
    shown: [Option<Mark>; 3],
}
impl Sprites {
    fn wanted(e: &Editor, p: Placement, img: &Image, edit: &Picture) -> [Option<Mark>; 3] {
        let mut wanted = [None; 3];
        if !edit.editing || !e.focused || e.terminal.focused || edit.source_pick || edit.cropping {
            return wanted;
        }
        let (sx, sy) = (
            (p.cell_w * p.full_w) as f32 / img.width as f32,
            (p.cell_h * p.full_h) as f32 / img.height as f32,
        );
        let screen = |q: Point| {
            (
                (q.x * sx).floor() as i32 - (p.cell_w * p.pan_x) as i32,
                (q.y * sy).floor() as i32 - (p.cell_h * p.pan_y) as i32,
            )
        };
        if let Some(text) = edit.text.as_ref()
            && let Some(s) = edit.draft.as_ref()
        {
            if e.caret_visible {
                let (x, y) = screen(s.caret(text.cursor));
                wanted[2] = Some(Mark {
                    x: x - 1,
                    y,
                    icon: Icon::Caret(
                        (s.style.size * sy).round().clamp(3., 1024.) as usize,
                        text.text.is_empty(),
                    ),
                })
            }
        } else if let Some(q) = if edit.dragging && matches!(edit.tool, Tool::Heal | Tool::Clone) {
            edit.pointer
        } else if !edit.dragging {
            edit.hover
        } else {
            None
        } && edit.tool.hovers()
        {
            let (x, y) = screen(q);
            let den = e.doc().photo.as_ref().map_or(1, |photo| photo.den.max(1));
            if edit.tool == Tool::Number {
                let style = edit.style.decoded(den);
                let shape = crate::picture::Shape::new(Tool::Number, style, q);
                let diameter = (2. * shape.badge_radius(sx)).round().clamp(2., 1020.) as usize;
                let icon = Icon::Stamp(
                    diameter,
                    edit.number,
                    style.color,
                    style.badge_outline,
                    style.badge_stroke,
                );
                let centre = (icon.size().0 / 2) as i32;
                wanted[0] = Some(Mark {
                    icon,
                    x: x - centre,
                    y: y - centre,
                });
                return wanted;
            }
            let size = edit.brush as f32 / den as f32;
            let size = if matches!(edit.tool, Tool::Clone | Tool::Heal) {
                size.max(2.)
            } else {
                size
            };
            let diameter = (size * sx).round().clamp(2., 1020.) as usize;
            // Centre on the same pixel as Icon::image, including the
            // padding before division for odd brush diameters.
            let icon = Icon::Ring(diameter);
            let centre = (icon.size().0 / 2) as i32;
            wanted[0] = Some(Mark {
                icon,
                x: x - centre,
                y: y - centre,
            });
        }
        if matches!(edit.tool, Tool::Heal | Tool::Clone) && edit.text.is_none() {
            let source = if edit.dragging {
                edit.draft
                    .as_ref()
                    .and_then(|s| edit.retouch_offset(s.a()))
                    .zip(edit.pointer)
                    .map(|(d, q)| Point::new(q.x + d.x, q.y + d.y))
            } else if let Some(d) = edit.source_offset {
                edit.hover.map(|q| Point::new(q.x + d.x, q.y + d.y))
            } else {
                edit.source
            };
            if let Some(q) = source {
                let (x, y) = screen(q);
                wanted[1] = Some(Mark {
                    icon: Icon::Cross,
                    x: x - 8,
                    y: y - 8,
                });
            }
        }
        wanted
    }
    pub(in crate::render) fn native(
        e: &Editor,
        p: Placement,
        img: &Image,
        edit: &Picture,
    ) -> Vec<(Icon, crate::dialog::Rect, usize, usize)> {
        let base = p.native_rect();
        Self::wanted(e, p, img, edit)
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let (x, y, w, h) = m.clipped(p)?;
                Some((
                    m.icon,
                    crate::dialog::Rect {
                        x: x + base.x,
                        y: y + base.y,
                        w,
                        h,
                    },
                    (x as i32 - m.x) as usize,
                    (y as i32 - m.y) as usize,
                ))
            })
            .collect()
    }
    pub(in crate::render) fn update(
        &mut self,
        e: &Editor,
        placement: Option<Placement>,
        changed: bool,
        live: Option<&super::Live>,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if changed {
            if matches!(self.cache[0],Some(Icon::Ring(d)|Icon::Stamp(d,..)) if d>500) {
                out.truncate(out.len() - "\x1b[?2026l".len());
                out.push_str("\x1b_Ga=d,d=I,q=2,i=99993\x1b\\\x1b[?2026l");
            }
            *self = Self::default()
        }
        let (Some(p), Some(img), Some(edit)) = (
            placement,
            e.doc().image.as_deref(),
            e.doc().picture.as_deref(),
        ) else {
            return;
        };
        let wanted = Self::wanted(e, p, img, edit);
        if wanted == self.shown {
            return;
        }
        const END: &str = "\x1b[?2026l";
        out.truncate(out.len() - END.len());
        for (i, &next) in wanted.iter().enumerate() {
            let prior = self.shown[i];
            if prior == next {
                continue;
            }
            if p.kitty() {
                if let Some(old) = prior {
                    let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={}\x1b\\", old.icon.id());
                    if matches!(old.icon,Icon::Ring(r)|Icon::Stamp(r,..) if r>500) && next.is_none()
                    {
                        let _ = write!(out, "\x1b_Ga=d,d=I,q=2,i={}\x1b\\", old.icon.id());
                        self.cache[i] = None
                    }
                }
                if let Some(mark) = next {
                    if Some(mark.icon) != self.cache[i] {
                        tx.upload(out, mark.icon.id(), &mark.icon.image());
                        self.cache[i] = Some(mark.icon);
                    }
                    mark.place(p, out)
                }
            } else {
                let before = prior.and_then(|m| m.damage(p));
                let after = next.and_then(|m| m.damage(p));
                if let (Some(a), Some(b)) = (before, after)
                    && a.x <= b.x + b.w
                    && b.x <= a.x + a.w
                    && a.y <= b.y + b.h
                    && b.y <= a.y + a.h
                {
                    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                    let rect = crate::dialog::Rect {
                        x,
                        y,
                        w: (a.x + a.w).max(b.x + b.w) - x,
                        h: (a.y + a.h).max(b.y + b.h) - y,
                    };
                    Mark::patch(rect, p, img, edit, live, &wanted, out);
                } else {
                    for rect in before.into_iter().chain(after) {
                        Mark::patch(rect, p, img, edit, live, &wanted, out);
                    }
                }
            }
        }
        self.shown = wanted;
        out.push_str(END)
    }
}

#[cfg(test)]
mod tests {
    use super::Icon;

    #[test]
    fn the_number_stamp_previews_a_translucent_badge_inside_the_ring() {
        let red = [0xe5, 0x39, 0x35, 255];
        let img = Icon::Stamp(80, 7, red, 0, 10).image();
        assert_eq!((img.width, img.height), (85, 85));
        let at = |x: usize, y: usize| img.pixels[y * 85 + x];
        // The disc is the badge colour at 60%, the digit contrasts with
        // it and the outer ring stays opaque.
        assert_eq!(at(20, 42), [0xe5, 0x39, 0x35, 153]);
        assert!(img.pixels.contains(&[255, 255, 255, 153]));
        assert_eq!(at(42 + 40, 42), [255; 4]);
    }
}
