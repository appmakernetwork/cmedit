//! FileOpsSpec drag transitions and changes to actual tile pixels.
use super::*;
use crate::{
    browser::{self, Target},
    folder::original_dir_sort::{entry, folder, gfx, name},
    input::{Button, Key, Mods, Mouse},
    original::{
        editor::screen,
        folder_pixels::{FOLDER, kitty, places},
        panel::{CTRL, NONE, press},
    },
    render::{
        Renderer, Style,
        original_frames::dimmed,
        original_overlay::kitty::{count, frame},
    },
};
type Point = (usize, usize);
fn tile(e: &Editor, i: usize) -> Point {
    let r = e.grid().unwrap().rect(folder(e).top, i).unwrap();
    (r.x + 2, r.y + 1)
}
fn crumb(e: &Editor, dir: &str) -> Point {
    let l = e.layout();
    let c = folder(e)
        .crumbs(l)
        .into_iter()
        .find(|v| v.2 == Path::new(dir))
        .unwrap();
    (c.0, l.top)
}
fn point(e: &mut Editor, (x, y): Point, pressed: bool, drag: bool, mods: Mods) -> Vec<Operation> {
    ops(&e.update(Key::CellMouse(Mouse {
        pressed,
        drag,
        mods,
        ..press(x, y, 1)
    })))
}
fn down(e: &mut Editor, i: usize) {
    let pt = tile(e, i);
    point(e, pt, true, false, NONE);
}
fn motion(e: &mut Editor, pt: Point) {
    point(e, pt, true, true, NONE);
}
fn release(e: &mut Editor, pt: Point) -> Vec<Operation> {
    point(e, pt, false, false, NONE)
}
fn active(e: &Editor) -> bool {
    folder(e).drag.is_some_and(|d| d.at.is_some())
}
fn target(e: &Editor) -> Option<&Path> {
    let f = folder(e);
    let crate::folder::DropTarget::Tile(i) = f.drop_target()? else {
        return None;
    };
    f.entries.get(i).map(|v| v.path.as_path())
}
fn style(e: &Editor, (x, y): Point) -> Style {
    screen(e).cells[y * e.cols + x].style
}
fn model(t: &mut Checks) {
    let base = || {
        let mut e = gfx(40, 120);
        let files = ["src", "a.txt", "b.txt"]
            .map(|s| Entry::new(Path::new("/w").join(s), s == "src", 1, 0));
        e.folder_ready("/w".into(), files.into(), Visit::Open);
        down(&mut e, 2);
        e
    };
    let mut e = base();
    let here = tile(&e, 2);
    let src = tile(&e, 1);
    t.ok(
        9349,
        release(&mut e, here).is_empty()
            && name(folder(&e)) == "a.txt"
            && folder(&e).drag.is_none(),
    );
    let moving = || {
        let mut e = base();
        motion(&mut e, src);
        e
    };
    let mut e = moving();
    t.ok(9350, active(&e) && target(&e) == Some(Path::new("/w/src")));
    t.ok(
        9351,
        release(&mut e, src) == [Operation::Move("/w/a.txt".into(), "/w/src/a.txt".into())]
            && point(&mut moving(), src, false, false, CTRL)
                == [Operation::Copy("/w/a.txt".into(), "/w/src/a.txt".into())],
    );
    let highlight = |mods| {
        let mut e = moving();
        let dest = crumb(&e, "/w");
        point(&mut e, dest, true, true, mods);
        style(&e, dest) == Style::Find
    };
    t.eq(9352, [highlight(NONE), highlight(CTRL)], [false, true]);
    let mut e = moving();
    t.ok(
        9353,
        release(&mut e, (20, 20)).is_empty() && folder(&e).drag.is_none(),
    );
    let mut e = moving();
    let other = tile(&e, 3);
    t.ok(
        9354,
        release(&mut e, other).is_empty()
            && name(folder(&e)) == "a.txt"
            && folder(&e).drag.is_none(),
    );
    let mut e = moving();
    t.ok(
        9355,
        release(&mut e, (here.0 + 1, here.1)).is_empty()
            && folder(&e).drag.is_none()
            && name(folder(&e)) == "a.txt"
            && !e.status.contains("cancelled"),
    );
    let mut e = view(vec![]);
    point(&mut e, (10, 10), true, false, NONE);
    motion(&mut e, (30, 30));
    t.ok(9356, !active(&e));
}
fn pressed() -> Editor {
    let mut e = shown();
    down(&mut e, 3);
    e
}
fn moving() -> Editor {
    let mut e = pressed();
    let pt = tile(&e, 2);
    motion(&mut e, pt);
    e
}
fn plan(src: &str, dir: &str, copy: bool) -> Operation {
    let dest = Path::new(dir).join(Path::new(src).file_name().unwrap());
    if copy {
        Operation::Copy(src.into(), dest)
    } else {
        Operation::Move(src.into(), dest)
    }
}
fn hub_drag(t: &mut Checks) {
    let mut e = pressed();
    let main = tile(&e, 3);
    let src = tile(&e, 2);
    let file = tile(&e, 4);
    let parent = tile(&e, 0);
    t.ok(
        9400,
        name(folder(&e)) == "main.hs" && folder(&e).drag.is_some(),
    );
    t.ok(
        9401,
        release(&mut e, main).is_empty()
            && name(folder(&e)) == "main.hs"
            && folder(&e).drag.is_none(),
    );
    let mut e = moving();
    t.eq(
        9402,
        [
            target(&e) == Some(Path::new(SRC)),
            style(&e, src) == Style::Focus,
            e.status.contains("Move “main.hs” to “src”"),
        ],
        [true; 3],
    );
    t.ok(
        9403,
        release(&mut e, src) == [plan(MAIN, SRC, false)] && folder(&e).drag.is_none(),
    );
    t.eq(
        9404,
        point(&mut moving(), src, false, false, CTRL),
        [plan(MAIN, SRC, true)],
    );
    let mut e = pressed();
    motion(&mut e, file);
    let invalid = target(&e).is_none();
    t.eq(
        9405,
        [
            invalid,
            release(&mut e, file).is_empty(),
            folder(&e).drag.is_none(),
            e.status.contains("Drag cancelled"),
        ],
        [true; 4],
    );
    let mut e = moving();
    e.update(Esc);
    t.ok(
        9406,
        folder(&e).drag.is_none() && release(&mut e, src).is_empty(),
    );
    let mut e = moving();
    e.update(Key::Mouse(Mouse {
        button: Button::None,
        pressed: false,
        drag: true,
        ..press(src.0, src.1, 1)
    }));
    t.ok(9407, folder(&e).drag.is_none());
    let mut e = pressed();
    motion(&mut e, parent);
    t.eq(9408, release(&mut e, parent), [plan(MAIN, "/w", false)]);
    let mut e = pressed();
    let w = crumb(&e, "/w");
    motion(&mut e, w);
    t.ok(
        9409,
        style(&e, w) == Style::Find && release(&mut e, w) == [plan(MAIN, "/w", false)],
    );
    let current = |mods| {
        let mut e = pressed();
        let dest = crumb(&e, ROOT);
        point(&mut e, dest, true, true, mods);
        style(&e, dest) == Style::Find
    };
    t.eq(9410, [current(NONE), current(CTRL)], [false, true]);
    let marked = || {
        let mut e = at(3);
        e.update(Nav(Right, SHIFT));
        down(&mut e, 4);
        e
    };
    let mut e = marked();
    t.eq(9411, folder(&e).marks.len(), 2);
    motion(&mut e, src);
    t.eq(
        9412,
        release(&mut e, src),
        [plan(MAIN, SRC, false), plan(PHOTO, SRC, false)],
    );
    let mut e = marked();
    release(&mut e, file);
    t.ok(
        9413,
        folder(&e).marks.is_empty() && name(folder(&e)) == "photo.JPG",
    );
    let mut e = at(3);
    point(&mut e, file, true, false, CTRL);
    point(&mut e, file, false, false, CTRL);
    t.eq(9414, folder(&e).marks.len(), 2);
    let mut e = pressed();
    let jitter = (main.0 + 1, main.1);
    motion(&mut e, jitter);
    t.ok(
        9415,
        release(&mut e, jitter).is_empty()
            && folder(&e).drag.is_none()
            && !e.status.contains("Drag cancelled")
            && name(folder(&e)) == "main.hs",
    );
    let mut e = marked();
    let mut added = vec![entry("aaa", true, 0)];
    added.extend(
        folder(&shown())
            .entries
            .iter()
            .skip(1)
            .map(|it| entry(&it.name, it.dir(), it.bytes)),
    );
    e.folder_ready(ROOT.into(), added, Visit::Refresh);
    release(&mut e, file);
    t.eq(9416, name(folder(&e)), "photo.JPG");
    let mut e = shown();
    down(&mut e, 0);
    t.ok(9417, folder(&e).drag.is_none());
}

