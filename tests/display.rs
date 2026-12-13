//! Reconstruct output on the software VT, including the effects of a regional
//! scroll, OSC 8, repeated characters and styled wide-cell continuations.
use cmedit_rs::{
    buffer::{Buffer, Pos},
    config::Config,
    editor::{Editor, Effect},
    input::{Button, Key, Mods, Mouse},
    render::{Renderer, Screen, draw},
    vt::Vt,
};

fn editor(text: &str) -> Editor {
    let mut e = Editor::new(
        18,
        72,
        Config {
            wrap: false,
            ..Config::default()
        },
    );
    e.doc_mut().buffer = Buffer::new(text);
    e.doc_mut().mark_saved();
    e
}
fn compare(vt: &Vt, e: &Editor) {
    let mut s = Screen::default();
    draw(e, &mut s);
    for y in 0..s.rows {
        let row = vt.view(0, y);
        for (x, g) in row.iter().enumerate() {
            assert_eq!(g.ch, s.cells[y * s.cols + x].ch, "col={x} row={y}");
            if g.ch != '\0' {
                assert_eq!(g.link().map(|s| &**s), s.target(y, x), "link at {x},{y}");
            }
        }
    }
}
#[test]
fn accelerated_frames_replay_exactly_and_scroll_in_both_directions() {
    let text = (0..160)
        .map(|i| {
            format!(
                "{i:03} {} 中 https://test/{i} end\n",
                char::from(b'a' + (i % 24) as u8).to_string().repeat(35)
            )
        })
        .collect::<String>();
    let mut e = editor(&text);
    e.caps.receive("[?1;5;1R");
    e.caps.receive("[?62;22c");
    let mut r = Renderer::default();
    let mut vt = Vt::new(e.rows, e.cols, 0);
    vt.feed(b"\x1b[?7l");
    for (idx, top) in [0, 1, 4, 2, 2, 7, 50, 48, 75, 77, 74, 0]
        .into_iter()
        .enumerate()
    {
        e.doc_mut().top.line = top;
        e.doc_mut().cursor = Pos::start(top);
        let frame = r.frame(&e);
        match idx {
            0 => assert!(frame.contains("\x1b[34b")),
            1 => assert!(frame.contains("\x1b[1S")),
            2 => assert!(frame.contains("\x1b[3S")),
            3 => assert!(frame.contains("\x1b[2T")),
            4 => assert!(!frame.contains("\x1b[r")),
            _ => {}
        }
        vt.feed(frame.as_bytes());
        compare(&vt, &e)
    }
}
#[test]
fn silent_or_unrecognised_probe_replies_keep_portable_output() {
    for reply in ["", "[?1;3R", "[?2;5R", "[?1;4R", "[1;5R"] {
        let mut e = editor("aaaaaaaaaaaaaaaaaaaaa\na\nb\nc");
        e.caps.receive(reply);
        let mut r = Renderer::default();
        assert!(r.frame(&e).contains("aaaaaaaaaaaaaaaaaaaaa"));
        e.doc_mut().top.line = 1;
        assert!(!r.frame(&e).contains("\x1b[r"));
    }
}
#[test]
fn hyperlink_targets_survive_wide_glyphs_and_are_closed_before_next_frame() {
    let mut e = editor("aa https://host/界. tail");
    let mut s = Screen::default();
    draw(&e, &mut s);
    let l = e.layout();
    let x = l.left + 16;
    let target = "https://host/%E7%95%8C";
    assert_eq!(s.target(l.top, x), Some(target));
    assert_eq!(s.target(l.top, x + 1), Some(target));
    assert_eq!(s.target(l.top, x + 2), None);
    let mut r = Renderer::default();
    let frame = r.frame(&e);
    assert!(frame.contains(&format!(";{target}\x1b\\")));
    assert!(frame.contains("\x1b]8;;\x1b\\"));
    let event = |button, ctrl| {
        Key::Mouse(Mouse {
            button,
            pressed: button != Button::None,
            mods: Mods {
                ctrl,
                ..Default::default()
            },
            x: l.left + 9,
            y: l.top,
            clicks: 1,
            drag: button == Button::None,
        })
    };
    for key in [event(Button::Left, true), event(Button::Right, false)] {
        assert_eq!(e.update(key), [Effect::OpenLink(target.into())]);
    }
    e.update(event(Button::None, false));
    assert_eq!(e.hover_url.as_deref(), Some(target));
    e.update(Key::Ctrl('a'));
    assert!(e.hover_url.is_none());
    e.doc_mut().buffer = Buffer::new("aa https://test/界. tail");
    let changed = r.frame(&e);
    assert!(changed.contains("https://test/%E7%95%8C"));
}

#[test]
fn optional_graphics_uses_resident_rows_and_falls_back_on_silent_terminals() {
    let mut e = editor("line one\nline two\nline three");
    e.config.set("text-render", "graphics").unwrap();
    assert!(e.config.graphics);
    let mut r = Renderer::default();
    assert!(!r.frame(&e).contains("\x1b_G"));
    e.caps.receive("_Gi=31;OK");
    assert!(!e.can_graphics());
    e.caps.receive("[6;16;8t");
    let first = r.frame(&e);
    assert!(first.contains("\x1b_Ga=t,f=32,q=2,i=210"));
    assert!(!r.frame(&e).contains("\x1b_G"));
    e.update(Key::Char('Q'));
    assert_eq!(r.frame(&e).matches("\x1b_Ga=t,f=32,q=2,i=210").count(), 1);
    let v = e.layout().view;
    e.update(Key::Ctrl('='));
    assert!(e.layout().view.width < v.width && e.layout().view.height < v.height);
    e.update(Key::Ctrl('0'));
    assert_eq!(e.layout().view.width, v.width);
    e.config.set("text-render", "terminal").unwrap();
    assert!(r.frame(&e).contains("\x1b_Ga=d,d=I,q=2,i=210"));
    assert!(!r.frame(&e).contains("\x1b_G"));
    assert!(e.config.set("text-render", "invalid").is_err())
}
#[test]
fn unsupported_glyph_rows_stay_native() {
    let mut e = editor("👑e\u{301}");
    e.config.graphics = true;
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    let mut r = Renderer::default();
    let frame = r.frame(&e);
    assert!(frame.contains("👑e\u{301}"));
    assert!(
        !frame
            .split("\x1b_Ga=p,q=2,C=1,i=210")
            .skip(1)
            .any(|line| line.split("\x1b\\").next().unwrap().contains(",p=2,"))
    )
}

