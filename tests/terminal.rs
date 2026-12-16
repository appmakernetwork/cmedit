use cmedit_rs::{
    config::Config,
    editor::{Editor, Effect},
    input::{Button, Key, Mods, Mouse, Nav},
    menu,
    render::{self, Screen},
    terminal::{Action, MAX_TABS, Request},
};

const TOGGLE: Key = Key::Ctrl('`');
const NEW: Key = Key::CtrlShift('`');
fn editor() -> Editor {
    let mut e = Editor::new(30, 100, Config::default());
    assert_eq!(e.menu_count(), 6);
    assert_eq!(e.update(TOGGLE), vec![Effect::Terminal(Request::Spawn(1))]);
    assert_eq!(e.menu_count(), 7);
    e
}
fn action(e: &mut Editor, a: Action) -> Vec<Effect> {
    let effects = e.action(menu::Action::Terminal(a));
    if let [Effect::Terminal(Request::CheckClose(id))] = effects.as_slice() {
        return e.terminal_close_checked(*id, false);
    }
    effects
}
fn mouse(x: usize, y: usize, pressed: bool, drag: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button: Button::Left,
        pressed,
        drag,
        mods: Mods::default(),
        clicks: 1,
    })
}
#[test]
fn panel_keeps_keys_and_geometry_separate() {
    let mut e = editor();
    let top = e.layout().terminal_top;
    let doc = e.layout().view;
    assert_eq!(top, 20);
    assert_eq!(doc.height + 2, top);
    let t = e.terminal.tab_mut().unwrap();
    assert_eq!((t.vt.rows(), t.vt.cols()), (7, 99));
    t.feed(b"\x1b[?2004h\x1b[?1004h");
    for (key, expected) in [
        (Key::Ctrl('q'), "\x11"),
        (Key::Paste("x\x1by".into()), "\x1b[200~xy\x1b[201~"),
        (Key::Focus(false), "\x1b[O"),
        (TOGGLE, "\x1b[O"),
    ] {
        assert_eq!(
            e.update(key),
            vec![Effect::Terminal(Request::Write(1, expected.into()))]
        )
    }
    e.update(Key::Char('a'));
    assert_eq!(e.doc().buffer.line(0), "a");
    e.update(TOGGLE);
    e.update(mouse(35, top, true, false));
    e.update(mouse(35, top - 4, true, true));
    e.update(mouse(35, top - 4, false, false));
    assert_eq!(e.layout().terminal_top, top - 4);
    assert_eq!(e.terminal.tab().unwrap().vt.rows(), 11);
    action(&mut e, Action::Maximize);
    assert_eq!(e.layout().terminal_top, 4);
    e.resize(6, 18);
    assert_eq!(e.layout().view.height, 2);
    assert!(!e.terminal.focused);
    e.resize(32, 80);
    assert_eq!(e.terminal.tab().unwrap().vt.cols(), 79);
    action(&mut e, Action::Hide);
    assert_eq!(e.layout().view.height, 28);
    assert!(e.terminal.tab().is_some())
}
#[test]
fn terminal_scrollback_selection_and_search() {
    let mut e = editor();
    let t = e.terminal.tab_mut().unwrap();
    for n in 0..25 {
        t.feed(format!("line-{n}\r\n").as_bytes());
    }
    e.update(Key::Nav(
        Nav::Home,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    let t = e.terminal.tab_mut().unwrap();
    let top = t.top();
    assert_eq!(t.vt.line(top).unwrap().0, "line-0");
    t.feed(b"later\r\n");
    assert_eq!(t.top(), top);
    let y = e.layout().terminal_top + 1;
    e.update(mouse(0, y, true, false));
    e.update(mouse(5, y, true, true));
    e.update(mouse(5, y, false, false));
    assert_eq!(e.update(Key::Ctrl('c')), vec![Effect::Copy]);
    assert_eq!(e.clipboard, "line-0");
    assert_eq!(
        e.update(Key::Ctrl('c')),
        vec![Effect::Terminal(Request::Write(1, vec![3]))]
    );
    action(&mut e, Action::Find);
    e.update(Key::Paste("line-12".into()));
    e.update(Key::Enter);
    let t = e.terminal.tab().unwrap();
    assert_eq!(t.selected().as_deref(), Some("line-12"));
    action(&mut e, Action::OpenSelection);
    assert_eq!(e.doc().buffer.line(0), "line-12");
    assert!(!e.terminal.focused);
    action(&mut e, Action::Clear);
    assert_eq!(e.terminal.tab().unwrap().vt.history_len(), 0)
}
#[test]
fn tabs_are_bounded_and_close_does_not_reuse_ids() {
    let mut e = editor();
    for i in 1..MAX_TABS {
        assert_eq!(
            e.update(NEW),
            vec![Effect::Terminal(Request::Spawn(1 + i as u64))]
        )
    }
    assert!(e.update(NEW).is_empty());
    assert_eq!(e.terminal.tabs.len(), MAX_TABS);
    action(&mut e, Action::Select(0));
    e.terminal.tab_mut().unwrap().exit = Some(42);
    assert_eq!(
        e.update(Key::Enter),
        vec![
            Effect::Terminal(Request::Close(1)),
            Effect::Terminal(Request::Spawn(MAX_TABS as u64 + 1))
        ]
    );
    for _ in 0..MAX_TABS {
        action(&mut e, Action::Close);
    }
    assert!(!e.terminal.focused && !e.terminal.visible);
    assert_eq!(e.menu_count(), 6);
}
#[test]
fn terminal_display_is_clipped_and_escapes_never_escape() {
    let mut e = editor();
    e.terminal
        .tab_mut()
        .unwrap()
        .feed("\x1b]52;c;unsafe\x07\x1b[31m你e\u{301}\x1b[0m".as_bytes());
    let mut s = Screen::default();
    render::draw(&e, &mut s);
    assert_eq!(s.cursor, Some((21, 3)));
    let mut out = String::new();
    s.emit(None, &mut out);
    assert!(!out.contains("unsafe"));
    assert!(out.contains("你e\u{301}"));
    for rows in 1..20 {
        for cols in 1..26 {
            e.resize(rows, cols);
            render::draw(&e, &mut s);
        }
    }
}
#[test]
fn shell_settings_preserve_path_case_and_obey_limits() {
    let mut cfg = Config::default();
    assert!(cfg.apply("terminal-shell = /Users/Ben/Shell\nterminal-scrollback=100\nterminal-height=0.45\nterminal-notify-after=0").is_empty());
    assert_eq!(cfg.terminal_shell, "/Users/Ben/Shell");
    assert_eq!(cfg.terminal_height, 45);
    assert_eq!(cfg.terminal_scrollback, 100);
    assert_eq!(cfg.terminal_notify_after, 0);
    assert_eq!(cfg.apply("terminal-height=9%\nterminal-height=NaN\nterminal-scrollback=100001\nterminal-notify-after=-1").len(),4);
}

#[test]
fn child_pixel_drag_uses_the_grid_origin_and_ends_outside_the_grid() {
    let mut e = editor();
    let mut r = render::Renderer::default();
    for reply in ["[6;16;8t", "[?1016;2$y"] {
        e.update(Key::Reply(reply.into()));
    }
    let y = e.layout().terminal_top + 1;
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1002;1006;1016h");
    assert!(r.frame(&e).contains("\x1b[?1016h\x1b[?1016$p"));
    let sent = |wire: &str| vec![Effect::Terminal(Request::Write(1, wire.into()))];
    // A cell report already in flight uses the centre of its cell.
    assert_eq!(e.update(mouse(4, y, true, false)), sent("\x1b[<0;37;9M"));
    assert_eq!(e.update(mouse(4, y, false, false)), sent("\x1b[<0;37;9m"));
    // Before the fence, an impossible cell coordinate is already a pixel.
    assert_eq!(
        e.update(mouse(100, 16 * y + 39, true, false)),
        sent("\x1b[<0;101;40M")
    );
    e.update(Key::Reply("[?1016;1$y".into()));
    assert_eq!(e.update(mouse(2, 1, true, true)), sent("\x1b[<32;3;1M"));
    assert_eq!(
        e.update(mouse(900, 1000, false, false)),
        sent("\x1b[<0;792;112m")
    );
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1016l");
    assert!(r.frame(&e).contains("\x1b[?1016l\x1b[?1006h\x1b[?1016$p"));
}

#[test]
fn child_hints_follow_pointer_and_keyboard_focus_independently() {
    let mut e = editor();
    let mut r = render::Renderer::default();
    let y = e.layout().terminal_top + 1;
    e.terminal
        .tab_mut()
        .unwrap()
        .feed(b"\x1b]12;#ff0000\x07\x1b]22;crosshair\x07");
    let out = r.frame(&e);
    assert!(out.contains("]12;rgb:ff/00/00") && !out.contains("crosshair"));
    e.update(mouse(12, y, false, true));
    assert!(r.frame(&e).contains("]22;crosshair"));
    e.update(TOGGLE);
    assert!(r.frame(&e).contains("]12;rgb:e8/e8/e8"));
    e.update(mouse(12, y - 1, false, true));
    assert!(r.frame(&e).contains("]22;default"));
    e.config.theme = "midnight".into();
    assert!(r.frame(&e).contains("]12;rgb:7a/a2/f7"));
    assert!(!r.frame(&e).contains("]12;"));
}

#[test]
fn child_images_are_namespaced_cached_clipped_and_unplaced() {
    let mut e = editor();
    for s in ["[6;16;8t", "_Gi=31;OK"] {
        e.update(Key::Reply(s.into()));
    }
    let mut r = render::Renderer::default();
    let bytes = b"\x1b_Ga=T,i=31,s=1,v=1,c=70,r=12,C=1,z=-3;/wAA/w==\x1b\\";
    e.terminal.tab_mut().unwrap().feed(bytes);
    let out = r.frame(&e);
    assert!(out.contains("a=t,f=32,q=2,i=2800000000,s=1,v=1,m=0;/wAA/w=="));
    assert!(out.contains("a=p,q=2,C=1,i=2800000000,p=1,x=0,y=0,w=1,h=1,z=-3,c=70,r=7"));
    assert!(!out.contains("i=31,"));
    assert!(!r.frame(&e).contains("\x1b_G"));
    e.update(Key::Function(10, Mods::default()));
    let out = r.frame(&e);
    assert!(out.contains("a=d,d=i,q=2,i=2800000000,p=1") && out.contains('▀'));
    e.update(Key::Esc);
    let out = r.frame(&e);
    assert!(out.contains("a=p,q=2,C=1,i=2800000000") && !out.contains("a=t,"));
    e.update(NEW);
    e.terminal.tab_mut().unwrap().feed(bytes);
    let out = r.frame(&e);
    assert!(out.contains("a=t,f=32,q=2,i=2800000001") && out.contains("d=i,q=2,i=2800000000"));
    e.terminal.tab_mut().unwrap().feed(b"\x1bc");
    e.terminal.tab_mut().unwrap().feed(bytes);
    let out = r.frame(&e);
    assert!(out.contains("d=I,q=2,i=2800000001") && out.contains("a=t,f=32,q=2,i=2800000002"));
    action(&mut e, Action::Close);
    let out = r.frame(&e);
    assert!(out.contains("d=I,q=2,i=2800000002") && !out.contains("a=t,"));
    assert!(!r.teardown().is_empty());
    e.terminal.tab_mut().unwrap().feed(b"\x1b_Ga=d,d=A\x1b\\");
    assert!(r.frame(&e).contains("d=I,q=2,i=2800000000"));
    assert!(r.teardown().is_empty());
}

#[test]
fn sixel_overlay_compares_its_underlay_and_damages_only_the_old_rectangle() {
    let mut e = editor();
    for s in ["[6;16;8t", "[?62;4;22c"] {
        e.update(Key::Reply(s.into()));
    }
    let mut r = render::Renderer::default();
    e.terminal
        .tab_mut()
        .unwrap()
        .feed(b"abc\x1b[H\x1b_Ga=T,i=7,s=1,v=1,c=3,r=1,C=1;/wAA/w==\x1b\\");
    let out = r.frame(&e);
    assert!(out.contains("\x1bP0;1;0q\"1;1;24;16") && !out.contains("\x1b_G"));
    assert!(!r.frame(&e).contains("\x1bP"));
    e.terminal.tab_mut().unwrap().feed(b"\x1b[2;1Htext outside");
    assert!(!r.frame(&e).contains("\x1bP"));
    e.terminal.tab_mut().unwrap().feed(b"\x1b[Hxyz");
    assert!(r.frame(&e).contains("\x1bP"));
    e.terminal.tab_mut().unwrap().feed(b"\x1b_Ga=d,d=A\x1b\\");
    let out = r.frame(&e);
    assert!(out.contains("xyz") && !out.contains("\x1b[2J") && !out.contains("\x1bP"));
    assert!(!r.frame(&e).contains("xyz"));
}

#[test]
fn silent_and_native_displays_do_not_advertise_child_graphics() {
    for native in [false, true] {
        let mut e = editor();
        if native {
            e.caps = cmedit_rs::caps::Caps::window((8, 16));
        }
        e.resize(30, 100);
        let t = e.terminal.tab_mut().unwrap();
        let events = t.feed(b"\x1b[c\x1b_Ga=T,s=1,v=1,i=5;/wAA/w==\x1b\\\x1bPq~\x1b\\");
        assert_eq!(
            events,
            [cmedit_rs::vt::Event::Reply(b"\x1b[?62;22c".to_vec())]
        );
        assert!(t.vt.pictures(0).is_empty());
    }
}

#[test]
fn custom_toggle_menu_header_and_keyboard_protocol_agree() {
    let mut cfg = Config::default();
    cfg.set("terminal-key", "shift+F5").unwrap();
    let mut e = Editor::new(30, 100, cfg);
    let toggle = e.config.terminal_key.key();
    assert!(
        e.menu_items(0)
            .iter()
            .any(|i| i.hint == "Shift+F5" && i.action == menu::Action::Terminal(Action::Open))
    );
    assert_eq!(
        e.update(toggle.clone()),
        vec![Effect::Terminal(Request::Spawn(1))]
    );
    assert!(e.menu_items(6).iter().any(|i| i.hint == "Shift+F5"));
    assert!(e.menu_items(3).iter().any(|i| i.hint == "Shift+F5"));
    assert!(action(&mut e, Action::Open).is_empty());
    assert!(e.terminal.focused && e.terminal.tabs.len() == 1);
    assert_eq!(
        e.update(Key::Ctrl(' ')),
        [Effect::Terminal(Request::Write(1, vec![0]))]
    );
    e.update(toggle);
    let header = e.terminal.header(e.cols, e.config.terminal_key);
    let (x, label, _) = header
        .iter()
        .find(|(_, _, a)| *a == Action::Toggle)
        .unwrap();
    assert!(label.contains("S+F5 Terminal"));
    e.update(mouse(*x, e.layout().terminal_top, true, false));
    assert!(e.terminal.focused);
    e.config.set("terminal-key", "ctrl+`").unwrap();
    e.update(Key::Ctrl(' '));
    assert!(!e.terminal.focused);
    e.update(TOGGLE);
    e.update(Key::Reply("[?1u".into()));
    assert_eq!(
        e.update(Key::Ctrl(' ')),
        [Effect::Terminal(Request::Write(1, vec![0]))]
    );
    assert!(e.terminal.focused);
    e.update(TOGGLE);
    e.config.set("terminal-key", "ctrl+n").unwrap();
    e.action(menu::Action::Key(Key::Ctrl('n')));
    assert_eq!(e.docs.len(), 2);
    assert!(!e.terminal.focused);
    e.update(Key::Ctrl('n'));
    assert!(e.terminal.focused);
}

#[test]
fn report_focus_once_across_tab_switches_popups_and_clicks() {
    let mut e = editor();
    let report = |id, on| {
        Effect::Terminal(Request::Write(
            id,
            if on { b"\x1b[I" } else { b"\x1b[O" }.to_vec(),
        ))
    };
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1004h");
    assert_eq!(
        e.update(Key::Function(10, Mods::default())),
        [report(1, false)]
    );
    assert!(e.update(Key::Focus(true)).is_empty());
    assert_eq!(e.update(Key::Esc), [report(1, true)]);
    assert_eq!(
        e.update(NEW),
        [Effect::Terminal(Request::Spawn(2)), report(1, false)]
    );
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1004h");
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    assert_eq!(
        e.update(Key::Nav(Nav::PageUp, ctrl)),
        [report(2, false), report(1, true)]
    );
    assert!(action(&mut e, Action::Select(0)).is_empty());
    assert_eq!(e.update(mouse(4, 2, true, false)), [report(1, false)]);
    e.update(mouse(4, 2, false, false));
    let row = e.layout().terminal_top + 1;
    assert_eq!(e.update(mouse(5, row, true, false)), [report(1, true)]);
}

#[test]
fn shell_keeps_its_keys_while_the_document_is_busy() {
    for loading in [true, false] {
        let mut e = editor();
        let row = e.layout().terminal_top + 1;
        e.terminal.tab_mut().unwrap().feed(b"live prompt");
        e.loading = loading.then(|| ("reader.pdf".into(), 0));
        e.picture_busy = !loading;
        let mut screen = Screen::default();
        render::draw(&e, &mut screen);
        assert_eq!(
            screen.cells[row * 100..row * 100 + 11]
                .iter()
                .map(|c| c.ch)
                .collect::<String>(),
            "live prompt"
        );
        for (key, b) in [(Key::Char('a'), b'a'), (Key::Ctrl('c'), 3), (Key::Esc, 27)] {
            assert_eq!(
                e.update(key),
                [Effect::Terminal(Request::Write(1, vec![b]))]
            );
        }
        for key in [
            Key::Function(10, Mods::default()),
            Key::Function(
                9,
                Mods {
                    shift: true,
                    ..Default::default()
                },
            ),
            NEW,
            mouse(98, row - 1, true, false),
        ] {
            assert!(e.update(key).is_empty());
            assert!(e.menu.is_none() && e.dialog.is_none() && !e.doc().is_activity());
            assert_eq!(e.terminal.tabs.len(), 1);
        }
        e.update(TOGGLE);
        e.update(Key::Char('x'));
        assert_eq!(e.doc().buffer.line(0), "");
        e.update(mouse(2, row, true, false));
        assert!(e.terminal.focused);
        e.update(TOGGLE);
        assert!(matches!(&e.update(Key::Esc)[..],[Effect::CancelLoad] if loading) || !loading);
        if !loading {
            assert!(matches!(&e.update(Key::Esc)[..], [Effect::CancelPicture]));
        }
    }
}

#[test]
fn saving_other_preferences_preserves_custom_values_and_cancel_restores_panel_height() {
    use cmedit_rs::settings::{ROWS, rewrite};
    let mut cfg = Config::default();
    let text = "terminal-key = F4 # mine\nterminal-shell = /opt/TestShell\nterminal-scrollback = 7601\nterminal-height = 37%\nterminal-notify-after = 47\n";
    assert!(cfg.apply(text).is_empty());
    let mut e = Editor::new(40, 110, cfg.clone());
    let toggle = cfg.terminal_key.key();
    e.update(toggle.clone());
    e.update(toggle);
    e.terminal.height = Some(16);
    e.resize(40, 110);
    e.update(Key::Ctrl(','));
    let index = |key| ROWS.iter().position(|r| r.key == key).unwrap();
    for key in [
        "terminal-key",
        "terminal-shell",
        "terminal-scrollback",
        "terminal-height",
        "terminal-notify-after",
    ] {
        e.settings.as_mut().unwrap().selected = index(key);
        e.update(Key::Nav(
            Nav::Down,
            Mods {
                alt: true,
                ..Default::default()
            },
        ));
        e.update(Key::Enter);
        assert_eq!(e.config, cfg);
    }
    e.settings.as_mut().unwrap().selected = index("terminal-height");
    e.update(Key::Nav(Nav::Right, Mods::default()));
    assert_eq!(e.config.terminal_height, 50);
    assert_eq!(e.terminal.height, None);
    assert_eq!(e.terminal.tab().unwrap().vt.rows(), 18);
    e.update(Key::Esc);
    assert_eq!(e.terminal.height, Some(16));
    assert_eq!(e.terminal.tab().unwrap().vt.rows(), 15);
    assert_eq!(e.config, cfg);
    let s = rewrite(text, &cfg);
    let mut again = Config::default();
    assert!(again.apply(&s).is_empty());
    assert_eq!(again, cfg);
    assert!(s.contains("terminal-key = f4 # mine\n"));
}
