//! Cross-check the shared layout against keyboard, mouse and both renderers.
use cmedit_rs::{
    buffer::{Buffer, Pos},
    caps::Caps,
    config::Config,
    document::Document,
    editor::Editor,
    input::{Button, Key, Mods, Mouse, Nav},
    lint::{Diagnostic, Severity, Tool},
    menu::Action,
    platform::gui::CELL,
    prose::{Kind, SCALE, markdown::SYNTAX},
    render::{Renderer, gui::Surface},
};
fn test_editor(body: &str) -> Editor {
    let mut e = Editor::new(
        15,
        46,
        Config {
            graphics: true,
            prose: true,
            numbers: true,
            ..Config::default()
        },
    );
    e.caps = Caps::window(CELL);
    let (b, _) = Buffer::from_file(body);
    let mut d = Document::new(b, Default::default());
    d.path = Some("sample.md".into());
    e.loaded(d);
    e.status.clear();
    e
}
fn click(x: usize, y: usize, drag: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button: Button::Left,
        drag,
        pressed: true,
        mods: Mods::default(),
        clicks: 1,
    })
}
fn down() -> Key {
    Key::Nav(Nav::Down, Mods::default())
}

#[test]
fn menu_toggle_config_and_silent_terminal() {
    let mut e = Editor::new(24, 80, Config::default());
    let shows = |e: &Editor| e.menu_items(3).iter().any(|m| m.action == Action::Prose);
    assert!(!shows(&e));
    e.action(Action::Prose);
    assert!(!e.config.prose);
    e.config.prose = true;
    assert!(e.prose_view().is_none());
    let mut r = Renderer::default();
    assert!(!r.frame(&e).contains("\x1b_G"));
    e.config.prose = false;
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    assert!(shows(&e));
    e.action(Action::Prose);
    assert!(e.config.prose && e.config.graphics && e.config.prose_preview);
    assert!(e.prose_view().is_some());
    let mut cfg = Config::default();
    let text =
        cmedit_rs::settings::rewrite("prose-mode = off\nprose-live-preview = on\n", &e.config);
    assert!(cfg.apply(&text).is_empty() && cfg.prose && cfg.prose_preview);
    assert!(r.frame(&e).contains("i=210"));
    assert!(!r.frame(&e).contains("Ga=t,"));
    e.action(Action::Prose);
    assert!(e.config.graphics && !e.config.prose);
    assert!(r.frame(&e).contains("Ga=d,d=I"));
}
#[test]
fn click_hidden_markdown_reveals_source_without_changing_source_positions() {
    let text = "# Heading one\n**Hello** café world\n> quote\n```rs\n# literal\n```\n- list";
    let mut e = test_editor(text);
    let v = e.prose_view().unwrap();
    let rows = v.visible();
    assert_eq!(rows[0].layout.kind, Kind::H1);
    assert_eq!(rows[4].layout.kind, Kind::Code);
    assert_eq!(rows[6].layout.kind, Kind::Bullet);
    assert!(rows[0].row().glyphs.iter().any(|g| g.style & SYNTAX != 0));
    assert!(rows[1].row().glyphs.iter().all(|g| g.style & SYNTAX == 0));
    let x = v.left + (rows[1].row().x(5) / SCALE) as usize;
    let y = v.y + rows[1].y as usize + 10;
    assert_eq!(v.hit(x, y), Pos::new(1, 5));
    e.update(click(x, y, false));
    assert_eq!(e.doc().cursor, Pos::new(1, 5));
    let rows = e.prose_view().unwrap().visible();
    assert!(rows[1].row().glyphs.iter().any(|g| g.style & SYNTAX != 0));
    e.update(Key::Char('!'));
    assert_eq!(e.doc().buffer.line(1), "**Hel!lo** café world");
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), text);
}
#[test]
fn wrapping_selection_navigation_and_pixel_scroll() {
    let mut e = test_editor(&format!(
        "# title\n{}\nend",
        "word after word 🌲 ".repeat(90)
    ));
    e.update(Key::Alt('z'));
    let v = e.prose_view().unwrap();
    let h = v.line(0).height;
    e.update(down());
    assert_eq!(e.doc().cursor.line, 1);
    e.update(down());
    let second = e.prose_view().unwrap().line(1).rows[1].start;
    assert_eq!(e.doc().cursor, Pos::new(1, second));
    e.update(Key::Nav(
        Nav::Down,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    assert!(
        e.doc()
            .selection()
            .is_some_and(|(a, b)| a.col == second && b.col > second)
    );
    e.scroll_text_pixels(h as isize);
    assert_eq!((e.doc().top.line, e.doc().scroll_px), (1, 0));
    e.scroll_text_pixels(-(h as isize));
    assert_eq!((e.doc().top.line, e.doc().scroll_px), (0, 0));
    let v = e.prose_view().unwrap();
    let rows = v.visible();
    let item = &rows[2];
    let pos = Pos::new(1, item.row().start + 3);
    let x = v.left + (item.row().x(pos.col) / SCALE) as usize;
    let y = v.y + item.y as usize + 6;
    e.update(click(x, y, false));
    assert_eq!(e.doc().cursor, pos);
    e.update(click(x, y + 24, true));
    assert!(e.doc().selection().unwrap().1.col > pos.col);
    e.update(Key::Nav(Nav::End, Mods::default()));
    let v = e.prose_view().unwrap();
    assert!(v.scroll > 0 && v.visible().iter().any(|r| r.line == 1 && r.last()));
}
#[test]
fn horizontal_pan_and_measured_scrollbar() {
    let mut e = test_editor(&format!(
        "{}\n{}",
        "Alphabet ".repeat(24),
        "# Tall heading\n".repeat(18)
    ));
    e.update(Key::Nav(Nav::End, Mods::default()));
    let v = e.prose_view().unwrap();
    assert!(v.pan > 0);
    let x = (v.line(0).rows[0].x(v.cursor.col) / SCALE) as usize - v.scroll_x();
    assert!(x < v.metrics.width && x > v.metrics.width - 40);
    assert_eq!(v.hit(x, v.y + 5), v.cursor);
    e.update(Key::Nav(Nav::Home, Mods::default()));
    assert_eq!(e.doc().left, 0);
    for _ in 0..10 {
        e.update(down());
    }
    let v = e.prose_view().unwrap();
    assert!(v.top > 0);
    let bar = v.track(11);
    assert!(bar.start > 0 && bar.length < 11);
    assert_eq!(bar.locate(0), (0, 0));
    assert!(bar.locate(11).0 > v.top);
    let x = e.cols * 10 - 1;
    e.update(click(x, 24, false));
    assert_eq!(e.doc().top.line, 0);
    e.update(click(x, 218, true));
    assert!(e.doc().top.line > 4);
}
#[test]
fn asynchronous_lint_changes_one_strip_and_clears_all_pixels() {
    let mut e = test_editor("\nprint(missing_name)\n");
    let mut s = Surface::default();
    let size = (460, 300);
    s.frame(&e, size, false);
    let clean = s.image().pixels.clone();
    let mut r = Renderer::default();
    r.frame(&e);
    let warn = Diagnostic {
        pos: Pos::new(1, 6),
        severity: Severity::Warning,
        tool: Tool::Ruff,
        span: (6, 18),
        code: "F821".into(),
        message: "unknown".into(),
    };
    e.issues.attached = vec![warn];
    s.frame(&e, size, false);
    assert_ne!(
        s.image()
            .pixels
            .iter()
            .filter(|p| p[0] > 200 && p[1] > 120 && p[2] < 80)
            .count(),
        0
    );
    assert_eq!(r.frame(&e).matches("Ga=t,").count(), 1);
    assert!(!r.frame(&e).contains("Ga=t,"));
    e.issues.attached.clear();
    s.frame(&e, size, false);
    assert!(s.image().pixels == clean);
    assert!(!r.frame(&e).contains("Ga=t,"));
}
#[test]
fn giant_lines_fall_back_and_vertical_jumps_are_bounded() {
    let mut e = test_editor(&"x".repeat(1_000_000));
    assert!(e.prose_view().is_none());
    e.update(Key::Nav(Nav::End, Mods::default()));
    assert_eq!(e.doc().cursor.col, 1_000_000);
    let mut e = test_editor(&"small line\n".repeat(100_000));
    e.update(Key::Nav(
        Nav::End,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    let v = e.prose_view().unwrap();
    assert!(v.top > 99_900);
    assert!(v.track(12).start > 0);
}
