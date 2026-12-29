//! Graphical terminal frames. Count the Kitty commands between APC and
//! ST, excluding the unrelated cell frame, keyboard setup and cursor SGR.
use super::super::{Source, Strips};
use crate::{
    browser::{Entry, Target},
    buffer::Pos,
    config::Config,
    editor::{Completion, Editor},
    folder::Folder,
    input::Key::*,
    menu::Action,
    original::{
        Checks,
        editor::{keys, load, screen},
        encode::solid,
        panel::press,
    },
    render::Renderer,
};
const LINES: &str = "line 01 alpha\nline 02 beta\n\nline 04 gamma\n\nline 06 delta\nline 07 epsilon\nline 08 zeta\nline 09 eta\nline 10 theta\nline 11 iota\nline 12 kappa\nline 13 lambda\nline 14 mu\nline 15 nu\n";
pub(crate) fn document(h: usize, w: usize, path: &str, text: &str) -> Editor {
    let cfg = Config {
        graphics: true,
        numbers: true,
        ..Default::default()
    };
    let mut e = Editor::new(h, w, cfg);
    for s in ["_Gi=31;OK", "[6;20;10t", "[?1016;1$y"] {
        e.caps.receive(s);
    }
    load(&mut e, path, text);
    e
}
pub(crate) fn base() -> Editor {
    document(12, 50, "/tmp/test.hs", LINES)
}
fn controls(t: &mut Checks) {
    let mut on = base();
    let mut off = base();
    off.config.graphics = false;
    off.config.numbers = false;
    let mut plain = base();
    plain.caps = Default::default();
    plain.caps.receive("[6;20;10t");
    let mut no_size = base();
    no_size.caps = Default::default();
    no_size.caps.receive("_Gi=31;OK");
    let labels = |e: &Editor| {
        e.menu_items(3)
            .into_iter()
            .filter(|i| i.action == Action::Graphics)
            .map(|i| i.label)
            .collect::<Vec<_>>()
    };
    t.eq(9893, labels(&off), ["Full Graphics Mode: off"]);
    t.eq(9894, labels(&on), ["Full Graphics Mode: on"]);
    t.ok(9895, labels(&plain).is_empty());
    t.ok(9896, labels(&no_size).is_empty());
    t.ok(9905, on.strip_metrics().is_some());
    t.ok(9906, off.strip_metrics().is_none());
    t.ok(9907, no_size.strip_metrics().is_none());
    t.ok(9902, on.wants_pixel_mouse() && !off.wants_pixel_mouse());
    let toggle = |e: &mut Editor| keys(e, [Alt('v'), Char('g')]);
    toggle(&mut off);
    t.ok(9897, off.config.graphics && off.strip_metrics().is_some());
    keys(&mut off, [Ctrl('='), Ctrl('=')]);
    off.scroll_text_pixels(7);
    let moved = off.text_zoom == 130 && off.doc().scroll_px == 7;
    toggle(&mut off);
    t.ok(
        9898,
        moved && !off.config.graphics && off.text_zoom == 100 && off.doc().scroll_px == 0,
    );

    let status = |e: &Editor| screen(e).line_text(e.rows - 2);
    let normal = status(&on);
    let metrics = |e: &Editor| e.strip_metrics().unwrap();
    let g0 = metrics(&on);
    on.update(Ctrl('='));
    let g1 = metrics(&on);
    let first = on.text_zoom;
    let zoomed = status(&on);
    on.update(Ctrl('='));
    let g2 = metrics(&on);
    t.ok(
        9899,
        first == 115
            && on.text_zoom == 130
            && g2.2 > g1.2
            && g1.2 > g0.2
            && g2.3 > g1.3
            && g1.3 > g0.3,
    );
    on.update(Ctrl('-'));
    let back = on.text_zoom;
    keys(&mut on, [Ctrl('='), Ctrl('0')]);
    t.eq(9900, (back, on.text_zoom), (115, 100));
    t.ok(9901, !normal.contains('%') && zoomed.contains("115%"));
    t.eq(
        9903,
        [7, 15, -5, -1000].map(|by| {
            on.scroll_text_pixels(by);
            (on.doc().top.line, on.doc().scroll_px)
        }),
        [(0, 7), (1, 2), (0, 17), (0, 0)],
    );
    on.update(Ctrl('='));
    on.scroll_text_pixels(10);
    let (cw, ch, tw, th) = metrics(&on);
    let l = on.layout();
    let x = l.left * cw + 4 * tw + tw / 2;
    let y = l.top * ch + 3 * th - on.doc().scroll_px + th / 2;
    on.update(Mouse(press(x, y, 1)));
    t.eq(9904, on.doc().cursor, Pos::new(3, 4));
}

