//! Graphical cards, search, settings and thumbnail changes from TextOverlaySpec.
use super::{Content, SIZE, Surface, is_popup, kitty, mono, native, pixels};
use crate::{
    browser::{self, Tree},
    buffer::Pos,
    caps::Caps,
    dialog::{Dialog, Kind},
    editor::Editor,
    folder::{
        Entry, Visit,
        location::{self, Candidate, Location},
    },
    input::{
        Key::{self, *},
        Mods, Nav as N,
    },
    menu::Action,
    original::{
        Checks, Scratch,
        encode::{png, solid},
        panel::{NONE, press},
    },
    picker,
    render::{Renderer, original_prose_rows::notes},
    search_panel::Version,
    settings::ROWS,
    vector::font::{Face, text::embedded},
};
use kitty::{TEXT, card, frame, has_caret, placed};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn prose() -> Editor {
    let mut e = notes();
    e.resize(20, 64);
    e
}
fn message() -> Editor {
    let mut e = prose();
    e.open_error("sample.mkv: too large to open (829.6 MB, limit 100.0 MB)".into());
    e
}
fn pressed(k: Key) -> Editor {
    let mut e = mono();
    e.update(k);
    e
}
fn dialogs(t: &mut Checks) {
    let mut browser = prose();
    browser.listed(
        browser::Target::Folder,
        "/tmp".into(),
        vec![
            browser::Entry {
                bytes: 0,
                path: "/tmp/Design".into(),
                dir: true,
            },
            browser::Entry {
                bytes: 0,
                path: "/tmp/test.py".into(),
                dir: false,
            },
        ],
        true,
    );
    let first = card(&browser);
    browser.update(Nav(N::Down, NONE));
    t.ok(
        9964,
        first.as_ref().map(|p| p.0) == Some(Tree::rect(browser.rows, browser.cols))
            && card(&browser) != first,
    );
    let mut no_kitty = message();
    no_kitty.caps = Caps::default();
    no_kitty.caps.receive("[6;20;10t");
    let mut no_size = message();
    no_size.caps = Caps::default();
    no_size.caps.receive("_Gi=31;OK");
    let mut off = message();
    off.config = Default::default();
    let yes = [
        message(),
        pressed(Ctrl('f')),
        pressed(Ctrl('r')),
        pressed(Ctrl(',')),
        pressed(Function(1, NONE)),
    ];
    t.eq(
        9965,
        (
            yes.each_ref().map(|e| card(e).is_some()),
            [no_kitty, no_size, off]
                .each_ref()
                .map(|e| card(e).is_some()),
        ),
        ([true; 5], [false; 3]),
    );

    let mut workspace = pressed(CtrlShift('h'));
    let before = kitty::panel_rows(&workspace);
    let panel_rows = before.len();
    let layout = workspace.layout();
    workspace.update(Char('z'));
    let changed = kitty::panel_rows(&workspace) != before;
    workspace.update(Backspace);
    workspace.dialog = Some(Dialog::new(
        Kind::ReplaceFiles,
        "Replace in Files",
        "Replace across 30 files?",
        &["Replace All", "Cancel"],
    ));
    let overlay = card(&workspace);
    workspace.update(Esc);
    t.eq(
        9966,
        (
            workspace.graphics(),
            workspace.strip_metrics().is_none(),
            panel_rows,
            changed,
            overlay.is_some(),
            workspace.panel.visible,
        ),
        (true, true, layout.view.height, true, true, true),
    );
    let mut r = Renderer::default();
    frame(&mut r, &workspace);
    let search = r.strips.active() && has_caret(&r.strips);
    t.ok(9967, search && frame(&mut r, &workspace).is_empty());

    let mut loading = prose();
    loading.loading = Some(("sample.csv".into(), 0));
    let shown = card(&loading);
    loading.loading = Some(("sample.csv".into(), 1));
    let mut odd = mono();
    odd.open_error("file-🪐.png".into());
    let mut defs = mono();
    let mut p = picker::Picker::new("/tmp".into(), false, vec![]);
    p.definition = Some("foo".into());
    p.add_definitions(vec![picker::Entry {
        label: "file.hs:1:1  foo = 1".into(),
        choice: picker::Choice::Definition(Box::new(picker::Definition {
            path: "/tmp/file.hs".into(),
            pos: Pos::ZERO,
            len: 3,
            location_bytes: 11,
            version: Version::Open(1, 0),
        })),
    }]);
    defs.picker = Some(p);
    let mut about = mono();
    about.action(Action::About);
    let quick = pressed(Ctrl('p'));
    t.eq(
        9968,
        [
            shown.is_some(),
            card(&loading) != shown,
            card(&odd).is_some(),
            card(&defs).is_some(),
            card(&about).is_some(),
            card(&quick).is_some(),
        ],
        [true; 6],
    );
    let mut surface = Surface::default();
    let labels = |s: &mut Surface, e: &Editor| {
        s.frame(e, SIZE, false);
        s.layers
            .iter()
            .filter(|l| is_popup(l))
            .flat_map(|l| l.img.pixels.iter().copied())
            .collect::<Vec<_>>()
    };
    let missing = labels(&mut surface, &odd);
    let base_card = surface.layers.iter().any(is_popup);
    let f = mono_with_saturn();
    assert_eq!(f.glyph('🪐'), embedded(4).glyph('Z'));
    odd.faces.version += 1;
    odd.faces.fallback.push(Arc::new(f));
    let second = labels(&mut surface, &odd);
    t.ok(
        9969,
        base_card && surface.layers.iter().any(is_popup) && missing != second,
    );

    let mut r = Renderer::default();
    let base = prose();
    frame(&mut r, &base);
    let error = message();
    let popup = frame(&mut r, &error);
    let live = r.strips.active() && placed(&r.strips, TEXT) > 0;
    let repeat = frame(&mut r, &error);
    frame(&mut r, &base);
    t.ok(
        9972,
        live && popup.matches(",z=6").count() == 1
            && repeat.is_empty()
            && placed(&r.strips, 2390000000..2400000000) == 0,
    );
}

