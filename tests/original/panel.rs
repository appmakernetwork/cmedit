//! TermPanelSpec. Drive by key and observe typed effects. Never execute
//! a shell command or forward simulated terminal bytes to the user.
use super::{
    Checks,
    editor::{editor, keys, lines, screen},
};
use crate::{
    editor::{Editor, Effect},
    input::{Button, Key, Mods, Mouse, Nav},
    menu,
    terminal::{Action, Drag, Request, Tab},
    vt::Event,
    width,
};
pub(crate) const TOGGLE: Key = Key::Ctrl('`');
pub(crate) const NEW: Key = Key::CtrlShift('`');
pub(crate) const NONE: Mods = Mods {
    shift: false,
    alt: false,
    ctrl: false,
};
pub(crate) const SHIFT: Mods = Mods {
    shift: true,
    ..NONE
};
pub(crate) const CTRL: Mods = Mods { ctrl: true, ..NONE };
pub(crate) fn tab(e: &Editor) -> &Tab {
    e.terminal.tab().unwrap()
}
pub(crate) fn active(e: &mut Editor) -> &mut Tab {
    e.terminal.tab_mut().unwrap()
}
pub(crate) fn action(e: &mut Editor, a: Action) -> Vec<Effect> {
    let fx = e.action(menu::Action::Terminal(a));
    if let [Effect::Terminal(Request::CheckClose(id))] = fx.as_slice() {
        return e.terminal_close_checked(*id, false);
    }
    fx
}
pub(crate) fn opened(mut e: Editor, bytes: &[u8]) -> Editor {
    e.update(TOGGLE);
    if let Some(t) = e.terminal.tab_mut() {
        t.cwd = "/tmp".into();
        t.shell = "sh".into();
        t.feed(bytes);
    }
    e
}
pub(crate) fn shell() -> Editor {
    opened(editor(""), b"hello world\r\n$ ")
}
pub(crate) fn writes(fx: Vec<Effect>) -> Vec<Vec<u8>> {
    fx.into_iter()
        .filter_map(|f| {
            if let Effect::Terminal(Request::Write(_, bytes)) = f {
                Some(bytes)
            } else {
                None
            }
        })
        .collect()
}
fn height(e: &Editor) -> usize {
    e.rows - 2 - e.layout().terminal_top
}
fn grid(e: &Editor) -> (usize, usize) {
    (tab(e).vt.rows(), tab(e).vt.cols())
}
pub(crate) fn send(e: &mut Editor, key: Key) -> Vec<Vec<u8>> {
    writes(e.update(key))
}
fn layout(t: &mut Checks) {
    let base = editor("");
    let mut s = shell();
    let h = height(&s);
    let a = base.layout();
    let b = s.layout();
    let avail = base.rows - 2 - a.top;
    t.eq(6461, height(&base), 0);
    t.ok(
        6462,
        h > 0
            && b.terminal_top + h == base.rows - 2
            && b.top + b.view.height + usize::from(b.hbar) == b.terminal_top,
    );
    t.eq(6463, a.view.height - b.view.height, h);
    t.eq(
        6464,
        grid(&s),
        (
            h - 1,
            b.cols - usize::from(b.vbar) - tab(&s).blocks.gutter(),
        ),
    );
    t.eq(6465, h, (0.3 * avail as f64).round() as usize);
    action(&mut s, Action::Maximize);
    t.eq(6466, height(&s), avail - 3);
    action(&mut s, Action::Maximize);
    t.eq(6467, height(&s), h);
    let small = opened(Editor::new(10, 40, Default::default()), b"$ ");
    t.ok(
        6468,
        height(&small) >= 3 && small.layout().terminal_top - small.layout().top >= 3,
    );
    let tiny = opened(Editor::new(8, 40, Default::default()), b"$ ");
    t.ok(6469, height(&tiny) == 0 && !tiny.terminal.focused);
    let mut unsupported = editor("");
    unsupported.terminal.unsupported = true;
    let fx = unsupported.update(TOGGLE);
    t.ok(6470, fx.is_empty() && unsupported.status == "The terminal panel needs a pseudo-terminal, which this platform does not have yet" && height(&unsupported)==0);
    t.ok(
        6621,
        unsupported.menu_count() == 7
            && !unsupported
                .menu_items(0)
                .iter()
                .any(|item| item.action == menu::Action::Terminal(Action::Open)),
    );
    let mut f = editor("");
    let spawn = f.update(TOGGLE);
    t.ok(
        6471,
        matches!(spawn.as_slice(),[Effect::Terminal(Request::Spawn(id))] if *id==tab(&f).id)
            && grid(&f) == grid(&s),
    );
    t.ok(6472, s.terminal.focused);
    s.update(TOGGLE);
    t.ok(6473, !s.terminal.focused && s.terminal.visible);
    let spawn = s.update(TOGGLE);
    t.ok(
        6474,
        s.terminal.focused
            && s.terminal.tabs.len() == 1
            && spawn
                .iter()
                .all(|x| !matches!(x, Effect::Terminal(Request::Spawn(_)))),
    );
    s.update(Key::Ctrl(' '));
    let back = !s.terminal.focused;
    s.update(Key::Ctrl(' '));
    t.ok(6475, back && s.terminal.focused);
    t.ok(
        6476,
        !base
            .config
            .terminal_key
            .matches(&Key::Ctrl(' '), false, false),
    );
    t.ok(
        6477,
        !s.config.terminal_key.matches(&Key::Ctrl(' '), true, true),
    );
    action(&mut s, Action::Hide);
    t.ok(
        6478,
        !s.terminal.focused && height(&s) == 0 && s.terminal.tabs.len() == 1,
    );
    let mut s = shell();
    s.update(NEW);
    t.ok(
        6479,
        s.terminal.tabs.len() == 2 && s.terminal.active == 1 && s.terminal.focused,
    );
    s.update(Key::Nav(Nav::PageUp, CTRL));
    let prev = s.terminal.active;
    s.update(Key::Nav(Nav::PageDown, CTRL));
    t.eq(6480, (prev, s.terminal.active), (0, 1));
    let mut s = shell();
    s.update(Key::Function(10, NONE));
    let menu = s.menu.is_some();
    s.update(Key::Esc);
    t.ok(6481, menu && s.menu.is_none() && s.terminal.focused);
    s.update(TOGGLE);
    action(&mut s, Action::Toggle);
    t.ok(6482, s.terminal.focused);
}
fn input(t: &mut Checks) {
    let mut s = shell();
    let n = s.doc().buffer.lines();
    t.ok(
        6483,
        send(&mut s, Key::Char('a')) == [b"a"]
            && s.doc().buffer.lines() == n
            && !s.doc().modified(),
    );
    t.eq(
        6484,
        [
            Key::Enter,
            Key::Backspace,
            Key::Nav(Nav::Up, NONE),
            Key::Ctrl('c'),
            Key::Ctrl('d'),
        ]
        .into_iter()
        .flat_map(|k| send(&mut shell(), k))
        .collect::<Vec<_>>(),
        ["\r", "\x7f", "\x1b[A", "\x03", "\x04"].map(str::as_bytes),
    );
    t.eq(
        6485,
        send(&mut s, Key::Paste("ls -l".into())),
        [b"ls -l".as_slice()],
    );
    let mut long = shell();
    for i in 1..=60 {
        active(&mut long).feed(format!("line {i}\r\n").as_bytes());
    }
    let ws = send(&mut long, Key::Nav(Nav::PageUp, SHIFT));
    t.ok(6486, tab(&long).offset > 0);
    t.ok(6487, ws.is_empty());
    long.update(Key::Char('x'));
    t.eq(6488, tab(&long).offset, 0);
    long.update(Key::Nav(Nav::Home, SHIFT));
    let top = tab(&long).offset == tab(&long).vt.max_scroll();
    long.update(Key::Nav(Nav::End, SHIFT));
    t.ok(6489, top && tab(&long).offset == 0);
    let dead = || {
        let mut e = shell();
        active(&mut e).exit = Some(3);
        e
    };
    let mut e = dead();
    t.ok(6490, lines(&e).iter().any(|r| r.contains("[exited 3]")));
    let old = tab(&e).id;
    let fx = e.update(Key::Enter);
    t.ok(
        6491,
        fx.iter()
            .filter(|x| matches!(x, Effect::Terminal(Request::Spawn(_))))
            .count()
            == 1
            && e.terminal.tabs.len() == 1,
    );
    t.ok(6492,matches!(fx.as_slice(),[Effect::Terminal(Request::Close(a)),Effect::Terminal(Request::Spawn(b))] if a!=b&&*a==old&&*b==tab(&e).id));
    let mut e = dead();
    let fx = e.update(Key::Ctrl('d'));
    t.ok(
        6493,
        e.terminal.tabs.is_empty()
            && !e.terminal.focused
            && height(&e) == 0
            && matches!(fx.as_slice(), [Effect::Terminal(Request::Close(_))]),
    );
    let mut e = shell();
    let fx = e.action(menu::Action::Terminal(Action::Close));
    t.ok(
        6494,
        e.terminal.tabs.len() == 1
            && matches!(fx.as_slice(), [Effect::Terminal(Request::CheckClose(_))]),
    );
    if let [Effect::Terminal(Request::CheckClose(id))] = fx.as_slice() {
        e.terminal_close_checked(*id, false);
    }
    t.ok(6495, e.terminal.tabs.is_empty());
    let mut busy = shell();
    active(&mut busy).feed(b"\x1b]133;B\x07sleep 5\x1b]133;C\x07");
    action(&mut busy, Action::Close);
    t.ok(6496, busy.terminal.tabs.len() == 1 && busy.dialog.is_some());
    let mut e = shell();
    e.update(TOGGLE);
    t.ok(
        6497,
        matches!(e.update(Key::Ctrl('q')).as_slice(), [Effect::Quit]),
    );
    let events = active(&mut shell()).feed(b"\x1b[6n");
    t.eq(6498, events, vec![Event::Reply(b"\x1b[2;3R".to_vec())]);
}
pub(crate) fn press(x: usize, y: usize, clicks: u8) -> Mouse {
    Mouse {
        x,
        y,
        clicks,
        pressed: true,
        drag: false,
        mods: NONE,
        button: Button::Left,
    }
}
pub(crate) fn click(e: &mut Editor, x: usize, y: usize, clicks: u8) {
    let m = press(x, y, clicks);
    keys(
        e,
        [
            Key::Mouse(m),
            Key::Mouse(Mouse {
                pressed: false,
                clicks: 1,
                ..m
            }),
        ],
    )
}
fn mouse(t: &mut Checks) {
    use Action::*;
    let mut e = shell();
    let top = e.layout().terminal_top;
    let h = height(&e);
    let header = e.terminal.header(e.cols, e.config.terminal_key);
    let hit = |a| header.iter().find(|p| p.2 == a).map(|p| p.0);
    let button = |x, n| {
        let mut e = shell();
        for f in e.update(Key::Mouse(press(x, top, n))) {
            if let Effect::Terminal(Request::CheckClose(id)) = f {
                e.terminal_close_checked(id, false);
            }
        }
        e
    };
    t.ok(
        6499,
        header.iter().all(|(x, label, a)| {
            [*x, *x + width::cells(label) - 1].into_iter().all(|col| {
                let s = button(col, 1);
                match *a {
                    Close => s.terminal.tabs.is_empty(),
                    Hide => !s.terminal.visible,
                    Maximize => s.terminal.maximized,
                    New => s.terminal.tabs.len() == 2,
                    Toggle => !s.terminal.focused,
                    Activity => s.doc().is_activity() && !s.terminal.focused,
                    Select(n) => s.terminal.active == n && matches!(s.terminal.drag, Drag::None),
                    _ => false,
                }
            })
        }),
    );
    t.ok(
        6500,
        [New, Maximize, Hide, Close, Toggle, Select(0)]
            .into_iter()
            .all(|a| hit(a).is_some()),
    );
    let free = (0..e.cols)
        .find(|c| {
            header
                .iter()
                .all(|(x, s, _)| !(*x..*x + width::cells(s)).contains(c))
        })
        .unwrap();
    let mut grab = button(free, 1);
    t.ok(6501, matches!(grab.terminal.drag, Drag::Resize));
    let motion = |y| {
        Key::Mouse(Mouse {
            drag: true,
            ..press(free, y, 1)
        })
    };
    grab.update(motion(top - 4));
    t.eq(
        6502,
        (grab.layout().terminal_top, height(&grab)),
        (top - 4, h + 4),
    );
    grab.update(motion(0));
    t.eq(6503, grab.layout().terminal_top, e.layout().top + 3);
    grab.update(motion(e.rows - 2));
    t.eq(6504, height(&grab), 3);
    grab.update(motion(top - 4));
    grab.update(Key::Mouse(Mouse {
        pressed: false,
        ..press(free, top - 4, 1)
    }));
    t.ok(
        6505,
        matches!(grab.terminal.drag, Drag::None) && height(&grab) == h + 4,
    );
    t.ok(6506, button(free, 2).terminal.maximized);
    t.eq(6507, button(hit(New).unwrap(), 1).terminal.tabs.len(), 2);
    t.ok(6508, button(hit(Maximize).unwrap(), 1).terminal.maximized);
    t.eq(6509, height(&button(hit(Hide).unwrap(), 1)), 0);
    click(&mut e, 10, 2, 1);
    t.ok(6510, !e.terminal.focused);
    click(&mut e, 1, top + 2, 1);
    t.ok(6511, e.terminal.focused);
    let mut e = shell();
    click(&mut e, 7, top + 1, 2);
    t.eq(6512, tab(&e).selected().as_deref(), Some("world"));
    let fx = e.update(Key::Ctrl('c'));
    t.ok(
        6513,
        matches!(fx.as_slice(), [Effect::Copy])
            && e.clipboard == "world"
            && tab(&e).selection.is_none(),
    );
    let mut e = shell();
    click(&mut e, 2, top + 1, 3);
    t.eq(6514, tab(&e).selected().as_deref(), Some("hello world"));
    let mut e = shell();
    let g = tab(&e).blocks.gutter();
    let end = press(g + 4, top + 1, 1);
    keys(
        &mut e,
        [
            Key::Mouse(press(g, top + 1, 1)),
            Key::Mouse(Mouse { drag: true, ..end }),
            Key::Mouse(Mouse {
                pressed: false,
                ..end
            }),
        ],
    );
    t.eq(6515, tab(&e).selected().as_deref(), Some("hello"));
    let mut e = shell();
    active(&mut e).feed(&b"x\r\n".repeat(40));
    e.update(Key::Mouse(Mouse {
        button: Button::WheelUp,
        ..press(5, top + 2, 1)
    }));
    t.eq(6516, tab(&e).offset, 3);
    let mut e = shell();
    let s = screen(&e);
    let hdr = s.line_text(top);
    t.ok(
        6517,
        hdr.contains("^`") && hdr.contains('✕') && hdr.contains('+'),
    );
    t.ok(6518, hdr.contains("sh"));
    t.ok(
        6519,
        s.line_text(top + 1)
            .get(g..)
            .is_some_and(|s| s.starts_with("hello world"))
            && s.line_text(top + 2)
                .get(g..)
                .is_some_and(|s| s.starts_with("$ ")),
    );
    t.eq(6520, s.cursor, Some((top + 2, g + 2)));
    e.update(TOGGLE);
    t.ok(6521, screen(&e).cursor != Some((top + 2, 2)));
    t.ok(6522, e.rows - 2 < s.rows);
    e.update(NEW);
    let r = screen(&e).line_text(top);
    t.ok(6523, r.contains("1:") && r.contains("2:"));
    t.ok(
        6524,
        (0..e.menu_count()).any(|i| {
            e.menu_items(i)
                .iter()
                .any(|row| row.action == menu::Action::Terminal(Toggle))
        }),
    );
}
pub(super) fn run(t: &mut Checks) {
    layout(t);
    input(t);
    mouse(t);
    selection(t);
    held(t);
    bar(t);
    wire(t);
}