pub(crate) const TEXT: std::ops::Range<u32> = 2100000000..2350000000;
const CHROME: std::ops::Range<u32> = 2350000000..2390000000;
const POPUP: std::ops::Range<u32> = 2390000000..2400000000;
pub(crate) fn frame(renderer: &mut Renderer, e: &Editor) -> String {
    let mut out = String::new();
    for message in renderer.frame(e).split("\x1b_G").skip(1) {
        let (cmd, _) = message
            .split_once("\x1b\\")
            .expect("unterminated Kitty command");
        if cmd.starts_with("a=") {
            out.push_str(cmd.split(';').next().unwrap());
            out.push('\n');
        }
    }
    out
}
pub(crate) fn count(wire: &str, action: &str, ids: std::ops::Range<u32>) -> usize {
    wire.lines()
        .filter(|s| {
            s.starts_with(action)
                && s.split(',')
                    .find_map(|f| f.strip_prefix("i=")?.parse::<u32>().ok())
                    .is_some_and(|id| ids.contains(&id))
        })
        .count()
}
pub(in crate::render) fn placed(s: &Strips, ids: std::ops::Range<u32>) -> usize {
    s.placed.iter().filter(|p| ids.contains(&p.id)).count()
}
fn cached(s: &Strips, ids: std::ops::Range<u32>) -> usize {
    s.rows.iter().filter(|r| ids.contains(&r.id)).count()
}
pub(in crate::render) fn has_caret(s: &Strips) -> bool {
    s.rows.iter().any(|r| {
        s.placed.iter().any(|p| p.id == r.id)
            && match &r.source {
                Source::Cells(key, _, _) => key.caret.is_some(),
                Source::Prose(key) => key.has_cursor(),
                Source::Card(_) => false,
            }
    })
}
fn command_frames(t: &mut Checks) {
    let mut e = base();
    let mut r = Renderer::default();
    t.ok(9908, r.strips.faces.face(4).glyph('A').is_some());
    let cold = frame(&mut r, &e);
    let initial = placed(&r.strips, TEXT);
    let body = cached(&r.strips, TEXT);
    let bars = cached(&r.strips, CHROME);
    t.ok(
        9909,
        r.strips.active()
            && has_caret(&r.strips)
            && initial > 0
            && body > 0
            && bars > 0
            && count(&cold, "a=t,", TEXT.start..CHROME.end) == body + bars,
    );
    t.ok(
        9910,
        r.strips.rows.iter().all(|r| match &r.source {
            Source::Cells(key, _, _) if key.role == super::Role::Text => TEXT.contains(&r.id),
            _ => CHROME.contains(&r.id),
        }),
    );
    t.ok(
        9911,
        !r.strips.glyphs.is_empty()
            && (r.strips.prepared.keys().any(|&id| id < 4)
                || r.strips.painter.counts().next().is_some()),
    );
    let repeat = frame(&mut r, &e);
    t.ok(
        9912,
        repeat.is_empty() && r.strips.active() && has_caret(&r.strips),
    );
    e.update(Char('!'));
    let typed = frame(&mut r, &e);
    t.ok(
        9913,
        has_caret(&r.strips)
            && count(&typed, "a=t,", TEXT) == 1
            && cached(&r.strips, TEXT) == body + 1,
    );
    e.doc_mut().top.line += 1;
    let scroll = frame(&mut r, &e);
    t.ok(
        9914,
        r.strips.active() && scroll.matches("a=p,").count() >= 4,
    );
    e.doc_mut().top.line -= 1;
    let back = frame(&mut r, &e);
    t.ok(
        9915,
        r.strips.active() && count(&back, "a=t,", TEXT) == 0 && back.matches("a=p,").count() >= 4,
    );
    e.scroll_text_pixels(8);
    let smooth = frame(&mut r, &e);
    t.ok(
        9916,
        r.strips.active() && smooth.contains(",Y=12,") && smooth.contains(",y=8,w="),
    );
    e.scroll_text_pixels(-8);
    let home = frame(&mut r, &e);
    t.ok(
        9917,
        !home.is_empty() && r.strips.active() && count(&home, "a=t,", TEXT) == 0,
    );
    let before = e.status.clone();
    e.update(Alt('f'));
    let menu = frame(&mut r, &e);
    t.ok(
        9918,
        e.menu.is_some()
            && placed(&r.strips, POPUP) > 0
            && placed(&r.strips, TEXT) == initial
            && menu.contains(",z=2"),
    );
    e.menu = None;
    e.status = before;
    let closed = frame(&mut r, &e);
    t.ok(
        9919,
        !closed.is_empty() && placed(&r.strips, POPUP) == 0 && !closed.contains("a=t,"),
    );
    let old = e.doc().cursor;
    e.doc_mut().cursor = Pos::new(1, 13);
    e.completion = Some(Completion::new(
        e.doc(),
        Pos::new(1, 12),
        vec!["中文_alpha".into(), "中文_beta".into()],
    ));
    let area = e.completion.as_ref().and_then(|c| e.completion_rect(c));
    let occ = frame(&mut r, &e);
    t.ok(9920, area.is_some() && placed(&r.strips, POPUP) == 0);
    t.ok(
        9921,
        placed(&r.strips, TEXT) > initial && occ.contains("a=p,"),
    );
    e.doc_mut().cursor = old;
    e.completion = None;
    let restore = frame(&mut r, &e);
    t.ok(
        9922,
        !restore.is_empty() && placed(&r.strips, TEXT) == initial && !restore.contains("a=t,"),
    );
    e.listed(
        Target::Explorer,
        "/tmp/proj".into(),
        vec![
            Entry {
                bytes: 0,
                path: "/tmp/proj/Main.hs".into(),
                dir: false,
            },
            Entry {
                bytes: 0,
                path: "/tmp/proj/src".into(),
                dir: true,
            },
        ],
        true,
    );
    let side = frame(&mut r, &e);
    t.ok(9923, !side.is_empty() && cached(&r.strips, CHROME) > bars);

    let mut photo = document(24, 100, "/tmp/picture.png", "");
    photo
        .doc_mut()
        .load_frames(vec![(solid(200, 100, [21, 142, 199, 255]), 0)]);
    frame(&mut r, &photo);
    let again = frame(&mut r, &photo);
    t.ok(
        9924,
        r.placement.is_some()
            && r.strips.active()
            && !has_caret(&r.strips)
            && placed(&r.strips, TEXT) == 0
            && placed(&r.strips, CHROME) >= 3
            && photo.strip_metrics().is_none()
            && again.is_empty(),
    );
    photo.update(Alt('f'));
    let popup = frame(&mut r, &photo);
    t.ok(
        9925,
        placed(&r.strips, POPUP) > 0
            && r.placement.is_some()
            && r.tools.is_none()
            && !popup.contains("a=T,"),
    );
    let mut folder = base();
    folder.doc_mut().folder = Some(Box::new(Folder::new("/tmp".into())));
    r.invalidate();
    frame(&mut r, &folder);
    t.ok(
        9926,
        r.strips.active()
            && placed(&r.strips, TEXT) == 0
            && placed(&r.strips, CHROME) > 0
            && folder.strip_metrics().is_none(),
    );
    let mut e = base();
    frame(&mut r, &e);
    t.ok(9927, r.strips.active() && placed(&r.strips, TEXT) > 0);
    e.config.graphics = false;
    let off = frame(&mut r, &e);
    t.ok(
        9928,
        off.contains("a=d,d=I,")
            && !r.strips.active()
            && r.strips.placed.is_empty()
            && r.strips.glyphs.is_empty()
            && r.strips.prepared.is_empty()
            && r.strips.painter.counts().next().is_none(),
    );
    let mut cell = base();
    cell.caps = Default::default();
    t.ok(9929, frame(&mut r, &cell).is_empty() && !r.strips.active());
    for n in 1..=281 {
        let e = document(12, 50, "/tmp/lru.txt", &format!("unique_row_{n}\n"));
        r.frame(&e);
    }
    t.ok(9930, (1..=256).contains(&cached(&r.strips, TEXT)));
}
pub(super) fn run(t: &mut Checks) {
    controls(t);
    command_frames(t);
}