#[test]
fn theme_picker_previews_without_writing_and_all_buttons_hit() {
    use cmedit_rs::{
        dialog::{Kind, THEME_CHOICES},
        input::Nav,
        menu::Action,
    };
    let mut e = editor("example");
    let mut r = Renderer::default();
    let right = Key::Nav(Nav::Right, Mods::default());
    e.resize(24, 80);
    e.update(Key::Alt('v'));
    e.update(Key::Char('m'));
    assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::Theme);
    e.update(right.clone());
    e.update(right);
    assert_eq!(e.theme_name(), "light-terminal");
    assert_eq!(e.config.theme, "auto");
    assert!(r.frame(&e).contains("\x1b]12;rgb:20/20/20"));
    e.update(Key::Esc);
    assert_eq!(e.theme_name(), "auto");
    assert!(r.frame(&e).contains("\x1b]12;rgb:e8/e8/e8"));
    for (i, name) in THEME_CHOICES.iter().enumerate() {
        e.action(Action::Theme);
        let d = e.dialog.as_ref().unwrap();
        assert_eq!(d.focus, i.saturating_sub(1));
        let rect = d.rect(e.rows, e.cols);
        assert!(rect.w <= 78);
        let boxes = d.button_positions(rect);
        assert_eq!(boxes.len(), 8);
        assert_eq!(boxes[7].y, boxes[0].y + 2);
        let b = boxes[i];
        e.update(Key::Mouse(Mouse {
            x: b.x + 1,
            y: b.y,
            button: Button::Left,
            pressed: true,
            drag: false,
            clicks: 1,
            mods: Mods::default(),
        }));
        assert!(e.dialog.is_none());
        assert_eq!(e.config.theme, *name);
        assert!(
            e.menu_items(3)
                .iter()
                .any(|item| item.action == Action::Theme && item.label.contains(name))
        );
    }
    e.action(Action::Theme);
    e.update(Key::Tab);
    e.update(Key::Enter);
    assert_eq!(e.config.theme, "graphite");
    for (word, name) in [
        ("dark", "dark-terminal"),
        ("light", "light-terminal"),
        ("cherry", "cherry-blossom"),
        ("cherryblossom", "cherry-blossom"),
    ] {
        e.config.set("theme", word).unwrap();
        assert_eq!(e.theme_name(), name);
    }
}
#[test]
fn clipped_dialog_keeps_the_selected_button_visible() {
    use cmedit_rs::dialog::Dialog;
    let mut d = Dialog::theme("auto");
    for rows in [3, 4, 7, 9, 12, 80] {
        for cols in 5..112 {
            let r = d.rect(rows, cols);
            for i in 0..8 {
                d.focus = i;
                let positions = d.button_positions(r);
                assert!(positions[i].w != 0);
                for (a, b) in positions.iter().enumerate().filter(|(_, b)| b.w != 0) {
                    assert!(b.y > r.y && b.y + 1 < r.y + r.h && b.x > r.x && b.x + b.w < r.x + r.w);
                    assert!(!positions[..a].iter().any(|p| p.contains(b.x, b.y)));
                }
            }
        }
    }
}

#[test]
fn live_find_respects_words_case_and_wide_glyphs_in_the_viewport() {
    use cmedit_rs::render::Style;
    let mut e = editor("abAB abc ab AB 界界\nab aB\n");
    let lit = |e: &Editor| {
        let mut s = Screen::default();
        draw(e, &mut s);
        s.cells.iter().filter(|c| c.style == Style::Find).count()
    };
    e.update(Key::Ctrl('f'));
    e.update(Key::Paste("ab".into()));
    assert_eq!(lit(&e), 14);
    e.update(Key::Tab);
    e.update(Key::Tab);
    e.update(Key::Char(' ')); // whole words
    assert_eq!(lit(&e), 8);
    e.update(Key::BackTab);
    e.update(Key::Char(' ')); // case sensitive
    assert_eq!(lit(&e), 4);
    e.update(Key::Esc);
    assert_eq!(lit(&e), 0);
    e.update(Key::Ctrl('f'));
    e.update(Key::Char('界'));
    assert_eq!(lit(&e), 4);
}

#[test]
fn live_find_highlights_a_match_split_by_wrapping_or_scrolled_past_the_left_edge() {
    use cmedit_rs::render::Style;
    let mut e = editor("");
    let width = e.layout().view.width;
    e.doc_mut().buffer = Buffer::new(&format!("{}WORD{}", "x".repeat(width - 2), "y".repeat(128)));
    e.config.wrap = true;
    e.update(Key::Ctrl('f'));
    e.update(Key::Paste("WORD".into()));
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert_eq!(s.cells.iter().filter(|c| c.style == Style::Find).count(), 4);
    e.config.wrap = false;
    e.doc_mut().left = width;
    draw(&e, &mut s);
    assert_eq!(s.cells.iter().filter(|c| c.style == Style::Find).count(), 2);
}
