//! TextOverlaySpec's interval oracle. Rust uses a layered compositor.
//! Read back the visible runs of the text layer after real clipped blits.
use super::{Content, Layer, rect, strips};
use crate::original::Checks;
use std::sync::Arc;
fn spans((a, b): (usize, usize), occluders: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut image = strips::empty(b, 1);
    let mut stamp = strips::empty(1, 1);
    stamp.pixels[0] = [255; 4];
    let black = Arc::new(stamp);
    for &(x, end) in occluders {
        let l = Layer {
            key: Content::Mark(0),
            img: black.clone(),
            dest: rect(x, 0, end - x, 1),
            offset: (0, 0),
        };
        l.blit(&mut image, rect(a, 0, b - a, 1));
    }
    let mut spans = vec![];
    let mut i = a;
    while i < b {
        let start = i;
        while i < b && image.pixels[i][3] == 0 {
            i += 1;
        }
        if start < i {
            spans.push((start, i));
        }
        i += 1;
    }
    spans
}
pub(crate) fn run(t: &mut Checks) {
    t.eq(9889, spans((0, 800), &[]), [(0, 800)]);
    t.eq(9890, spans((0, 800), &[(200, 500)]), [(0, 200), (500, 800)]);
    t.eq(
        9891,
        spans((0, 800), &[(100, 250), (200, 300), (600, 900)]),
        [(0, 100), (300, 600)],
    );
    t.ok(9892, spans((100, 500), &[(0, 600)]).is_empty());
}
