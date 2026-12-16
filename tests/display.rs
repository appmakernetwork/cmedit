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
fn diagnostics_decorate_the_selection_and_every_cell_of_a_wide_glyph() {
    use cmedit_rs::{
        lint::{Diagnostic, Severity, Tool},
        render::Style,
    };
    let mut e = editor("abc\n界xy\n");
    e.config.numbers = true;
    e.issues.attached = vec![Diagnostic {
        tool: Tool::Ruff,
        pos: Pos::new(1, 0),
        span: (0, 2),
        severity: Severity::Warning,
        code: "W".into(),
        message: "warning".into(),
    }];
    let mut s = Screen::default();
    let l = e.layout();
    draw(&e, &mut s);
    let line = (l.top + 1) * s.cols;
    assert_eq!(s.cells[line].style, Style::GutterIssue(Severity::Warning));
    e.doc_mut().select(Pos::new(1, 0), Pos::new(1, 1));
    draw(&e, &mut s);
    assert_eq!(s.cells[line].style, Style::ActiveNumber);
    let text = line + l.left;
    let Style::Issue(Severity::Warning, base) = s.cells[text].style else {
        panic!("lost underline")
    };
    assert_eq!((base.fg, base.bg), (16, 5));
    assert_eq!(s.cells[text + 1].style, s.cells[text].style);
    assert!(matches!(s.cells[text + 2].style, Style::Issue(Severity::Warning, p) if p.bg == 0));
    assert_eq!(s.cells[text + 3].style, Style::Text);

    let mut r = Renderer::default();
    for reply in ["", "P>|MysteryTerm", "_Gi=31;OK"] {
        e.update(Key::Reply(reply.into()));
        r.invalidate();
        let out = r.frame(&e);
        assert!(out.contains("\x1b[0;4;97;44m界"));
        assert!(!out.contains("4:3") && !out.contains(";58:"));
    }
    e.update(Key::Reply("P>|WezTerm 1.0".into()));
    let out = r.frame(&e);
    assert!(out.contains("\x1b[0;4:3;97;44;58:5:3m界"));
    assert!(out.contains("\x1b[0;4:3;58:5:3mx"));
    e.config.theme = "graphite".into();
    assert!(r.frame(&e).contains(";58:2::204:167:0m界"));
    e.issues.attached.clear();
    assert!(!r.frame(&e).contains(";58:"));
}

#[test]
fn a_late_palette_update_repaints_text_and_menus_only_for_terminal_themes() {
    let mut e = editor("line one\nline two");
    e.config.graphics = true;
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.update(Key::Alt('f'));
    let mut r = Renderer::default();
    r.frame(&e);
    let mut update = |e: &mut Editor, response: &str, expect: bool| {
        assert!(!r.frame(e).contains("\x1b_Ga=t"));
        e.update(Key::Reply(response.into()));
        let out = r.frame(e);
        for prefix in ["210", "235", "239"] {
            let tag = format!("\x1b_Ga=t,f=32,q=2,i={prefix}");
            assert_eq!(out.contains(&tag), expect, "{response} {prefix}");
        }
    };
    update(&mut e, "]4;7;#aabbcc\x07", true);
    update(&mut e, "]4;7;rgb:aaaa/bbbb/cccc\x1b\\", false);
    update(&mut e, "]11;#303540\x1b\\", true);
    e.config.theme = "graphite".into();
    // Switching the theme itself creates a fresh set of strips.
    e.update(Key::Reply("]4;7;#121212\x07".into()));
    let mut fixed = Renderer::default();
    fixed.frame(&e);
    e.update(Key::Reply("]4;7;#ddeeff\x07".into()));
    assert!(!fixed.frame(&e).contains("\x1b_Ga=t"));
}

