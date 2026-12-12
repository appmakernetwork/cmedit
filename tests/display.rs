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