// Haskell supplies a font lookup function mapping the planet to Z.
// Substitute only this test copy's cmap with one format 12 group.
fn mono_with_saturn() -> Face {
    let mut b = include_bytes!("../../assets/CMeDitMono-Regular.ttf").to_vec();
    let n = u16::from_be_bytes(b[4..6].try_into().unwrap()) as usize;
    let rec = b[12..12 + n * 16]
        .as_chunks::<16>()
        .0
        .iter()
        .find(|v| v.starts_with(b"cmap"))
        .unwrap();
    let start = u32::from_be_bytes(rec[8..12].try_into().unwrap()) as usize;
    let gid = embedded(4).glyph('Z').unwrap() as u32;
    let c = '🪐' as u32;
    let words = [1u32, 3 << 16 | 10, 12, 12 << 16, 28, 0, 1, c, c, gid];
    for (i, v) in words.iter().enumerate() {
        b[start + i * 4..start + i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    Face::parse(b.into(), 0).unwrap()
}
fn settings(t: &mut Checks) {
    let choice = |e: &Editor| {
        e.settings
            .as_ref()
            .map(|st| ROWS[st.selected].current(&st.draft))
    };
    let expanded = || {
        let mut e = pressed(Ctrl(','));
        e.update(Nav(N::Down, Mods { alt: true, ..NONE }));
        e
    };
    let settings = pressed(Ctrl(','));
    let mut e = expanded();
    let first = card(&e);
    e.update(Nav(N::Down, NONE));
    let moved = card(&e);
    let same = choice(&settings) == choice(&e);
    e.update(Esc);
    let cancel = card(&e) == card(&settings);
    let mut e = expanded();
    let list = e.settings.as_ref().and_then(|s| s.popup);
    e.update(Nav(N::Down, NONE));
    e.update(Enter);
    t.ok(
        9970,
        list.is_some()
            && first != moved
            && same
            && cancel
            && choice(&settings) != choice(&e)
            && e.settings.is_some_and(|s| s.popup.is_none()),
    );
    let mut e = expanded();
    let menu = e
        .settings
        .as_ref()
        .and_then(|s| s.layout(e.rows, e.cols).dropdown(s, s.popup?));
    t.ok(
        9971,
        menu.is_some_and(|(rect, start)| {
            e.update(CellMouse(press(rect.x + 2, rect.y, 1)));
            choice(&e) == Some(start) && e.settings.is_some_and(|s| s.popup.is_none())
        }),
    );
}
fn folder(t: &mut Checks) {
    let tmp = Scratch::new();
    let path = tmp.file("test.png", png(&solid(64, 64, [255; 4])));
    let mut e = native(kitty::base());
    e.folder_ready(
        tmp.0.clone(),
        vec![
            Entry::new(tmp.0.join("Design"), true, 0, 0),
            Entry::new(path, false, 500, 0),
        ],
        Visit::Open,
    );
    let mut loc = Location::new(std::path::Path::new("/tmp"), None);
    loc.request(&tmp.0, None, false, false);
    loc.apply(location::complete(
        vec![
            Candidate {
                name: "Design".into(),
                folder: true,
            },
            Candidate {
                name: "test.png".into(),
                folder: false,
            },
        ],
        "",
        false,
    ));
    loc.cycle(1);
    loc.selected = Some(0);
    e.doc_mut().folder.as_mut().unwrap().location = Some(loc);
    let draw = |e: &Editor| {
        let l = e.layout();
        let popup = e
            .doc()
            .folder
            .as_ref()
            .unwrap()
            .location
            .as_ref()
            .and_then(|f| f.popup(l));
        let image = pixels(&mut Surface::default(), e);
        let area = popup.map_or_else(Vec::new, |r| {
            (r.y * 20..(r.y + r.h) * 20)
                .flat_map(|y| {
                    let start = y * SIZE.0 + r.x * 10;
                    image[start..start + r.w * 10].to_vec()
                })
                .collect()
        });
        (popup.map_or(0, |r| r.h), area)
    };
    let a = draw(&e);
    e.doc_mut()
        .folder
        .as_mut()
        .unwrap()
        .location
        .as_mut()
        .unwrap()
        .selected = Some(1);
    let b = draw(&e);
    e.doc_mut().folder.as_mut().unwrap().location = None;
    t.ok(9973, a.0 == 2 && b.0 == 2 && a.1 != b.1 && draw(&e).0 == 0);

    let mut s = Surface::default();
    let before = pixels(&mut s, &e);
    let mut driver = crate::app::Thumbs::default();
    let mut ready = driver.tick(&mut e);
    t.ok(
        9974,
        s.layers.iter().any(|l| matches!(l.key, Content::Tile(_))) && (ready || driver.running()),
    );
    let until = Instant::now() + Duration::from_secs(5);
    while !ready && driver.running() && Instant::now() < until {
        ready = driver.tick(&mut e);
        std::thread::yield_now();
    }
    let dirty = s.frame(&e, SIZE, false);
    let after = s.image().pixels.clone();
    let quiet = s.frame(&e, SIZE, false);
    let status = e.status.clone();
    e.open_error("Error opening file".into());
    s.frame(&e, SIZE, false);
    let popup = s.layers.iter().any(is_popup);
    e.update(Esc);
    e.status = status;
    t.ok(
        9975,
        ready
            && !dirty.is_empty()
            && after != before
            && quiet.is_empty()
            && popup
            && pixels(&mut s, &e) == after,
    );
}
pub(super) fn run(t: &mut Checks) {
    dialogs(t);
    settings(t);
    folder(t);
}