#[test]
fn unsupported_glyph_rows_stay_native_when_aligned_with_the_terminal() {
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
fn missing_glyphs_do_not_expose_an_unrelated_row_during_zoom_or_scroll() {
    let line = "x\u{10fffd}漢字e\u{301}y";
    let mut e = zoomed_editor(&format!("{line}\n").repeat(90));
    let mut renderer = Renderer::default();
    let has_row = |frame: &str, slot: usize| {
        frame.split("\x1b_Ga=p,q=2,C=1,i=210").skip(1).any(|p| {
            p.split("\x1b\\")
                .next()
                .unwrap()
                .contains(&format!(",p={slot},"))
        })
    };
    let hardware = |frame: &str| frame.rfind("\x1b[?25h") > frame.rfind("\x1b[?25l");
    let first = renderer.frame(&e);
    assert!(has_row(first, 2));
    assert!(!hardware(first));
    assert!(first.contains(line));
    assert!(!renderer.frame(&e).contains("a=t,"));

    e.update(Key::Ctrl('0'));
    let aligned = renderer.frame(&e);
    assert!(!has_row(aligned, 2));
    assert!(hardware(aligned));
    e.caps.receive("[?1016;1$y");
    e.update(press(41, 80, Button::WheelDown));
    assert_eq!(e.doc().scroll_px, 9);
    let shifted = renderer.frame(&e);
    assert!(has_row(shifted, 2));
    assert!(has_row(shifted, e.rows + 1));
    assert!(shifted.contains(",p=2,x=0,y=9,"));
    assert!(!renderer.frame(&e).contains("a=t,"));

    // Same row key and dimensions, but the cells now line up. The
    // cached substitution must not displace the native glyph or caret.
    e.update(Key::Ctrl('0'));
    e.doc_mut().cursor = Pos::new(1, 0);
    let back = renderer.frame(&e);
    assert!(back.contains("a=d,d=i,q=2,i=210"));
    assert!(!has_row(back, 2));
    assert!(hardware(back));
    assert!(!e.doc().modified());
    assert_eq!(e.doc().buffer.line(1), line);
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

#[test]
fn large_graphical_windows_keep_their_menus_and_zoomed_document_separate() {
    let mut e = editor(&"a wide WWW text row\n".repeat(100));
    e.config.graphics = true;
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;22;10t");
    e.resize(80, 240);
    assert!(e.graphics());
    e.resize(72, 150);
    assert!(e.graphics());
    e.update(Key::Ctrl('='));
    let mut r = Renderer::default();
    assert!(r.frame(&e).contains("i=210"));
    e.update(Key::Alt('w'));
    let frame = r.frame(&e);
    assert!(frame.contains("i=239") && frame.contains("z=2\x1b\\"));
    // Hiding the text caret may update that one row. The dropdown must
    // never be part of the zoomed, cached text below it.
    assert!(frame.matches("\x1b_Ga=t,f=32,q=2,i=210").count() <= 1);
    e.update(Key::Esc);
    assert!(!r.frame(&e).contains("a=t,"));
    e.resize(240, 512);
    assert!(!e.graphics(), "unbounded graphical surface");
}

fn zoomed_editor(text: &str) -> Editor {
    let mut e = editor(text);
    e.config.graphics = true;
    e.config.horizontal_bar = true;
    e.config.vertical_bar = true;
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;18;9t");
    for _ in 0..7 {
        e.update(Key::Ctrl('='));
    }
    assert_eq!(e.strip_metrics(), Some((9, 18, 18, 36)));
    e
}

fn press(x: usize, y: usize, button: Button) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed: true,
        drag: false,
        clicks: 1,
        mods: Mods::default(),
    })
}

