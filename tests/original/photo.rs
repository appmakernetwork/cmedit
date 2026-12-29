//! Spec.hs 3262–3329. The driver validates a request's file identity
//! independently of the editor's scale and raster-size checks.
use super::{Driver, Request};
use crate::{
    dialog::Rect,
    document::{
        Document, Stamp,
        photo::{Photo, Size, opening, original_fit::initial},
    },
    editor::Editor,
    input::{Button, Key, Mods, Mouse},
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{editor, lines, load},
        image_view::{blank, kitty},
    },
};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime},
};
const FULL: Size = (4800, 4000);

fn photo(e: &Editor) -> &Photo {
    e.doc().photo.as_deref().unwrap()
}
fn dims(d: &Document) -> Size {
    let i = d.image.as_ref().unwrap();
    (i.width, i.height)
}
fn jpeg(full: Size, den: usize) -> Document {
    let mut d = Document::default();
    d.readonly = true;
    d.path = Some("/w/big.jpg".into());
    d.stamp = Some(Stamp {
        modified: SystemTime::UNIX_EPOCH + Duration::from_secs(100),
        len: 42,
    });
    d.image = Some(blank(full.0.div_ceil(den), full.1.div_ceil(den), "JPEG").into());
    d.track_photo(full, den).unwrap();
    d
}
fn setup(full: Size, den: usize) -> Editor {
    let mut e = editor("");
    kitty(&mut e, "WezTerm");
    e.loaded(jpeg(full, den));
    e
}
fn wheel(e: &mut Editor, n: usize) {
    let l = e.layout();
    for _ in 0..n {
        e.update(Key::Mouse(Mouse {
            x: l.left + l.view.width / 2,
            y: l.top + l.view.height / 2,
            button: Button::WheelUp,
            mods: Mods::default(),
            pressed: true,
            drag: false,
            clicks: 1,
        }));
    }
}
fn first() -> (Editor, usize) {
    let mut e = setup(FULL, 4);
    for n in 0..40 {
        if e.photo_want().is_some() {
            return (e, n);
        }
        wheel(&mut e, 1);
    }
    (e, 40)
}
fn status(e: &Editor) -> String {
    let l = lines(e);
    l[l.len() - 2].clone()
}
fn samples(t: &mut Checks) {
    for (i, (size, want)) in [
        ((6000, 4753), 4),
        ((4096, 4096), 2),
        ((2000, 1500), 1),
        ((2400, 2000), 2),
        ((12000, 12000), 8),
        ((24000, 64), 2),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(3262 + i, opening(size), want);
    }
    t.eq(
        3268,
        [(6000, 4753), (12000, 12000), (24000, 64)].map(|s| Photo::new(s, 8).finest()),
        [1, 2, 2],
    );
    let px = vec![
        [10, 20, 30, 40],
        [30, 40, 50, 60],
        [7; 4],
        [50, 60, 70, 80],
        [70, 80, 90, 100],
        [9; 4],
    ];
    let mut d = jpeg((3, 2), 1);
    Arc::get_mut(d.image.as_mut().unwrap())
        .unwrap()
        .pixels
        .clone_from(&px);
    d.park_photo();
    t.eq(3271, &d.image.as_ref().unwrap().pixels, &px);
    // Park a full-resolution raster whose initial decode was half-size.
    let mut p = Photo::new((3, 2), 2);
    p.den = 1;
    d.photo = Some(Box::new(p));
    d.park_photo();
    t.eq(3269, dims(&d), (2, 1));
    t.eq(
        3270,
        &d.image.as_ref().unwrap().pixels,
        &[[40, 50, 60, 70], [8; 4]],
    );
    t.eq(3272, jpeg(FULL, 4).photo.unwrap().full, FULL);
    let odd2 = (1001, 999);
    let odd4 = (4001, 3001);
    let odd8 = (6001, 4753);
    for (i, (size, den, (x, y, w, h), expect)) in [
        (FULL, 4, (0, 0, 4800, 4000), (0, 0, 1200, 1000)),
        (FULL, 4, (1000, 800, 400, 300), (250, 200, 100, 75)),
        (FULL, 4, (4799, 3999, 1, 1), (1199, 999, 1, 1)),
        (FULL, 4, (100, 100, 1, 1), (25, 25, 1, 1)),
        ((6000, 4753), 4, (0, 0, 6000, 4753), (0, 0, 1500, 1189)),
        (odd2, 2, (998, 996, 2, 2), (499, 498, 1, 1)),
        (odd2, 2, (0, 0, 1001, 999), (0, 0, 501, 500)),
        (odd2, 2, (1000, 997, 1, 2), (500, 499, 1, 1)),
        (odd4, 4, (3996, 0, 4, 4), (999, 0, 1, 1)),
        (odd4, 4, (2002, 1498, 1000, 1000), (501, 375, 250, 250)),
        (odd4, 4, (0, 0, 4001, 3001), (0, 0, 1001, 751)),
        (odd8, 8, (5995, 4740, 5, 13), (749, 593, 1, 2)),
        (odd8, 8, (0, 0, 6000, 4752), (0, 0, 750, 594)),
        (odd8, 8, (0, 0, 6001, 4753), (0, 0, 751, 595)),
        ((40, 30), 1, (3, 4, 10, 9), (3, 4, 10, 9)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = Photo::new(size, den);
        p.crop = Some(Rect { x, y, w, h });
        let r = p.source();
        t.eq(3273 + i, (r.x, r.y, r.w, r.h), expect);
    }
    let d = jpeg((40, 30), 1);
    let p = d.photo.unwrap();
    t.eq(3288, (p.den, p.full), (1, (40, 30)));
}
pub(crate) fn run(t: &mut Checks) {
    samples(t);
    refinements(t);
    parking(t);
}

fn refinements(t: &mut Checks) {
    let mut e = setup(FULL, 4);
    let id = e.doc().id;
    e.image_reloaded(jpeg(FULL, 4), id);
    t.ok(3289, id != e.doc().id);
    crate::render::original_frames::cell_cache(t, setup(FULL, 4));
    // Rust draws the cell fallback directly without a per-document grid
    // cache (#3290). Compare its viewport to a native-resolution rendering.
    {
        let cells = |mut e: Editor| {
            e.caps = Default::default();
            let l = e.layout();
            lines(&e)[l.top..l.top + l.view.height].to_vec()
        };
        let small = cells(setup(FULL, 4));
        t.ok(
            3291,
            small.iter().any(|s| s.contains('▀')) && small == cells(setup(FULL, 1)),
        );
    }
    t.ok(3292, status(&e).contains("4800×4000"));
    t.eq(3293, e.photo_want(), None);
    t.ok(3294, !status(&e).contains("scale)"));
    let (mut z, n) = first();
    t.ok(3295, n > 0 && n < 40);
    let want = Request::current(&z);
    t.ok(
        3296,
        want.as_ref().is_some_and(|r| {
            r.path == Path::new("/w/big.jpg") && r.doc == z.doc().id && r.full == FULL
        }),
    );
    let l = z.layout().view;
    t.ok(
        3297,
        want.as_ref().is_some_and(|r| {
            r.den < 4 && r.den == photo(&z).need((l.width, l.height), Some((8, 16)))
        }),
    );
    t.ok(3298, status(&z).contains("(1/4 scale)"));
    z.update(Key::Alt('f'));
    t.eq(3299, Request::current(&z), want.clone());
    let half = || Ok(blank(2400, 2000, "JPEG"));
    let full = || Ok(blank(4800, 4000, "JPEG"));
    let mut r = first().0;
    let crop = photo(&r).crop;
    let coarse = Arc::downgrade(r.doc().image.as_ref().unwrap());
    r.refined(2, half());
    t.ok(3300, photo(&r).den == 2 && dims(r.doc()).0 == 2400);
    t.ok(
        3301,
        r.doc().playing().is_none() && dims(r.doc()).0 == 2400 && coarse.upgrade().is_none(),
    );
    t.eq(3302, photo(&r).crop, crop);
    t.eq(3303, photo(&r).refinements, 1);
    let mut p = *photo(&r);
    p.crop = None;
    t.eq(
        3304,
        p.source(),
        Rect {
            x: 0,
            y: 0,
            w: 2400,
            h: 2000,
        },
    );
    for id in 3305..=3306 {
        // Queue a completed result. The driver must cancel the old worker
        // before consuming it when either identity field changes.
        let mut e = first().0;
        let dir = Scratch::new();
        e.doc_mut().path = Some(dir.0.join("reverted.jpg"));
        let mut driver = Driver::default();
        if let Some(mut req) = Request::current(&e) {
            if id == 3305 {
                req.doc = req.doc.wrapping_sub(1)
            } else {
                req.path = "/w/other.jpg".into()
            }
            driver.active = Some(req);
            let result = half();
            driver.worker.start(move |_, tx| {
                let _ = tx.send(result);
            });
            driver.tick(&mut e);
        }
        t.ok(id, driver.cancelled == 1 && photo(&e).den == 4);
    }
    let mut bad = first().0;
    bad.refined(2, Ok(blank(2400, 1999, "JPEG")));
    t.ok(
        3307,
        photo(&bad).den == 4 && photo(&bad).failed && bad.status.contains("changed"),
    );
    t.eq(3308, bad.photo_want(), None);
    t.ok(3309, status(&bad).contains("(1/4 scale)"));
    let tmp = Scratch::new();
    let mut changed = first().0;
    let path = tmp.file(
        "changed.jpg",
        include_bytes!("../fixtures/images/jpegGray8.jpg"),
    );
    changed.doc_mut().stamp = crate::file::stamp(&path).unwrap();
    changed.doc_mut().path = Some(path);
    if let Some(req) = Request::current(&changed) {
        changed.refined(req.den, req.decode(&Default::default()));
    }
    t.ok(3310, photo(&changed).failed && photo(&changed).den == 4);
    let mut fail = first().0;
    fail.refined(2, Err("corrupt".into()));
    t.ok(3311, photo(&fail).failed && fail.status.contains("corrupt"));
    let mut fresh = first().0;
    fresh.refined(1, full());
    t.eq(3312, photo(&fresh).den, 1);
    fresh.refined(2, half());
    t.eq(3313, photo(&fresh).den, 1);
    // Keep the same initial callback sequence as edR1 in Spec.hs.
    let mut fresh = first().0;
    fresh.refined(1, full());
    wheel(&mut fresh, 3);
    t.eq(3314, fresh.photo_want(), None);
    let mut cap = first().0;
    cap.doc_mut().photo.as_mut().unwrap().refinements = 2;
    t.eq(3315, cap.photo_want(), None);
    r.refined(1, full());
    t.eq(3316, photo(&r).refinements, 2);
    t.eq(
        3326,
        want.map(|r| r.stamp.modified),
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(100)),
    );
    let mut stream = setup(FULL, 4);
    stream.doc_mut().path = Some("/dev/fd/63".into());
    stream.doc_mut().stamp = None;
    t.ok(
        3327,
        (0..40).all(|_| {
            let none = Request::current(&stream).is_none();
            wheel(&mut stream, 1);
            none
        }),
    );
    let before = e.doc().disk_changed;
    e.menu_stamp(Some(Stamp {
        modified: SystemTime::UNIX_EPOCH + Duration::from_secs(200),
        len: 42,
    }));
    t.ok(
        3328,
        !before
            && e.doc().disk_changed
            && e.menu_items(0).iter().any(|it| it.action == Action::Revert),
    );
    let mut e = editor("");
    kitty(&mut e, "WezTerm");
    e.doc_mut().image = Some(blank(1200, 1000, "PNG").into());
    wheel(&mut e, 12);
    t.eq(3329, e.photo_want(), None);
}

