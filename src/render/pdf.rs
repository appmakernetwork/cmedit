//! Terminal-scale layout map of text runs. This deliberately does not claim
//! that fonts, photographs or vector graphics have been rasterized.
use super::{Screen, Style};
use crate::{editor::Layout, formats::pdf::Preview};

pub fn thumbnail(s: &mut Screen, l: Layout, p: &Preview) {
    let scale = (l.view.width as f32 / p.width).min(2. * l.view.height as f32 / p.height);
    let w = ((p.width * scale).round() as usize).clamp(1, l.view.width);
    let h = ((p.height * scale * 0.5).round() as usize).clamp(1, l.view.height);
    let ox = l.left + (l.view.width - w) / 2;
    let oy = l.top + (l.view.height - h) / 2;
    let mut pixels = vec![255u8; w * h * 2];
    let mut work = 2_000_000usize;
    for mark in &p.ink {
        let x = (mark.x * scale).max(0.) as usize;
        let y = ((p.height - mark.y - mark.height) * scale).max(0.) as usize;
        let end = (((mark.x + mark.width) * scale).ceil() as usize).min(w);
        if x >= end || y >= h * 2 {
            continue;
        }
        let height = ((mark.height * scale * 0.65).ceil() as usize).max(1);
        let shade = if mark.height > 15. { 234 } else { 243 };
        for row in y..(y + height).min(2 * h) {
            if work < end - x {
                break;
            }
            work -= end - x;
            pixels[row * w + x..row * w + end].fill(shade);
        }
        if work == 0 {
            break;
        }
    }
    for y in 0..h {
        for x in 0..w {
            let i = 2 * y * w + x;
            s.put(oy + y, ox + x, '▀', Style::Pixels(pixels[i], pixels[i + w]));
        }
    }
}