#[test]
fn zoom_keeps_full_height_explorer_and_scrollbar_hit_targets() {
    use cmedit_rs::browser::{Entry, Target};
    let mut e = zoomed_editor(&("x".repeat(160) + "\n").repeat(80));
    e.config.numbers = true;
    e.listed(
        Target::Explorer,
        "/files".into(),
        (0..30)
            .map(|i| Entry {
                bytes: 0,
                path: format!("/files/item{i:02}").into(),
                dir: false,
            })
            .collect(),
        true,
    );
    e.explorer.focused = false;
    let l = e.layout();
    let last = l.terminal_top - 2;
    assert!(last > l.top + l.view.height);
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert!(s.target(last, 4).is_some());
    assert_eq!(s.cells[(last + 1) * l.cols - 1].ch, '│');
    let mut r = Renderer::default();
    let frame = r.frame(&e);
    // The line-number gutter follows zoomed document rows, the adjacent
    // explorer keeps terminal-sized rows all the way down the window.
    assert!(frame.contains(&format!(",s={},v=36,", 9 * l.gutter)));
    assert!(frame.contains(&format!(",s={},v=18,", 9 * l.sidebar)));
    e.update(press(l.cols - 1, last, Button::Left));
    assert_eq!(e.doc().top.line, e.doc().buffer.lines() - l.view.height);
    e.update(press(l.cols - 2, last + 1, Button::Left));
    assert_eq!(e.doc().left, 160 - l.view.width);
    e.update(press(4, last, Button::Right));
    assert!(e.menu.is_some());
    let tree = e.explorer.panel.as_ref().unwrap();
    assert_eq!(tree.selected, last - l.top - 1);
}

#[test]
fn graphical_scrollbars_use_one_resident_track_per_axis_and_follow_fractional_scroll() {
    let line = "x".repeat(128);
    let mut e = zoomed_editor(&format!("{line}\n").repeat(40));
    // Leave an even number of physical text columns at 2x zoom. An
    // unused half-column would have the same dimensions as the track.
    e.config.numbers = false;
    e.resize(18, 73);
    let mut r = Renderer::default();
    let l = e.layout();
    let w = 9 * (l.cols - l.left - 1);
    let h = 18 * (l.terminal_top - l.top - 1);
    let vertical = format!(",s=9,v={h},");
    let horizontal = format!(",s={w},v=18,");
    let frame = r.frame(&e);
    assert_eq!(frame.matches(&vertical).count(), 1);
    assert_eq!(frame.matches(&horizontal).count(), 1);
    assert!(!r.frame(&e).contains(&vertical));
    e.update(press(l.left + 1, l.top + 1, Button::WheelDown));
    assert_eq!(e.doc().top.line, 0);
    assert_eq!(e.doc().scroll_px, 18);
    let frame = r.frame(&e);
    assert_eq!(frame.matches(&vertical).count(), 1);
    assert!(!frame.contains(&horizontal));
    e.update(press(l.left + 1, l.top + 1, Button::WheelUp));
    assert!(
        !r.frame(&e).contains(&vertical),
        "the old position should reuse the previous raster"
    );
    e.config.vertical_bar = false;
    e.config.horizontal_bar = false;
    let mut screen = Screen::default();
    draw(&e, &mut screen);
    assert!(
        !screen
            .cells
            .iter()
            .any(|c| c.style == cmedit_rs::render::Style::Scroll)
    );
    let frame = r.frame(&e);
    assert!(!frame.contains(&vertical));
}

#[test]
fn a_dragging_reader_scrollbar_preserves_its_selection_and_stops_on_release() {
    use cmedit_rs::{
        document::Document,
        formats::{Kind, Reader, Section},
    };
    let mut e = editor("");
    let text = (0..220).map(|n| format!("line {n}\n")).collect::<String>();
    let book = Reader::new(Kind::Rtf, vec![Section::text("page", &text)]);
    e.loaded(Document::reader(book));
    e.doc_mut().select(Pos::new(0, 0), Pos::new(0, 4));
    let before = e.doc().selection();
    let l = e.layout();
    let x = l.cols - 1;
    let drag = |y, pressed| {
        Key::Mouse(Mouse {
            x: 1,
            y,
            pressed,
            drag: pressed,
            button: Button::Left,
            mods: Default::default(),
            clicks: 1,
        })
    };
    e.update(press(x, l.top, Button::Left));
    e.update(drag(l.rows - 1, true));
    assert_eq!(e.doc().top.line, 220 - l.view.height);
    assert_eq!(e.doc().selection(), before);
    e.update(drag(0, true));
    assert_eq!(e.doc().top.line, 0);
    assert!(e.menu.is_none());
    e.update(drag(0, false));
    e.update(drag(l.rows - 1, true));
    assert_eq!(e.doc().top.line, 0);
    assert_eq!(e.doc().selection(), before);
    assert!(!e.doc().modified());
}