fn parking(t: &mut Checks) {
    let mut e = setup((2400, 2000), 2);
    t.eq(3317, photo(&e).den, 2);
    wheel(&mut e, 12);
    e.refined(1, Ok(blank(2400, 2000, "JPEG")));
    t.eq(3318, photo(&e).den, 1);
    let crop = photo(&e).crop;
    let idx = e.active;
    load(&mut e, "/w/notes.txt", "hi");
    let d = &e.docs[idx];
    let p = d.photo.as_ref().unwrap();
    t.eq(3319, (p.den, dims(d)), (2, (1200, 1000)));
    t.ok(
        3320,
        d.playing().is_none() && p.refinements == 0 && crop.is_some() && crop == p.crop,
    );
    let hidden = &e.docs[idx];
    t.ok(
        3321,
        e.active != idx
            && hidden.photo.as_ref().is_some_and(|p| p.den == 2)
            && dims(hidden).0 == 1200,
    );
    e.switch(idx);
    t.eq(3322, (e.photo_want(), photo(&e).den), (Some(1), 2));
    let mut small = Document::default();
    small.image = Some(blank(40, 30, "PNG").into());
    small.park_photo();
    t.eq(3323, dims(&small), (40, 30));
    let mut d = jpeg((6000, 4753), 1);
    d.stamp = None;
    d.park_photo();
    let p = d.photo.as_ref().unwrap();
    let (w, h) = dims(&d);
    t.eq(3325, (p.den, initial(p), w, h), (1, 1, 6000, 4753));
}