pub(crate) fn out(mut e: Editor, text: &str) -> Editor {
    active(&mut e).feed(text.as_bytes());
    e
}
pub(crate) fn drag(e: &mut Editor, (r, c): (usize, usize), (y, x): (usize, usize)) {
    let top = e.layout().terminal_top + 1;
    let g = tab(e).blocks.gutter();
    let m = press(g + x, top + y, 1);
    keys(
        e,
        [
            Key::Mouse(press(g + c, top + r, 1)),
            Key::Mouse(Mouse { drag: true, ..m }),
            Key::Mouse(Mouse {
                pressed: false,
                ..m
            }),
        ],
    );
}
fn alt() -> Editor {
    out(
        shell(),
        "PRIMARY-LINE-1\r\nPRIMARY-LINE-2\r\n$ \x1b[?1049h\x1b[HALT-SCREEN-ROW-0\r\nALT-ROW-1 x\r\n漢字y e\u{301}z",
    )
}
fn selection(t: &mut Checks) {
    let selected = |e: &Editor| tab(e).selected().unwrap_or_default();
    let mut e = alt();
    drag(&mut e, (0, 0), (0, 9));
    t.eq(6556, selected(&e), "ALT-SCREEN");
    let fx = e.update(Key::Ctrl('c'));
    t.ok(
        6557,
        matches!(fx.as_slice(), [Effect::Copy]) && e.clipboard == "ALT-SCREEN",
    );
    let top = e.layout().terminal_top;
    let g = tab(&e).blocks.gutter();
    for (id, n, r, c, want) in [
        (6558, 2, 0, 6, "ALT-SCREEN-ROW-0"),
        (6559, 3, 1, 2, "ALT-ROW-1 x"),
    ] {
        let mut e = alt();
        click(&mut e, g + c, top + 1 + r, n);
        t.eq(id, selected(&e), want);
    }
    let mut e = alt();
    drag(&mut e, (0, 11), (1, 2));
    t.eq(6560, selected(&e), "ROW-0\nALT");
    let mut e = alt();
    drag(&mut e, (2, 0), (2, 7));
    t.eq(6561, selected(&e), "漢字y e\u{301}z");
    let mut e = alt();
    drag(&mut e, (0, 0), (0, 9));
    action(&mut e, Action::OpenSelection);
    t.eq(6562, e.doc().buffer.text(), "ALT-SCREEN");
    let mut e = out(alt(), "\x1b[?1049l");
    drag(&mut e, (0, 0), (0, 9));
    t.eq(6563, selected(&e), "hello worl");
    for (id, c, want) in [
        (6564, 7, "xyz"),
        (6565, 9, "xyz"),
        (6566, 3, "cafe\u{301}"),
        (6567, 6, "abc"),
    ] {
        let mut e = out(
            shell(),
            if id == 6567 {
                "漢 abc"
            } else {
                "cafe\u{301} xyz"
            },
        );
        click(&mut e, g + c, top + 2, 2);
        t.eq(id, selected(&e), want)
    }
}
const BLOCK: &str = "\x1b]133;A\x07$ \x1b]133;B\x07echo\r\n\x1b]133;C\x07hi\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07";
fn blocks() -> Editor {
    out(shell(), BLOCK)
}
fn full() -> Editor {
    out(blocks(), "\x1b[?1049h\x1b[Hfull screen")
}
fn two() -> Editor {
    let mut e = shell();
    e.update(NEW);
    e
}
fn held(t: &mut Checks) {
    let load = || {
        let mut e = shell();
        e.loading = Some(("big.pdf".into(), 0));
        e
    };
    let mut e = load();
    let top = e.layout().terminal_top;
    let g = tab(&e).blocks.gutter();
    t.ok(
        6568,
        send(&mut e, Key::Char('a')) == [b"a"] && send(&mut e, Key::Ctrl('c')) == [b"\x03"],
    );
    let mut busy = shell();
    busy.picture_busy = true;
    t.ok(
        6569,
        send(&mut busy, Key::Char('a')) == [b"a"] && send(&mut busy, Key::Esc) == [b"\x1b"],
    );
    e.terminal.focused = false;
    t.ok(
        6570,
        e.update(Key::Char('a')).is_empty() && e.doc().buffer.is_empty() && !e.terminal.focused,
    );
    e.update(TOGGLE);
    let focused = e.terminal.focused;
    e.update(TOGGLE);
    t.ok(6571, focused && !e.terminal.focused);
    e.update(Key::Mouse(press(g + 1, top + 2, 1)));
    t.ok(6572, e.terminal.focused);
    let mut e = load();
    e.update(Key::Function(10, NONE));
    let f10 = e.terminal.focused && e.menu.is_none();
    let held = load().update(Key::Function(9, SHIFT)).is_empty();
    t.ok(
        6573,
        f10 && held
            && e.terminal
                .header(e.cols, e.config.terminal_key)
                .iter()
                .filter(|(_, _, a)| {
                    matches!(
                        a,
                        Action::New | Action::Hide | Action::Close | Action::Activity
                    )
                })
                .all(|(x, _, _)| {
                    let mut e = load();
                    e.update(Key::Mouse(press(*x, top, 1)));
                    e.terminal.tabs.len() == 1 && e.layout().terminal_top == top
                }),
    );
    let mut e = load();
    active(&mut e).feed(&b"x\r\n".repeat(40));
    e.update(Key::Mouse(Mouse {
        button: Button::WheelUp,
        ..press(5, top + 2, 1)
    }));
    t.eq(6574, tab(&e).offset, 3);
    t.ok(
        6575,
        send(&mut shell(), Key::Nav(Nav::PageDown, CTRL)) == [b"\x1b[6;5~"]
            && send(&mut shell(), Key::Nav(Nav::PageUp, CTRL)) == [b"\x1b[5;5~"],
    );
    let mut e = two();
    let id = tab(&e).id;
    t.ok(
        6576,
        send(&mut e, Key::Nav(Nav::PageDown, CTRL)).is_empty() && tab(&e).id != id,
    );
    let cs = Mods {
        shift: true,
        ..CTRL
    };
    t.ok(6577, send(&mut blocks(), Key::Nav(Nav::Up, cs)).is_empty());
    t.ok(
        6578,
        send(&mut full(), Key::Nav(Nav::Up, cs)) == [b"\x1b[1;6A"]
            && send(&mut full(), Key::Nav(Nav::Down, cs)) == [b"\x1b[1;6B"],
    );
    let mut e = shell();
    t.ok(
        6579,
        send(&mut e, Key::Function(10, NONE)).is_empty() && e.menu.is_some(),
    );
    let mut e = full();
    t.ok(
        6580,
        send(&mut e, Key::Function(10, NONE)) == [b"\x1b[21~"] && e.terminal.focused,
    );
    e.update(Key::Function(10, SHIFT));
    t.ok(6581, e.menu.is_some_and(|m| m.bar.is_none()));
    let has = |e: &Editor| crate::editor::hint_positions(e).any(|(_, k, _)| k == "F10");
    t.ok(6582, has(&shell()) && !has(&full()));
    let manual = include_str!("../../docs/manual.md");
    t.ok(
        6584,
        [
            "key",
            "shell",
            "height",
            "scrollback",
            "integration",
            "notify-after",
        ]
        .iter()
        .all(|n| manual.contains(&format!("terminal-{n} = "))),
    );
    t.ok(
        6585,
        !manual.contains("the one key") && manual.contains("Ctrl+Space"),
    );
    let capture = || out(shell(), "\x1b[?1002h\x1b[?1006h");
    let down = Key::Mouse(press(g + 3, top + 2, 1));
    let mut e = capture();
    let pos = e.doc().cursor;
    t.eq(
        6586,
        send(&mut e, down.clone()),
        [b"\x1b[<0;4;2M".as_slice()],
    );
    let m = press(10, e.layout().top + 1, 1);
    t.ok(
        6587,
        send(&mut e, Key::Mouse(Mouse { drag: true, ..m }))
            == [format!("\x1b[<32;{};1M", 11 - g).as_bytes()]
            && e.terminal.focused,
    );
    let up = Key::Mouse(Mouse {
        pressed: false,
        ..m
    });
    t.ok(
        6588,
        send(&mut e, up.clone()) == [format!("\x1b[<0;{};1m", 11 - g).as_bytes()]
            && matches!(e.terminal.drag, Drag::None)
            && e.doc().cursor == pos
            && e.terminal.focused,
    );
    let silent = send(&mut e, up.clone()).is_empty();
    e.update(Key::Mouse(m));
    t.ok(6589, silent && !e.terminal.focused);
    let mut e = shell();
    e.update(down.clone());
    t.ok(6590, !matches!(e.terminal.drag, Drag::Child(_)));
    let mut e = capture();
    e.update(down.clone());
    e.update(Key::Mouse(Mouse {
        pressed: false,
        ..press(200, e.rows - 2, 1)
    }));
    t.ok(6591, !matches!(e.terminal.drag, Drag::Child(_)));
    let mut e = capture();
    e.update(down);
    active(&mut e).exit = Some(0);
    t.ok(6592, send(&mut e, up).is_empty());

    let mut e = shell();
    action(&mut e, Action::Maximize);
    const PREFIX: &str = "alpha alphabet alphabetic alpine alps alto altitude\n";
    e.doc_mut().buffer = crate::buffer::Buffer::new(&format!("{PREFIX}al"));
    e.doc_mut().mark_saved();
    e.doc_mut().cursor = crate::buffer::Pos::new(1, 2);
    e.terminal.focused = false;
    e.caps.extended_keys = true;
    e.update(Key::Ctrl(' '));
    let hit = e.completion.as_ref().and_then(|cp| {
        let r = e.completion_rect(cp)?;
        let i = (cp.top + r.h).checked_sub(1)?;
        Some((r, cp.words.get(i)?.clone()))
    });
    t.ok(
        6593,
        hit.as_ref()
            .is_some_and(|(r, _)| r.y + r.h > e.layout().terminal_top && r.h >= 2),
    );
    t.ok(
        6594,
        hit.is_some_and(|(r, word)| {
            e.update(Key::Mouse(press(r.x + 1, r.y + r.h - 1, 1)));
            e.completion.is_none()
                && !e.terminal.focused
                && e.doc().buffer.text() == format!("{PREFIX}{word}")
        }),
    );
}
fn bar(t: &mut Checks) {
    use Action::*;
    let mut back = shell();
    back.update(TOGGLE);
    let mut max = shell();
    action(&mut max, Maximize);
    let mut sel = shell();
    let top = sel.layout().terminal_top;
    click(&mut sel, tab(&shell()).blocks.gutter() + 7, top + 1, 2);
    let mut max_sel = shell();
    click(&mut max_sel, 7, top + 1, 2);
    action(&mut max_sel, Maximize);
    let mut hidden = two();
    action(&mut hidden, Hide);
    let mut kitty = two();
    kitty.caps.extended_keys = true;
    let running = out(
        shell(),
        "\x1b]133;A\x07$ \x1b]133;B\x07sleep 9\r\n\x1b]633;E;sleep 9\x07\x1b]133;C\x07",
    );
    t.ok(
        6595,
        ["Terminal", "Find", "View", "Edit"]
            .iter()
            .all(|s| menu::TITLES.contains(s)),
    );
    for (i, e) in [
        editor(""),
        shell(),
        back,
        max,
        sel,
        two(),
        blocks(),
        running,
        full(),
        hidden,
        max_sel,
        kitty,
    ]
    .iter()
    .enumerate()
    {
        let mut collisions = vec![];
        for m in 0..e.menu_count() {
            let items = e.menu_items(m);
            for (j, item) in items.iter().enumerate() {
                if let Some(key) = item.mnemonic
                    && items.iter().position(|i| i.mnemonic == Some(key)) != Some(j)
                {
                    collisions.push((menu::TITLES[m], key));
                }
            }
        }
        t.eq(6596 + i, collisions, vec![]);
    }
    let accel = |e: &Editor, a| {
        e.menu_items(6)
            .into_iter()
            .find(|i| i.action == menu::Action::Terminal(a))
            .map(|i| i.hint)
    };
    let both = |mut e: Editor, a| {
        let one = accel(&e, a);
        e.update(TOGGLE);
        [one, accel(&e, a)]
    };
    t.eq(
        6608,
        both(shell(), Activity),
        [Some("Shift+F9".into()), Some("F9".into())],
    );
    t.eq(
        6609,
        [both(two(), Select(0)), both(blocks(), PreviousCommand)],
        [
            [Some("Ctrl+PgDn".into()), Some(String::new())],
            [Some("Ctrl+Shift+↑".into()), Some(String::new())],
        ],
    );
    let mut e = editor("");
    let row = screen(&e).line_text(0);
    t.ok(
        6610,
        e.menu_count() == 6 && !row.contains("Terminal") && row.contains("Help"),
    );
    t.ok(
        6611,
        shell().menu_count() == 7 && screen(&shell()).line_text(0).contains("Terminal"),
    );
    e.update(Key::Alt('r'));
    let mut s = shell();
    keys(&mut s, [TOGGLE, Key::Alt('r')]);
    t.ok(
        6612,
        e.menu.is_none() && s.menu.as_ref().and_then(|m| m.bar) == Some(6),
    );
    t.eq(
        6613,
        [
            menu::adjacent(6, 4, true),
            menu::adjacent(7, 4, true),
            menu::adjacent(6, 5, false),
        ],
        [5, 6, 4],
    );
    let mut e = editor("");
    let x = menu::slots(6).find(|(_, _, n)| *n == "Help").unwrap().1;
    e.update(Key::Mouse(press(x + 1, 0, 1)));
    t.ok(
        6614,
        e.menu.as_ref().and_then(|m| m.bar) == Some(5) && row[x..].contains("Help"),
    );
    let mut e = editor("");
    t.ok(
        6615,
        e.menu_items(0)
            .iter()
            .any(|m| m.action == menu::Action::Terminal(Open) && m.hint == "Ctrl+`"),
    );
    let fx = action(&mut e, Open);
    t.ok(
        6616,
        e.terminal.visible
            && e.terminal.tabs.len() == 1
            && matches!(fx.as_slice(), [Effect::Terminal(Request::Spawn(_))]),
    );
    action(&mut e, Open);
    t.ok(6617, e.terminal.focused);
    e.update(TOGGLE);
    let back = !e.terminal.focused;
    action(&mut e, Open);
    t.ok(6618, back && e.terminal.focused);
    action(&mut e, Hide);
    t.eq(6620, e.menu_count(), 7);
    action(&mut e, Open);
    t.ok(
        6619,
        e.terminal.visible && e.terminal.focused && e.terminal.tabs.len() == 1,
    );
}

