//! Spec.hs half-block and pixel placement geometry.
use super::Photo;
use crate::original::Checks;
pub(crate) fn run(t: &mut Checks) {
    for (id, aspect, cap, view, size, expected) in [
        (2753, 1., None, (20, 10), 100, (20, 20, 0, 0)),
        (2754, 1.25, None, (20, 10), 100, (20, 16, 0, 2)),
        (2755, 1., Some(0.125), (80, 22), 32, (4, 4, 38, 20)),
        (2756, 1., Some(10.), (20, 10), 100, (20, 20, 0, 0)),
    ] {
        let r = Photo::new((size, size), 1).fit_cells(view, aspect, cap);
        t.eq(id, (r.w, r.h, r.x, r.y), expected);
    }
    t.eq(2757, Photo::aspect(None), 1.);
    let a = Photo::aspect(Some((9, 22)));
    t.ok(2758, a > 1. && a <= 1.6);
    for (id, cell, top, view, w, upscale, want) in [
        (
            2781,
            (10, 20),
            1,
            (80, 22),
            100,
            true,
            (1, 18, 44, 22, 100, 100),
        ),
        (
            2782,
            (8, 16),
            0,
            (80, 24),
            32,
            false,
            (11, 38, 4, 2, 32, 32),
        ),
    ] {
        let mut p = Photo::new((w, w), 1);
        if upscale {
            p.crop = Some(p.current())
        }
        let m = p.placement(view, cell);
        let r = m.area;
        t.eq(id, (top + r.y, r.x, r.w, r.h, m.pixels.0, m.pixels.1), want);
    }
}

pub(crate) fn frame_count(d: &crate::document::Document) -> usize {
    let Some(img) = d.image.as_ref() else {
        return 0;
    };
    d.animation.as_ref().map_or(1, |a| a.frames(img).len())
}

pub(crate) fn initial(p: &Photo) -> usize {
    p.first
}

pub(crate) fn timeline(d: &crate::document::Document) -> (usize, usize) {
    (
        frame_count(d),
        d.animation.as_ref().map_or(0, |a| a.index()),
    )
}
