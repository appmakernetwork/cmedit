//! Decode the Kitty commands emitted by an actual folder frame. Images
//! and placements are separate. Freeing a placement alone does not free
//! its upload. Rust handles Sixel damage by clearing and redrawing.
use super::{Checks, Scratch, encode::solid};
use crate::{
    app::Thumbs,
    editor::Editor,
    folder::{
        Entry, Visit,
        original_dir_sort::{entry, folder, get, gfx, view},
        preview::{self, Preview, Request},
    },
    input::Key::{Char, Ctrl, Enter, Esc},
    render::{
        Renderer,
        original_frames::tiles,
        original_overlay::kitty::{count, frame},
    },
};
use std::{
    ops::Range,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
pub(crate) const FOLDER: Range<u32> = 3_000_000_000..3_200_000_000;
const LOOK: Range<u32> = 2_700_000_000..2_800_000_000;
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub id: u32,
    pub slot: u32,
    pub w: u32,
    pub h: u32,
}
pub(crate) fn places(wire: &str, ids: Range<u32>) -> Vec<Place> {
    wire.lines()
        .filter(|s| s.starts_with("a=p,"))
        .filter_map(|s| {
            let field = |key: &str| {
                s.split(',')
                    .find_map(|part| part.strip_prefix(key)?.parse::<u32>().ok())
            };
            let id = field("i=")?;
            if !ids.contains(&id) {
                return None;
            }
            Some(Place {
                id,
                slot: field("p=")?,
                w: field("c=")?,
                h: field("r=")?,
            })
        })
        .collect()
}
pub(crate) fn unplaced(s: &str, p: &Place) -> bool {
    let token = format!("a=d,d=i,q=2,i={},p={}", p.id, p.slot);
    s.lines().any(|cmd| cmd == token)
}
fn freed(wire: &str, id: u32) -> bool {
    let token = format!("a=d,d=I,q=2,i={id}");
    wire.lines().any(|cmd| cmd == token)
}
fn show(e: &mut Editor) {
    e.update(Char(' '));
    let v = Preview::picture(solid(40, 20, [200; 4]), String::new());
    assert!(Request::current(e).unwrap().publish(e, Arc::new(v)));
}
pub(crate) fn kitty(e: &mut Editor) {
    e.caps.receive("_Gi=31;OK");
}
fn overlay(t: &mut Checks) {
    let mut e = view(vec![entry("photo.JPG", false, 900000)]);
    get(&mut e).reveal(Path::new("/w/proj/photo.JPG"));
    show(&mut e);
    kitty(&mut e);
    let mut r = Renderer::default();
    let s = frame(&mut r, &e);
    let p = places(&s, LOOK);
    let image = p.first().map_or(0, |v| v.id);
    t.ok(
        8863,
        p.len() == 1 && image >= LOOK.start && count(&s, "a=t,", image..image + 1) == 1,
    );
    t.ok(8864, !frame(&mut r, &e).contains(&format!("i={image}")));
    e.update(Esc);
    t.ok(8865, freed(&frame(&mut r, &e), image));
    show(&mut e);
    let mut second = Renderer::default();
    let s = frame(&mut second, &e);
    e.update(Enter);
    e.doc_mut().folder = None;
    let gone = frame(&mut second, &e);
    t.ok(
        8866,
        places(&s, LOOK).first().is_some_and(|v| freed(&gone, v.id)),
    );
    let mut e = view(vec![entry("photo.JPG", false, 900000)]);
    get(&mut e).reveal(Path::new("/w/proj/photo.JPG"));
    show(&mut e);
    let mut six = Renderer::default();
    t.ok(
        8868,
        six.frame(&e).contains("\x1bP") && tiles(&e).is_empty(),
    );
    e.update(Esc);
    t.ok(
        8869,
        six.frame(&e).contains("\x1b[2J") && preview::shown(&e).is_none(),
    );
}
pub(super) fn drain(jobs: &mut Thumbs, e: &mut Editor) {
    let start = Instant::now();
    while {
        jobs.tick(e);
        jobs.running()
    } {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "thumbnail job stalled"
        );
        thread::yield_now()
    }
}
fn failures(t: &mut Checks) {
    const MAX: usize = 4096;
    let tmp = Scratch::new();
    let mut e = gfx(64, 192);
    let names = (1..=MAX + 50)
        .map(|i| Entry::new(tmp.0.join(format!("f{i}.png")), false, 1, 0))
        .collect();
    e.folder_ready(tmp.0.clone(), names, Visit::Open);
    let g = e.grid().unwrap();
    let mut jobs = Thumbs::default();
    let mut top = 0;
    while top * g.cols < folder(&e).entries.len() {
        get(&mut e).top = top;
        drain(&mut jobs, &mut e);
        top += g.rows.min(128 / g.cols);
    }
    let cached: Vec<_> = folder(&e)
        .entries
        .iter()
        .filter(|f| f.attempted && f.thumb.is_none())
        .collect();
    t.eq(
        8867,
        (cached.len(), cached.last().map(|f| f.name.as_str())),
        (MAX, Some("f4146.png")),
    );
}

