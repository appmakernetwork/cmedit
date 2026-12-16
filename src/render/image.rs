//! Half-block fallback for a terminal with no graphics protocols. Work is
//! bounded by the viewport even when the entire source fits into a few cells.
use super::{Screen, Style};
use crate::{editor::Layout, formats::image::Image};

#[cfg(test)]
thread_local! {
    pub(super) static CELL_DRAWS:std::cell::Cell<(usize,usize,usize)>=const{std::cell::Cell::new((0,0,0))};
}
fn index([r, g, b]: [u32; 3]) -> u8 {
    let gray = (r * 3 + g * 6 + b) / 10;
    if r.max(g).max(b) - r.min(g).min(b) < 10 {
        return match gray {
            0..=4 => 16,
            244.. => 231,
            _ => 232 + ((gray - 3) / 10).min(23) as u8,
        };
    }
    let channel = |x| match x {
        0..=47 => 0,
        48..=114 => 1,
        115..=154 => 2,
        155..=194 => 3,
        195..=234 => 4,
        _ => 5,
    };
    16 + 36 * channel(r) + 6 * channel(g) + channel(b)
}
fn sample(
    img: &Image,
    src: crate::dialog::Rect,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> [u32; 3] {
    let (nx, ny) = (src.w.div_ceil(w).min(4), src.h.div_ceil(h).min(4));
    let bg = if (x / 4 + y / 4).is_multiple_of(2) {
        50
    } else {
        65
    };
    let mut total = [0u32; 3];
    for j in 0..ny {
        let sy = src.y + ((2 * (y * ny + j) + 1) * src.h) / (2 * h * ny);
        for i in 0..nx {
            let sx = src.x + ((2 * (x * nx + i) + 1) * src.w) / (2 * w * nx);
            let rgb = img.pixels[sy * img.width + sx];
            let a = rgb[3] as u32;
            for k in 0..3 {
                total[k] += a * rgb[k] as u32 + (255 - a) * bg;
            }
        }
    }
    total.map(|c| c / (255 * (nx * ny) as u32))
}
pub fn draw(s: &mut Screen, l: Layout, img: &Image, photo: Option<&crate::document::photo::Photo>) {
    if let Some(p) = photo {
        let r = p.cell_fit((l.view.width, l.view.height), None);
        draw_placed(
            s,
            l,
            img,
            crate::formats::image::Geometry {
                width: r.w,
                height: r.h.div_ceil(2),
                left: 0,
                top: 0,
            },
            Some(p.source()),
            img.mode,
            false,
        )
    } else {
        draw_placed(
            s,
            l,
            img,
            img.geometry(l.view.width, l.view.height),
            None,
            img.mode,
            false,
        )
    }
}
pub fn draw_vector(
    s: &mut Screen,
    l: Layout,
    img: &Image,
    mode: crate::formats::image::Mode,
    strip: bool,
) {
    // Already rasterised to its final pixel dimensions.
    draw_placed(
        s,
        l,
        img,
        crate::formats::image::Geometry {
            left: 0,
            top: 0,
            width: img.width,
            height: img.height / 2,
        },
        None,
        mode,
        strip,
    )
}
fn draw_placed(
    s: &mut Screen,
    l: Layout,
    img: &Image,
    g: crate::formats::image::Geometry,
    source: Option<crate::dialog::Rect>,
    mode: crate::formats::image::Mode,
    strip: bool,
) {
    let source = source.unwrap_or(crate::dialog::Rect {
        x: 0,
        y: 0,
        w: img.width,
        h: img.height,
    });
    let (w, h) = (l.view.width, l.view.height);
    #[cfg(test)]
    CELL_DRAWS.set((CELL_DRAWS.get().0 + 1, w, h));
    let (ox, oy) = (
        l.left + w.saturating_sub(g.width) / 2,
        l.top + h.saturating_sub(g.height) / 2,
    );
    for y in 0..g.height.min(h) {
        for x in 0..g.width.min(w) {
            let pixel = |row| {
                sample(
                    img,
                    source,
                    x + g.left,
                    (y + g.top) * 2 + row,
                    g.width,
                    g.height * 2,
                )
            };
            // Snap the strip's paper edge to a whole terminal row. A gap
            // starting on the lower half still needs one full blank row.
            // Ordinary transparent artwork keeps its checkerboard.
            if strip && img.pixels[2 * y * img.width + x][3] == 0 {
                continue;
            }
            let a = pixel(0);
            let b = if strip && img.pixels[(2 * y + 1) * img.width + x][3] == 0 {
                a
            } else {
                pixel(1)
            };
            if mode == crate::formats::image::Mode::Ascii {
                let luma = |p: [u32; 3]| p[0] * 3 + p[1] * 6 + p[2];
                let ramp = b" .:-=+*#%@";
                let c =
                    ramp[((luma(a) + luma(b)) as usize * ramp.len() / 5120).min(ramp.len() - 1)];
                s.put(oy + y, ox + x, c as char, Style::Text);
            } else {
                s.put(oy + y, ox + x, '▀', Style::Pixels(index(a), index(b)));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette() {
        assert_eq!(index([255, 0, 0]), 196);
        assert_eq!(index([0, 0, 255]), 21);
        assert_eq!(index([255, 255, 255]), 231);
        assert_eq!(index([0, 0, 0]), 16);
    }
}
