//! The original Workshop atlas in Cmedit.Workshop is six by three tiles.
//! The last four tools came after the bottom buttons in the source artwork.
use super::{Action, Canvas, Image, Pixel, Rect, Tool};
use crate::picture::{Point, paint::rounded};
use std::sync::OnceLock;

const EDGE: Pixel = [93, 112, 139, 255];
const DARK: Pixel = [14, 24, 42, 255];
const NAVY: Pixel = [25, 34, 54, 255];
const ACCENT: Pixel = [98, 197, 255, 255];
const SELECTED: Pixel = [33, 62, 99, 255];
const INK: Pixel = [236, 242, 255, 255];

fn atlas() -> &'static Image {
    static PNG: OnceLock<Image> = OnceLock::new();
    PNG.get_or_init(|| {
        let img = crate::formats::image::read(include_bytes!("../../../assets/workshop.png"))
            .expect("bundled CMeDit Workshop atlas");
        assert_eq!((img.width, img.height), (288, 144));
        img
    })
}

fn source(action: Action) -> Option<Rect> {
    use Action::{Fill, Pick, Redo, Undo};
    use Tool::*;
    let index = [
        Pick(Pen),
        Pick(Marker),
        Pick(Line),
        Pick(Arrow),
        Pick(Rect),
        Pick(Oval),
        Pick(Text),
        Pick(Number),
        Pick(Clone),
        Pick(Heal),
        Fill,
        Pick(Crop),
        Undo,
        Redo,
        Pick(Select),
        Pick(Erase),
        Pick(Blur),
        Pick(Pixelate),
    ]
    .iter()
    .position(|&a| a == action)?;
    Some(crate::dialog::Rect {
        x: index % 6 * 48,
        y: index / 6 * 48,
        w: 48,
        h: 48,
    })
}

fn inset(b: Rect, pad: usize) -> Rect {
    Rect {
        x: b.x + pad,
        y: b.y + pad,
        w: b.w.saturating_sub(2 * pad),
        h: b.h.saturating_sub(2 * pad),
    }
}
pub(super) fn cards(img: &mut Image, cw: usize, unit: usize) {
    let radius = 5 * unit;
    let rail = img.width.min(10 * cw);
    for (x, w, bg) in [
        (0, rail, DARK),
        (rail + cw, img.width.saturating_sub(rail + cw), NAVY),
    ] {
        if w != 0 {
            let b = Rect {
                x,
                y: 0,
                w,
                h: img.height,
            };
            rounded(img, b, radius, EDGE);
            rounded(img, inset(b, 1), radius - 1, bg);
        }
    }
}
// The grip, close, colour wells and swap arrows are drawn by ChromeGfx
// around the atlas buttons. Keep the same action boxes for pointer input.
pub(super) fn control(
    img: &mut Image,
    r: Rect,
    action: Action,
    active: bool,
    color: Pixel,
    unit: usize,
) -> bool {
    let cx = (r.x + r.w / 2) as f32;
    let cy = (r.y + r.h / 2) as f32;
    let at = |x: f32, y: f32| Point::new(cx + x, cy + y);
    let d = (r.w.min(r.h) as f32 * 0.2).max(1.);
    match action {
        Action::Handle => {
            let mut c = Canvas::new(img);
            for i in 0..5 {
                for sign in [-1., 1.] {
                    let p = Point::new(
                        r.x as f32 + r.w as f32 * (4 + i * 3) as f32 / 28.,
                        cy + unit as f32 * sign,
                    );
                    c.line(p, p, 1., [184, 204, 229, 255]);
                }
            }
        }
        Action::Palette | Action::Fold => {
            let mut c = Canvas::new(img);
            c.line(at(-d, -d), at(d, d), 1., INK);
            c.line(at(-d, d), at(d, -d), 1., INK);
        }
        Action::Swap => {
            rounded(img, inset(r, unit), d as usize, [39, 57, 86, 255]);
            let mut c = Canvas::new(img);
            for sign in [-1., 1.] {
                let end = (r.w.min(r.h) as f32 / 4.) * sign;
                let y = -sign * (r.h as f32 / 8.);
                c.line(at(-end, y), at(end, y), 1., INK);
                c.line(at(end, y), at(end * 0.52, y - end * 0.48), 1., INK);
            }
        }
        Action::Slot(_) | Action::Swatch(_) => {
            let pad = if active { unit + 1 } else { 1 };
            rounded(
                img,
                inset(r, 1),
                d as usize,
                if active { ACCENT } else { EDGE },
            );
            if active {
                rounded(img, inset(r, pad), d as usize, DARK);
            }
            rounded(img, inset(r, pad + 1), (d * 0.8) as usize, color);
        }
        _ => return false,
    }
    true
}