fn grid(dir: &Path, details: bool) -> Editor {
    let mut e = gfx(40, 120);
    let list = [
        ("src", 0),
        ("README.md", 120),
        ("main.hs", 4000),
        ("photo.JPG", 900000),
        ("paper.pdf", 50000),
    ]
    .map(|(name, size)| Entry::new(dir.join(name), size == 0, size, 1))
    .into();
    e.folder_ready(dir.into(), list, Visit::Open);
    get(&mut e).reveal(&dir.join(if details { "main.hs" } else { "README.md" }));
    if details {
        e.update(Ctrl('2'));
    }
    e
}
fn details(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut e = grid(&tmp.0, false);
    drain(&mut Thumbs::default(), &mut e);
    let mut list = grid(&tmp.0, true);
    drain(&mut Thumbs::default(), &mut list);
    let wants = |e: &Editor, s: &str| folder(e).entries.iter().any(|f| f.name == s && f.attempted);
    t.ok(
        8931,
        wants(&e, "paper.pdf")
            && wants(&e, "README.md")
            && !folder(&list).entries.iter().any(|f| f.attempted),
    );
    for f in &mut get(&mut e).entries {
        if f.attempted {
            f.thumb = Some(Arc::new(solid(96, 96, [255; 4])))
        }
    }
    for f in &mut get(&mut list).entries {
        f.thumb = folder(&e)
            .entries
            .iter()
            .find(|v| v.name == f.name)
            .unwrap()
            .thumb
            .clone()
    }
    let mut six = Renderer::default();
    let grid_rects = tiles(&e);
    let initial = six.frame(&e).contains("\x1bP");
    let small = tiles(&list);
    t.ok(
        8937,
        initial
            && !grid_rects.is_empty()
            && six.frame(&list).contains("\x1b[2J")
            && !small.is_empty()
            && small.iter().all(|(_, _, r)| r.w == 2 && r.h == 1),
    );
    show(&mut list);
    let q = six.frame(&list);
    let covered = q.contains("\x1b[2J") && q.contains("\x1bP") && tiles(&list).is_empty();
    list.update(Esc);
    t.ok(
        8938,
        covered && six.frame(&list).contains("\x1b[2J") && tiles(&list) == small,
    );
    kitty(&mut e);
    kitty(&mut list);
    let mut r = Renderer::default();
    let grid = places(&frame(&mut r, &e), FOLDER);
    let switched = frame(&mut r, &list);
    let icons = places(&switched, FOLDER);
    t.ok(
        8932,
        !icons.is_empty() && icons.iter().all(|p| (p.w, p.h) == (2, 1)) && grid.len() > icons.len(),
    );
    t.ok(
        8933,
        grid.iter()
            .any(|p| (FOLDER.start + 100..FOLDER.start + 100_000).contains(&p.id))
            && icons.iter().all(|p| p.id < FOLDER.start + 100),
    );
    let stale: Vec<_> = grid
        .iter()
        .filter(|p| !icons.iter().any(|q| (p.slot, p.id) == (q.slot, q.id)))
        .collect();
    t.ok(
        8934,
        !stale.is_empty() && stale.iter().all(|p| unplaced(&switched, p)),
    );
    show(&mut list);
    let shown = frame(&mut r, &list);
    let q = places(&shown, LOOK);
    t.ok(
        8935,
        tiles(&list).is_empty() && q.len() == 1 && icons.iter().all(|p| unplaced(&shown, p)),
    );
    list.update(Esc);
    let closed = frame(&mut r, &list);
    t.ok(
        8936,
        q.first().is_some_and(|p| freed(&closed, p.id)) && places(&closed, FOLDER) == icons,
    );
}
pub(super) fn run(t: &mut Checks) {
    overlay(t);
    failures(t);
    details(t);
}