pub(in crate::render) fn card(
    e: &Editor,
) -> Option<(crate::dialog::Rect, Vec<crate::render::Cell>)> {
    let mut r = Renderer::default();
    let sent = frame(&mut r, e);
    let (cw, ch) = e.caps.cell_size()?;
    let p = r.strips.placed.iter().find(|p| POPUP.contains(&p.id))?;
    let source = &r.strips.rows.iter().find(|c| c.id == p.id)?.source;
    let Source::Card(card) = source else {
        return None;
    };
    if count(&sent, "a=p,", POPUP) == 0 {
        return None;
    }
    Some((
        crate::dialog::Rect {
            x: p.x / cw,
            y: p.y / ch,
            w: p.w / cw,
            h: p.h / ch,
        },
        card.cells.to_vec(),
    ))
}

pub(in crate::render) fn panel_rows(e: &Editor) -> Vec<(usize, Vec<crate::render::Cell>)> {
    let l = e.layout();
    let mut r = Renderer::default();
    frame(&mut r, e);
    let h = e.caps.cell_size().unwrap().1;
    r.strips
        .placed
        .iter()
        .filter_map(|p| {
            let y = p.y / h;
            if !(l.top..l.terminal_top).contains(&y) {
                return None;
            }
            let source = &r.strips.rows.iter().find(|c| c.id == p.id)?.source;
            match source {
                Source::Cells(k, c, _) if k.role == super::Role::Bar => Some((y, c.to_vec())),
                _ => None,
            }
        })
        .collect()
}
