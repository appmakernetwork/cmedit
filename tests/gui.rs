//! Replay window damage into a separate framebuffer. Every frame, including
//! popup removal and a fractional scroll, must agree with a full redraw.
use cmedit_rs::{
    caps::Caps,
    config::Config,
    editor::Editor,
    formats::image::{Image, Mode},
    input::{Button, Key, Mods, Mouse, Nav},
    platform::gui::CELL,
    render::gui::Surface,
};
fn editor() -> Editor {
    let mut e = Editor::new(
        16,
        44,
        Config {
            graphics: true,
            ..Config::default()
        },
    );
    e.caps = Caps::window(CELL);
    e
}
fn paint(e: &Editor, s: &mut Surface, pixels: &mut Vec<[u8; 4]>) -> usize {
    let size = (e.cols * CELL.0 + 3, e.rows * CELL.1 + 7);
    let damage = s.frame(e, size, false);
    let (w, h) = size;
    pixels.resize(w * h, [0; 4]);
    let mut touched = 0;
    for r in damage {
        assert!(r.x + r.w <= w && r.y + r.h <= h);
        for y in r.y..r.y + r.h {
            let i = y * w + r.x;
            pixels[i..i + r.w].copy_from_slice(&s.image().pixels[i..i + r.w]);
        }
        touched += r.w * r.h;
    }
    let mut full = Surface::default();
    full.frame(e, size, true);
    if let Some(i) = pixels
        .iter()
        .zip(&full.image().pixels)
        .position(|(p, q)| p != q)
    {
        panic!("stale native pixels at ({}, {})", i % w, i / w);
    }
    touched
}
#[test]
fn sparse_updates_cursor_resize_and_popup_removal() {
    let mut e = editor();
    let mut s = Surface::default();
    let mut pixels = vec![];
    let all = paint(&e, &mut s, &mut pixels);
    assert_eq!(paint(&e, &mut s, &mut pixels), 0);
    e.update(Key::Char('R'));
    let delta = paint(&e, &mut s, &mut pixels);
    assert!(
        delta > 0 && delta < all / 4,
        "single typing damage {delta} of {all}"
    );
    for key in [
        Key::Char('界'),
        Key::Char('e'),
        Key::Char('\u{301}'),
        Key::Nav(Nav::Left, Mods::default()),
        Key::Backspace,
        Key::Ctrl('f'),
        Key::Char('r'),
        Key::Esc,
        Key::Alt('f'),
        Key::Nav(Nav::Down, Mods::default()),
        Key::Esc,
        Key::Focus(false),
        Key::Focus(true),
        Key::Ctrl('+'),
        Key::Ctrl('+'),
        Key::Ctrl('0'),
    ] {
        e.update(key);
        paint(&e, &mut s, &mut pixels);
    }
    for (rows, cols) in [(3, 7), (11, 41), (20, 60)] {
        e.resize(rows, cols);
        paint(&e, &mut s, &mut pixels);
        assert_eq!(paint(&e, &mut s, &mut pixels), 0);
    }
    assert_eq!(s.frame(&e, (603, 407), true)[0].w, 603);
}
#[test]
fn fractional_scroll_and_theme_invalidation() {
    let mut e = editor();
    let mut s = Surface::default();
    let mut pixels = vec![];
    e.update(Key::Paste(
        (0..50).map(|i| format!("record {i}\n")).collect(),
    ));
    e.update(Key::Nav(
        Nav::Home,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    paint(&e, &mut s, &mut pixels);
    for _ in 0..3 {
        e.update(Key::Mouse(Mouse {
            button: Button::WheelDown,
            x: 200,
            y: 90,
            pressed: true,
            drag: false,
            mods: Mods::default(),
            clicks: 1,
        }));
        paint(&e, &mut s, &mut pixels);
    }
    assert!(e.doc().scroll_px > 0);
    e.config.theme = "flashbang".into();
    assert_eq!(paint(&e, &mut s, &mut pixels), pixels.len());
}
#[test]
fn native_image_survives_modal_and_is_released_on_close() {
    let mut e = editor();
    let mut s = Surface::default();
    let mut pixels = vec![];
    let red = [240, 20, 33, 255];
    e.doc_mut().image = Some(
        Image {
            mode: Mode::Auto,
            kind: "Fixture",
            width: 142,
            height: 75,
            pixels: vec![red; 142 * 75],
            zoom: 0,
            x: 0,
            y: 0,
        }
        .into(),
    );
    paint(&e, &mut s, &mut pixels);
    assert!(pixels.contains(&red));
    let before = pixels.clone();
    e.update(Key::Alt('f'));
    paint(&e, &mut s, &mut pixels);
    assert!(before != pixels);
    e.update(Key::Esc);
    paint(&e, &mut s, &mut pixels);
    assert!(pixels.contains(&red));
    e.doc_mut().image = None;
    paint(&e, &mut s, &mut pixels);
    assert!(!pixels.contains(&red));
}

#[test]
fn configured_font_roundtrips_and_repaints_without_touching_text() {
    let mut e = editor();
    assert!(e.config.set("text-font", "").is_err());
    assert!(e.config.set("text-font", "foo\nbar").is_err());
    e.config.set("text-font", "CMeDit Mono").unwrap();
    assert_eq!(e.config.text_font, "builtin");
    e.config.set("text-font", "Fira Code").unwrap();
    let config = cmedit_rs::settings::rewrite("text-font = builtin # current\n", &e.config);
    assert!(config.contains("text-font = Fira Code # current"));
    let mut cfg = Config::default();
    assert!(cfg.apply(&config).is_empty());
    assert_eq!(cfg.text_font, "Fira Code");
    let mut s = Surface::default();
    let mut pixels = vec![];
    e.update(Key::Paste("Book 1234".into()));
    paint(&e, &mut s, &mut pixels);
    let before = pixels.clone();
    e.faces.primary = Some(cmedit_rs::vector::font::bundled("fine"));
    e.faces.version += 1;
    paint(&e, &mut s, &mut pixels);
    assert!(before != pixels);
    assert_eq!(e.doc().buffer.text(), "Book 1234")
}