fn wire(t: &mut Checks) {
    use crate::caps::Caps;
    let mut kitty = editor("");
    kitty.caps.receive("_Gi=31;OK");
    kitty.caps.receive("[6;20;10t");
    let mut gui = editor("");
    gui.caps = Caps::window((10, 20));
    let mut kitty = opened(kitty, b"$ ");
    let mut gui = opened(gui, b"$ ");
    let reply = |e: &mut Editor, q: &[u8]| active(e).feed(q);
    t.eq(
        6525,
        reply(&mut kitty, b"\x1b[c"),
        [Event::Reply(b"\x1b[?62;4;22c".to_vec())],
    );
    t.eq(
        6526,
        reply(&mut gui, b"\x1b[c"),
        [Event::Reply(b"\x1b[?62;22c".to_vec())],
    );
    t.eq(
        6527,
        reply(&mut gui, b"\x1b[16t"),
        [Event::Reply(b"\x1b[6;20;10t".to_vec())],
    );
    let osc = |e: &mut Editor, n| {
        let colors = crate::render::terminal_colors(e);
        let vt = &mut active(e).vt;
        (vt.foreground, vt.background) = colors;
        vt.feed(format!("\x1b]{n};?\x07").as_bytes())
            .into_iter()
            .filter_map(|ev| {
                if let Event::Reply(s) = ev {
                    String::from_utf8(s).ok()
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let mut e = shell();
    e.config.theme = "midnight".into();
    t.eq(6529, osc(&mut e, 11), ["\x1b]11;rgb:0d0d/1010/2121\x07"]);
    t.eq(6530, osc(&mut e, 10), ["\x1b]10;rgb:c0c0/caca/f0f0\x07"]);
    e.config.theme = "cherry-blossom".into();
    t.eq(6531, osc(&mut e, 11), ["\x1b]11;rgb:ffff/f0f0/fafa\x07"]);
    let mut e = shell();
    let dark = "\x1b]11;rgb:0000/0000/0000\x07";
    let auto = osc(&mut e, 11);
    e.light_background = true;
    t.ok(
        6532,
        auto == [dark] && osc(&mut e, 11) == ["\x1b]11;rgb:ffff/ffff/ffff\x07"],
    );
    let mut e = shell();
    let mut settings = crate::settings::Settings::new(&e.config);
    settings.selected = 3;
    e.settings = Some(settings);
    for _ in 0..crate::settings::THEMES.len() {
        if e.config.theme == "graphite" {
            break;
        }
        e.update(Key::Nav(Nav::Right, NONE));
    }
    let graphite = osc(&mut e, 11);
    e.update(Key::Esc);
    t.eq(
        6533,
        (graphite, osc(&mut e, 11)),
        (
            vec!["\x1b]11;rgb:1f1f/1f1f/2121\x07".into()],
            vec![dark.into()],
        ),
    );
    let mut e = shell();
    e.action(menu::Action::Theme);
    keys(&mut e, (0..3).map(|_| Key::Nav(Nav::Right, NONE)));
    let (_, bg) = crate::render::terminal_colors(&e);
    let [_, r, g, b] = bg.to_be_bytes();
    let expected = format!("\x1b]11;rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x07");
    let preview = osc(&mut e, 11);
    e.update(Key::Esc);
    t.ok(
        6534,
        bg != 0 && preview == [expected] && osc(&mut e, 11) == [dark],
    );
    let mut e = shell();
    t.ok(
        6539,
        [TOGGLE, TOGGLE, Key::Focus(false), Key::Focus(true)]
            .into_iter()
            .all(|k| send(&mut e, k).is_empty()),
    );
    let focus = || out(shell(), "\x1b[?1004h");
    let mut e = focus();
    let leave = b"\x1b[O".as_slice();
    let enter = b"\x1b[I".as_slice();
    t.ok(
        6540,
        send(&mut e, TOGGLE) == [leave] && send(&mut e, TOGGLE) == [enter],
    );
    t.ok(
        6541,
        send(&mut e, Key::Function(10, NONE)) == [leave] && send(&mut e, Key::Esc) == [enter],
    );
    let mut e = focus();
    let first = tab(&e).id;
    e.update(NEW);
    let second = tab(&e).id;
    active(&mut e).feed(b"\x1b[?1004h");
    let switch = |e: &mut Editor, n| {
        e.update(Key::Nav(n, CTRL))
            .into_iter()
            .filter_map(|f| match f {
                Effect::Terminal(Request::Write(id, s)) => Some((id, s)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    t.ok(
        6542,
        switch(&mut e, Nav::PageUp) == [(second, leave.to_vec()), (first, enter.to_vec())]
            && switch(&mut e, Nav::PageDown) == [(first, leave.to_vec()), (second, enter.to_vec())],
    );
    let mut e = focus();
    let on =
        send(&mut e, Key::Focus(false)) == [leave] && send(&mut e, Key::Focus(true)) == [enter];
    e.update(TOGGLE);
    t.ok(
        6543,
        on && send(&mut e, Key::Focus(false)).is_empty()
            && send(&mut e, Key::Focus(true)).is_empty(),
    );
    let mut e = shell();
    let header = |e: &Editor| screen(e).line_text(e.layout().terminal_top);
    let events = active(&mut e).feed(b"\x1b]0;hello-title\x07");
    t.ok(
        6544,
        header(&e).contains("hello-title")
            && events.is_empty()
            && !e.doc().name().contains("hello-title"),
    );
    active(&mut e).feed(b"\x1b]2;second-title\x07");
    t.ok(6545, header(&e).contains("second-title"));
    active(&mut e).feed(b"\x1b]0;\x07");
    t.ok(
        6546,
        tab(&e).vt.title.is_empty()
            && header(&e).contains("sh")
            && !header(&e).contains("second-title"),
    );
    active(&mut e).feed(b"\x1b]0;\x01\x02\x7f\x07");
    t.ok(6548, header(&e).contains("sh"));
    let wide = "中".repeat(20);
    let title = |s: &str| crate::terminal::tab_title(s).into_owned();
    t.ok(
        6547,
        title("\x01\x1bhi\t\n\r\x7f\u{9b}\u{202e}ok\x07") == "hiok"
            && title("\x01\x02\x7f\u{9b} ").is_empty(),
    );
    let sizes = [
        title(&"x".repeat(100)),
        title(&wide),
        title(&format!("a{wide}")),
    ]
    .map(|s| width::cells(&s));
    let e = out(shell(), &format!("\x1b]0;{wide}\x07"));
    let fits = e
        .terminal
        .header(e.cols, e.config.terminal_key)
        .iter()
        .all(|(x, s, _)| x + width::cells(s) <= e.cols);
    t.eq(
        6549,
        (sizes, title(&wide).chars().count(), fits),
        ([28, 28, 27], 14, true),
    );
    let mut e = shell();
    e.clipboard = "keep-me".into();
    let raw = crate::vt::Vt::new(10, 40, 100).feed(b"\x1b]52;c;aGVsbG8=\x07");
    let events = active(&mut e).feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07");
    t.eq(
        6555,
        (
            raw.len(),
            events.len(),
            e.clipboard.as_str(),
            lines(&e).iter().any(|s| s.contains("aGVsbG8")),
        ),
        (1, 0, "keep-me", false),
    );
    t.ok(
        6583,
        [shell as fn() -> Editor, two, full].iter().all(|make| {
            crate::editor::test_hints(&make())
                .into_iter()
                .filter_map(|(_, _, k)| k)
                .all(|key| key == Key::Ctrl('c') || send(&mut make(), key).is_empty())
        }),
    );
}