#[test]
fn workspace_results_have_an_independent_track_below_the_fields() {
    use cmedit_rs::{
        render::Style,
        search_panel::{ResultFile, Version},
    };
    let mut e = editor(&"ignored\n".repeat(500));
    e.update(Key::Function(4, Default::default()));
    for i in 0..60 {
        e.panel.add(ResultFile {
            path: format!("item{i:02}").into(),
            version: Version::Open(1, 1),
            count: 1,
            hits: vec![],
            collapsed: true,
        });
    }
    let h = e.panel.height(e.rows);
    let y = e.panel.header() + 1;
    let x = e.cols - 1;
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert_eq!(s.cells[y * e.cols + x].ch, '█');
    assert_eq!(s.cells[(y + h - 1) * e.cols + x].style, Style::Scroll);
    e.update(press(x, y + h - 1, Button::Left));
    assert_eq!(e.panel.top, 60 - h);
    assert_eq!(e.doc().top.line, 0);
    assert!(e.panel.selected.is_none());
    draw(&e, &mut s);
    assert_eq!(s.cells[(y + h - 1) * e.cols + x].ch, '█');
    e.update(press(x, y, Button::Left));
    assert_eq!(e.panel.top, 0);
}

#[test]
fn zoomed_completion_appears_below_its_prefix_and_takes_clicks_there() {
    let mut e = zoomed_editor("apple apricot\n    ap");
    e.doc_mut().cursor = Pos::new(1, 6);
    e.update(Key::Ctrl(' '));
    let cp = e.completion.as_ref().unwrap();
    let selected = cp.words[1].clone();
    let mut s = Screen::default();
    draw(&e, &mut s);
    let l = e.layout();
    let (x, y) = (l.left + 4 * 2, l.top + 2 * 2);
    assert_eq!(s.cells[y * s.cols + x + 1].ch, 'a');
    e.update(press(x + 1, y + 1, Button::Left));
    assert_eq!(e.doc().buffer.line(1), format!("    {selected}"));
    assert!(e.completion.is_none());
}

#[test]
fn fractional_scroll_draws_and_hits_the_last_partial_row_above_the_bar() {
    let mut e = zoomed_editor(&"one more row\n".repeat(50));
    e.update(Key::Ctrl('0'));
    e.caps.receive("[?1016;1$y");
    let mut renderer = Renderer::default();
    renderer.frame(&e);
    let l = e.layout();
    e.update(press(41, 80, Button::WheelDown));
    assert_eq!(e.doc().scroll_px, 9);
    let frame = renderer.frame(&e);
    assert!(frame.contains(&format!(
        ",p={},x=0,y=0,w={},h=9,X=0,Y=9,z=0",
        e.rows + 1,
        l.view.width * 9
    )));
    // This position is on the last fragment of the next logical line.
    // That logical row has the same index as the physical horizontal bar.
    e.update(press(
        (l.left + 2) * 9 + 3,
        (l.terminal_top - 1) * 18 - 3,
        Button::Left,
    ));
    assert_eq!(e.doc().cursor, Pos::new(l.view.height, 2));
    assert_eq!(e.doc().scroll_px, 0);
    assert_eq!(e.doc().top.line, 1);
}