fn graphical_row(e: &Editor, name: &str) -> Vec<[u8; 4]> {
    let tree = e.explorer.panel.as_ref().unwrap();
    let i = tree
        .rows
        .iter()
        .position(|n| n.entry.name() == name)
        .unwrap();
    let y = (e.layout().top + 1 + i - tree.top) * 20;
    let mut surface = crate::render::gui::Surface::default();
    let stride = e.cols * 10;
    surface.frame(e, (stride, e.rows * 20), false);
    let mut pixels = vec![];
    for line in y..y + 20 {
        let at = line * stride;
        pixels.extend_from_slice(&surface.image().pixels[at..at + e.layout().sidebar * 10]);
    }
    pixels
}
fn sides(t: &mut Checks) {
    let mut e = explorer(shown());
    e.explorer.focused = false;
    e.caps = crate::caps::Caps::window((10, 20));
    e.config.graphics = true;
    let tree = e.explorer.panel.as_ref().unwrap();
    let row = tree
        .rows
        .iter()
        .position(|n| n.entry.path == Path::new("/w/proj/docs"))
        .unwrap();
    let cell = (3, e.layout().top + 1 + row - tree.top);
    let idle = graphical_row(&e, "docs");
    down(&mut e, 3);
    motion(&mut e, cell);
    let over = graphical_row(&e, "docs");
    let selected = style(&e, cell) == Style::Focus;
    let targeted = e.terminal.pointer == Some(cell) && e.status.contains("docs") && active(&e);
    let drop = release(&mut e, cell);
    t.eq(
        9418,
        (targeted, drop),
        (true, vec![plan(MAIN, "/w/proj/docs", false)]),
    );
    t.ok(9419, selected && idle != over);
    let mut e = explorer(at(3));
    e.explorer.focused = false;
    e.caps = crate::caps::Caps::window((10, 20));
    e.config.graphics = true;
    let idle = graphical_row(&e, "main.hs");
    e.update(Ctrl('x'));
    t.ok(
        9420,
        !idle.is_empty() && graphical_row(&e, "main.hs") != idle,
    );

    let big = |tree| {
        let mut e = gfx(40, 120);
        let files = (1..=300)
            .map(|i| Entry::new(format!("/b/f{i}").into(), false, 1, 0))
            .collect::<Vec<_>>();
        if tree {
            let paths = files
                .iter()
                .map(|item| browser::Entry {
                    bytes: 0,
                    path: item.path.clone(),
                    dir: false,
                })
                .collect();
            e.listed(Target::Explorer, "/b".into(), paths, true);
        }
        e.folder_ready("/b".into(), files, Visit::Open);
        down(&mut e, 1);
        e
    };
    let mut e = big(true);
    let p = (3, e.layout().top + 2);
    motion(&mut e, p);
    let pos = |e: &Editor| {
        let tree = e.explorer.panel.as_ref().unwrap();
        (tree.top, tree.selected, folder(e).top)
    };
    let before = pos(&e);
    e.update(Key::Mouse(Mouse {
        button: Button::WheelDown,
        ..press(p.0, p.1, 1)
    }));
    let after = pos(&e);
    t.eq(
        9421,
        [
            after.0 > before.0,
            after.1 == before.1,
            after.2 == before.2,
            active(&e),
        ],
        [true; 4],
    );
    let mut e = big(false);
    let g = e.grid().unwrap();
    let edge = (5, g.y + g.rows * g.h - 1);
    motion(&mut e, edge);
    let old = folder(&e).active_path();
    // Drive two scheduled edge ticks with no additional pointer motion.
    for _ in 0..2 {
        if let Some(k) = e.folder_drag_edge() {
            e.tick_folder_drag(k);
        }
    }
    t.eq(
        9422,
        (active(&e), folder(&e).top, folder(&e).active_path() == old),
        (true, 2, true),
    );
}
fn looks(t: &mut Checks) {
    let mut e = cut();
    t.eq(
        9423,
        (dimmed(&e, "main.hs"), dimmed(&e, "photo.JPG")),
        (Some(true), Some(false)),
    );
    let src = tile(&e, 2);
    down(&mut e, 4);
    motion(&mut e, src);
    t.ok(
        9424,
        target(&e) == Some(Path::new(SRC)) && style(&e, src) == Style::Focus,
    );
    let mut e = at(3);
    kitty(&mut e);
    let mut r = Renderer::default();
    let first = frame(&mut r, &e);
    let initial = count(&first, "a=t,", FOLDER);
    e.update(Ctrl('x'));
    let second = frame(&mut r, &e);
    let added = count(&second, "a=t,", FOLDER);
    let removed = count(&second, "a=d,d=I,", FOLDER);
    t.eq(
        9425,
        (
            initial > 0,
            added > 0,
            added > removed,
            places(&second, FOLDER).iter().any(|p| p.slot == 4),
        ),
        (true, true, true, true),
    );
    let mut e = at(3);
    let mut r = Renderer::default();
    r.frame(&e);
    e.update(Ctrl('x'));
    let wire = r.frame(&e);
    t.ok(9426, wire.contains("\x1bP") && wire.contains("\x1b[2J"));
}

pub(super) fn run(t: &mut Checks) {
    model(t);
    hub_drag(t);
    sides(t);
    looks(t);
}
#[test]
fn lost_button_cancels_pending_move() {
    // Native motion clears pressed, SGR 35 M sets it. Neither authorises
    // a drop, and a delayed release cannot resurrect the pending move.
    for pressed in [false, true] {
        let mut e = moving();
        let pt = tile(&e, 2);
        let fx = e.update(Key::Mouse(Mouse {
            button: Button::None,
            pressed,
            drag: true,
            ..press(pt.0, pt.1, 1)
        }));
        assert!(ops(&fx).is_empty(), "{fx:?}");
        assert!(folder(&e).drag.is_none());
        assert!(release(&mut e, pt).is_empty());
    }
}
