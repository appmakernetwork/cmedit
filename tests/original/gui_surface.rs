//! TextOverlaySpec. Compare actual RGBA, including the dirty rectangles
//! submitted by the incremental native compositor after each change.
use super::{Content, Layer, Role, Surface, rect};
use crate::{
    caps::Caps,
    editor::Editor,
    input::{Key, Nav},
    lint::Severity,
    original::{Checks, encode::solid, panel::NONE},
    render::{
        original_overlay::kitty,
        original_prose_rows::{issue, notes, python},
    },
};
#[path = "gui_modals.rs"]
mod modals;
const W: usize = 640;
const H: usize = 400;
const SIZE: (usize, usize) = (W, H);
type Pixels = Vec<[u8; 4]>;
fn native(mut e: Editor) -> Editor {
    e.caps = Caps::window((10, 20));
    e.resize(20, 64);
    e
}
fn mono() -> Editor {
    native(kitty::base())
}
fn pixels(s: &mut Surface, e: &Editor) -> Pixels {
    s.frame(e, SIZE, false);
    s.image().pixels.clone()
}
fn opaque(p: &[[u8; 4]]) -> bool {
    p.len() == W * H && p.iter().all(|v| v[3] == 255)
}
fn is_popup(layer: &Layer) -> bool {
    matches!(&layer.key,Content::Row(k,_) if matches!(k.role,Role::Dropdown(_)|Role::Menu))
}
fn chrome(s: &Surface) -> usize {
    s.layers
        .iter()
        .filter(|l| matches!(&l.key,Content::Row(k,_) if matches!(k.role,Role::Title|Role::Footer)))
        .count()
}
fn surfaces(t: &mut Checks) {
    let mut s = Surface::default();
    let m = pixels(&mut s, &mono());
    t.ok(9957, opaque(&m) && m.iter().any(|v| v[..3] != [0; 3]));
    let mut py = native(python());
    let mut lint = Surface::default();
    let before = pixels(&mut lint, &py);
    let row = py
        .prose_view()
        .unwrap()
        .visible()
        .into_iter()
        .find(|r| r.line == 1)
        .unwrap();
    let start = 20 + row.y as usize;
    py.attach_issues(vec![issue(5, Severity::Error)]);
    let after = pixels(&mut lint, &py);
    py.attach_issues(vec![]);
    t.ok(
        9958,
        (start..start + row.layout.height)
            .any(|y| before[y * W + 60..(y + 1) * W] != after[y * W + 60..(y + 1) * W])
            && pixels(&mut lint, &py) == before,
    );
    let mut e = native(notes());
    let prose = pixels(&mut s, &e);
    t.ok(9959, opaque(&prose) && prose != m);
    e.update(Key::Alt('f'));
    let menu = pixels(&mut s, &e);
    t.ok(
        9960,
        menu.len() == W * H
            && menu != prose
            && s.layers.iter().any(is_popup)
            && s.layers.iter().any(|l| matches!(l.key, Content::Prose(_))),
    );
    let mut e = mono();
    e.update(Key::Ctrl('f'));
    let dialog = pixels(&mut s, &e);
    t.ok(
        9961,
        opaque(&dialog) && dialog != m && s.layers.iter().any(is_popup) && chrome(&s) > 0,
    );
}
fn photo(t: &mut Checks) {
    const PIXEL: [u8; 4] = [21, 142, 199, 255];
    let picture = || {
        let mut e = native(kitty::document(20, 64, "/tmp/picture.png", ""));
        e.doc_mut().load_frames(vec![(solid(200, 100, PIXEL), 0)]);
        e
    };
    let mut e = picture();
    let mut s = Surface::default();
    let raw = pixels(&mut s, &e);
    let visible = s
        .layers
        .iter()
        .find(|l| matches!(l.key, Content::Picture(..)))
        .is_some_and(|p| {
            let d = p.dest;
            raw[(d.y + d.h / 2) * W + d.x + d.w / 2] == PIXEL
        });
    let bars = chrome(&s);
    t.ok(9963, s.frame(&e, SIZE, false).is_empty());
    e.update(Key::Char('e'));
    let editing = pixels(&mut s, &e);
    let tools = s.layers.iter().any(|l| matches!(l.key, Content::Tool(_)));
    let restored = pixels(&mut s, &picture());
    t.ok(
        9962,
        visible && bars >= 3 && tools && editing != raw && restored == raw,
    );
}
fn incremental(t: &mut Checks) {
    let mut e = native(notes());
    let mut s = Surface::default();
    let first = s.frame(&e, SIZE, false);
    let original = s.image().pixels.clone();
    t.ok(
        9991,
        first == [rect(0, 0, W, H)]
            && s.frame(&e, SIZE, false).is_empty()
            && s.image().pixels == original,
    );
    let mut shown = original.clone();
    let mut update = |e: &Editor| {
        let damage = s.frame(e, SIZE, false);
        for clip in &damage {
            for y in clip.y..clip.y + clip.h {
                let i = y * W + clip.x;
                shown[i..i + clip.w].copy_from_slice(&s.image().pixels[i..i + clip.w]);
            }
        }
        let cold = pixels(&mut Surface::default(), e);
        let correct = !damage.is_empty() && cold == s.image().pixels && cold == shown;
        (correct, s.image().pixels.clone())
    };
    e.update(Key::Char('Z'));
    let (same, typed) = update(&e);
    t.ok(9992, same && typed != original);
    e.scroll_text_pixels(4);
    let (same, scrolled) = update(&e);
    t.ok(9993, same);
    e.update(Key::Alt('f'));
    t.ok(9994, update(&e).0);
    e.update(Key::Nav(Nav::Down, NONE));
    t.ok(9995, update(&e).0);
    e.update(Key::Esc);
    let (same, closed) = update(&e);
    t.ok(9996, same);
    t.ok(9997, closed == scrolled);
}
pub(crate) fn run(t: &mut Checks) {
    surfaces(t);
    photo(t);
    incremental(t);
    modals::run(t);
}