#[test]
fn text_context_menu_stays_under_the_pointer_after_zoom() {
    let mut e = zoomed_editor(&"one more row\n".repeat(50));
    e.resize(48, 120);
    e.caps.receive("[?1016;1$y");
    let (col, row) = (e.layout().left + 8, e.layout().top + 8);
    let click = press(col * 9 + 1, row * 18 + 1, Button::Right);
    e.update(click.clone());
    assert_eq!(e.doc().cursor, Pos::new(4, 4));
    let [Effect::PasteMenu(target)] = e.update(click)[..] else {
        panic!("right-click on caret should check the clipboard")
    };
    e.paste_menu_ready(target, true);
    let rect = e.menu.as_ref().unwrap().rect(e.rows, e.cols).0;
    assert_eq!((rect.x, rect.y), (col, row));
}

#[test]
fn right_click_in_a_selected_link_is_a_text_action() {
    let mut e = editor("see https://example.org end");
    let l = e.layout();
    let (a, b) = (Pos::new(0, 4), Pos::new(0, 23));
    e.doc_mut().select(a, b);
    let click = press(l.left + 12, l.top, Button::Right);
    assert!(e.update(click.clone()).is_empty());
    assert_eq!(e.doc().selection(), Some((a, b)));
    let labels: Vec<_> = e
        .menu
        .as_ref()
        .unwrap()
        .items
        .iter()
        .map(|i| i.label.as_str())
        .collect();
    assert_eq!(labels, ["Cut", "Copy", "Paste"]);
    e.update(Key::Esc);
    e.doc_mut().readonly = true;
    assert!(e.update(click.clone()).is_empty());
    let menu = e.menu.as_ref().unwrap();
    assert_eq!(menu.items.len(), 1);
    assert_eq!(menu.items[0].label, "Copy");
    assert_eq!(e.update(Key::Enter), [Effect::Copy]);
    assert_eq!(e.clipboard, "https://example.org");
    e.update(Key::Esc);
    assert_eq!(
        e.update(click),
        [Effect::OpenLink("https://example.org".into())]
    );
}

#[test]
fn caret_menu_rechecks_empty_clipboard_focus_and_selection() {
    let mut e = editor("word");
    let click = press(e.layout().left + 12, e.layout().top, Button::Right);
    assert!(e.update(click.clone()).is_empty());
    assert_eq!(e.doc().cursor, Pos::new(0, 4));
    let [Effect::PasteMenu(target)] = e.update(click.clone())[..] else {
        panic!()
    };
    assert!(e.menu.is_none());
    e.paste_menu_ready(target, false);
    assert!(e.menu.is_none());
    assert_eq!(e.status, "Clipboard is empty");
    e.update(Key::Focus(false));
    e.paste_menu_ready(target, true);
    assert!(e.menu.is_none());
    e.update(Key::Focus(true));
    e.update(Key::Ctrl('a'));
    e.paste_menu_ready(target, true);
    assert!(e.menu.is_none());
    e.update(Key::Esc);
    e.doc_mut().readonly = true;
    assert!(e.update(click.clone()).is_empty());
    assert!(e.menu.is_none());
    e.doc_mut().readonly = false;
    e.paste_menu_ready(target, true);
    let items = &e.menu.as_ref().unwrap().items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "Paste");
    assert_eq!(e.update(Key::Enter), [Effect::Paste]);
    e.update(Key::Char('z'));
    e.paste_menu_ready(target, true);
    assert!(e.menu.is_none());
}

#[test]
fn shift_f10_tracks_the_actual_wrapped_caret_under_zoom() {
    let mut e = zoomed_editor(&format!("{}\nhello", "word ".repeat(11)));
    e.config.wrap = true;
    e.doc_mut().select(Pos::ZERO, Pos::new(1, 2));
    let l = e.layout();
    assert_eq!(e.doc().row_at(e.doc().buffer.eol(0), l.view).segment, 1);
    e.update(Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    let m = e.menu.as_ref().unwrap();
    assert_eq!(m.bar, None);
    assert_eq!((m.x, m.y), (l.left + 4, l.top + 4));
    e.update(Key::Esc);
    e.update(Key::Esc);
    e.update(Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    assert_eq!(e.menu.as_ref().unwrap().bar, Some(0));
}