pub(super) fn button(
    img: &mut Image,
    rect: Rect,
    action: Action,
    active: bool,
    unit: usize,
) -> bool {
    let Some(src) = source(action) else {
        return false;
    };
    let pad = if rect.x == 0 { 2 * unit } else { 1 };
    let b = Rect {
        x: rect.x + pad,
        y: rect.y + 1,
        w: rect.w.saturating_sub(2 * unit + 1),
        h: rect.h.saturating_sub(2),
    };
    let radius = (rect.w.min(rect.h) / 5).max(1);
    if active {
        rounded(img, b, radius, ACCENT);
        rounded(img, inset(b, unit), radius, SELECTED);
    } else {
        rounded(img, b, radius, NAVY);
    }
    let side = (rect.w.min(rect.h) * 4 / 5).clamp(1, 48).min(b.w).min(b.h);
    let left = b.x + (b.w - side) / 2;
    let top = rect.y + rect.h / 2 - side / 2;
    let source = atlas();
    for y in 0..side {
        let start = (top + y) * img.width + left;
        for x in 0..side {
            let pixel = source.sample_box(src, x, y, side, side);
            Canvas::over(&mut img.pixels[start + x], pixel);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::Picture;

    #[test]
    fn buttons_match_the_original_atlas_and_mouse_rects() {
        let p = Picture::default();
        let atlas = atlas();
        // Palette order differs from atlas order after Heal. Check the
        // actual composed pixels, including both compact and large layouts.
        for (rows, cw, ch) in [(12, 8, 16), (22, 8, 16), (22, 10, 22), (22, 16, 32)] {
            let r = Rect {
                x: 5,
                y: 2,
                w: 10,
                h: rows,
            };
            let controls = p.controls(r);
            let img = p.palette_image(r, cw, ch);
            let mut buttons: Vec<_> = controls
                .iter()
                .filter(|c| source(c.action).is_some())
                .collect();
            buttons.sort_by_key(|c| (c.rect.y, c.rect.x));
            assert_eq!(buttons.len(), 18);
            let unit = ch / 8;
            for (c, n) in buttons
                .iter()
                .zip([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 15, 16, 17, 10, 11, 12, 13])
            {
                let src = Rect {
                    x: n % 6 * 48,
                    y: n / 6 * 48,
                    w: 48,
                    h: 48,
                };
                assert_eq!(source(c.action), Some(src));
                let (w, h) = (c.rect.w * cw, c.rect.h * ch);
                let side = (w.min(h) * 4 / 5).min(48);
                let pad = if c.rect.x == r.x { unit * 2 } else { 1 };
                let left = (c.rect.x - r.x) * cw + pad + (w - 2 * unit - 1 - side) / 2;
                let top = (c.rect.y - r.y) * ch + h / 2 - side / 2;
                let (x, y) = (r.x + (left + side / 2) / cw, r.y + (top + side / 2) / ch);
                assert_eq!(
                    controls
                        .iter()
                        .find(|b| b.rect.contains(x, y))
                        .unwrap()
                        .action,
                    c.action
                );
                let mut visible = 0;
                for y in 0..side {
                    for x in 0..side {
                        let pixel = atlas.sample_box(src, x, y, side, side);
                        if pixel[3] > 0 {
                            let mut expected = if n == 0 { SELECTED } else { NAVY };
                            Canvas::over(&mut expected, pixel);
                            assert_eq!(
                                img.pixels[(top + y) * img.width + left + x],
                                expected,
                                "{:?} at ({x},{y}) size {side}",
                                c.action
                            );
                            visible += 1;
                        }
                    }
                }
                assert!(visible > 0, "blank button {:?}", c.action);
            }
        }
    }
}
