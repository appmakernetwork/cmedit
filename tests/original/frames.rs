//! Spec.hs cell frame replay. Feed the ANSI into the real terminal
//! emulator and compare the visible character, marks and rendition at
//! every coordinate to the independently constructed model cells.
use super::{Renderer, Screen, Style, theme::Theme};
use crate::{
    buffer::Pos,
    editor::{Editor, Effect},
    input::{Button, Decoder, Key, Mods, Mouse, Nav},
    link,
    menu::Action,
    original::{
        Checks,
        editor::{editor, keys, load, screen},
    },
    vt::{CURL, Paint, Vt},
};
use std::path::Path;

fn doc(path: &str, s: &str) -> Editor {
    let mut e = editor("");
    load(&mut e, path, s);
    e.status.clear();
    e
}
fn emit(old: Option<&Screen>, s: &Screen) -> String {
    let mut bytes = String::new();
    s.emit(old, &mut bytes);
    bytes
}
fn replay(old: Option<&Screen>, s: &Screen) -> bool {
    let mut vt = Vt::new(s.rows, s.cols, 0);
    if let Some(prev) = old {
        vt.feed(emit(None, prev).as_bytes());
    }
    vt.feed(emit(old, s).as_bytes());
    (0..s.rows).all(|y| {
        let actual = vt.view(0, y);
        actual.len() == s.cols
            && actual.iter().enumerate().all(|(x, g)| {
                let c = &s.cells[y * s.cols + x];
                g.ch == c.ch && g.marks() == c.marks() && g.paint == s.theme.paint(c.style)
            })
    })
}
fn frames(t: &mut Checks) {
    let mut e = doc("d.txt", "hello world\nsecond line here\nthird");
    let mut screens = vec![screen(&e)];
    let m = Mods::default();
    for key in [
        Key::Char('x'),
        Key::Nav(Nav::Down, m),
        Key::Nav(Nav::End, m),
        Key::Function(10, m),
    ] {
        e.update(key);
        screens.push(screen(&e));
    }
    let d = &screens;
    t.ok(
        2642,
        d.windows(2).all(|pair| replay(Some(&pair[0]), &pair[1])),
    );
    t.ok(
        2643,
        replay(Some(&d[4]), &d[3]) && replay(Some(&d[3]), &d[4]),
    );
    let mut w = doc("w.txt", "汉字 wide 漢字\nabc");
    let before = screen(&w);
    w.update(Key::Char('y'));
    t.ok(2644, replay(Some(&before), &screen(&w)));
    t.ok(2645, replay(Some(&d[0]), &d[0]));
    t.ok(2646, replay(None, &d[0]));
    t.ok(2647, emit(Some(&d[1]), &d[2]).len() < 400);
    let text = (1..=200)
        .map(|i| {
            format!(
                "{i}: {}",
                "lorem ipsum dolor sit amet "
                    .chars()
                    .cycle()
                    .skip(i * 7 % 20)
                    .take(20 + i * 13 % 40)
                    .collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = doc("lng.txt", &text);
    // The Rust emitter requires positive scroll support for SU and SD.
    e.caps.receive("[?64;4;22c");
    let mut frame = |top, line, rep| {
        e.doc_mut().top.line = top;
        e.doc_mut().cursor = Pos::start(line);
        e.caps.rep = rep;
        screen(&e)
    };
    let a = frame(20, 30, false);
    let b = frame(21, 31, false);
    let c = frame(90, 90, false);
    let diff = emit(Some(&a), &b);
    t.ok(2648, diff.contains("\x1b[1S"));
    t.ok(2649, diff.contains("\x1b[1S\x1b[r"));
    t.ok(2650, diff.len() < emit(None, &b).len() / 4);
    t.ok(2651, replay(Some(&a), &b));
    t.ok(
        2652,
        emit(Some(&b), &a).contains("\x1b[1T") && replay(Some(&b), &a),
    );
    t.ok(
        2653,
        !emit(Some(&a), &c).contains("\x1b[r") && replay(Some(&a), &c),
    );
    t.ok(2654, !emit(Some(&a), &a).contains("\x1b[r"));
    let rep = frame(20, 30, true);
    t.ok(2655, replay(None, &rep));
    t.ok(2656, emit(None, &rep).len() < emit(None, &a).len());
    t.ok(2657, replay(Some(&rep), &frame(21, 31, true)));
    let linked = screen(&doc(
        "u.txt",
        "docs at https://example.com/guide today\nplain",
    ));
    let bytes = emit(None, &linked);
    t.ok(2702, bytes.contains("\x1b]8;id="));
    t.ok(2703, bytes.contains("\x1b]8;;\x1b\\"));
    t.ok(2704, replay(None, &linked));
    t.ok(2705, !emit(None, &d[0]).contains("\x1b]8"));
    let absolute = screen(&doc("/tmp/abs.txt", "hello"));
    t.ok(2706, emit(None, &absolute).contains("file:///tmp/abs.txt"));
    t.ok(2707, replay(None, &absolute));
    let mut row = Screen::default();
    row.reset(1, 20);
    row.fill(0, 0, 20, 'x', Style::Text);
    row.rep = true;
    for (x, url) in [(0, "https://a.example/"), (10, "https://b.example/")] {
        let id = row.register(url.to_string());
        row.link_cells(0, x, 10, id);
    }
    t.eq(2708, emit(None, &row).matches("\x1b]8;id=").count(), 2);
    t.ok(2709, replay(None, &row));
    for (id, curl, expected) in [(2710, true, "\x1b[0;4:3m"), (2711, false, "\x1b[0;4m")] {
        let mut out = String::new();
        Paint {
            flags: CURL,
            ..Default::default()
        }
        .sgr_with(&mut out, curl, 0);
        t.eq(id, out, expected);
    }
}

fn links(t: &mut Checks) {
    for (id, path, want) in [
        (2658, "/tmp/a b.txt", Some("file:///tmp/a%20b.txt")),
        (2659, "/tmp/café.txt", Some("file:///tmp/caf%C3%A9.txt")),
        (2660, "d.txt", None),
        (2661, "cmedit://Manual.md", None),
        (2662, r"C:\dir\f.txt", Some("file:///C:/dir/f.txt")),
    ] {
        t.eq(id, link::file_uri(Path::new(path)).as_deref(), want)
    }
    for (id, body, start, end, uri) in [
        (
            2663,
            "see https://example.com/x. end",
            4,
            25,
            "https://example.com/x",
        ),
        (2664, "(https://a.b/c)", 1, 14, "https://a.b/c"),
        (
            2665,
            "https://en.wikipedia.org/wiki/Foo_(bar)",
            0,
            39,
            "https://en.wikipedia.org/wiki/Foo_(bar)",
        ),
    ] {
        t.eq(
            id,
            link::urls(body),
            [link::Span {
                start,
                end,
                uri: uri.into(),
            }],
        )
    }
    t.ok(2666, link::urls("http:// nope").is_empty());
    t.ok(2667, link::urls("nothing to see here").is_empty());
    t.eq(2668, link::urls("https://a.b/1 and http://c.d/2").len(), 2);
    let href = "https://a.b/1";
    let id = format!("{:x}", link::id(href));
    t.ok(
        2669,
        emit(None, &screen(&doc("d.txt", href))).contains(&format!("id={id};{href}"))
            && id.chars().all(|c| "0123456789abcdef".contains(c)),
    );
}
pub(crate) fn run(t: &mut Checks) {
    frames(t);
    links(t);
    context(t);
    probes(t);
    kinds(t);
    pointers(t);
    ids(t);
    terminal_palette(t);
    sixel_damage(t);
    status_prefix(t);
    styles(t);
    csv_reopen(t);
}

fn event(x: usize, y: usize, button: Button, ctrl: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        mods: Mods {
            ctrl,
            ..Default::default()
        },
        pressed: button != Button::None,
        drag: button == Button::None,
        clicks: 1,
    })
}
pub(crate) fn pointer(e: &Editor) -> String {
    let mut r = Renderer::default();
    r.frame(e);
    r.pointer.unwrap_or_else(|| "default".into())
}
fn menus(e: &Editor) -> Vec<Action> {
    e.menu
        .as_ref()
        .filter(|m| m.bar.is_none())
        .map(|m| m.items.iter().map(|i| i.action.clone()).collect())
        .unwrap_or_default()
}
fn context(t: &mut Checks) {
    const LINE: &str = "see https://a.b/c end";
    const URL: &str = "https://a.b/c";
    let text = || doc("u.txt", LINE);
    let l = text().layout();
    let at = |n, btn, ctrl| event(l.left + n, l.top, btn, ctrl);
    let right = |n| at(n, Button::Right, false);
    let open = |fx: Vec<Effect>| matches!(fx.as_slice(),[Effect::OpenLink(s)] if s==URL);
    t.ok(2670, open(text().update(at(6, Button::Left, true))));
    t.ok(
        2671,
        !text()
            .update(at(1, Button::Left, true))
            .iter()
            .any(|x| matches!(x, Effect::OpenLink(_))),
    );
    t.ok(2672, open(text().update(right(6))));
    let mut e = text();
    e.update(at(6, Button::None, false));
    t.ok(
        2673,
        e.hover_url.as_deref() == Some(URL) && pointer(&e) == "pointer",
    );
    t.ok(
        2675,
        screen(&e)
            .line_text(e.rows - 2)
            .contains("Ctrl+Click to open"),
    );
    e.update(Key::Char('x'));
    t.eq(2674, e.hover_url, None);
    let (a, b) = (Pos::new(0, 4), Pos::new(0, 17));
    let selected = || {
        let mut e = text();
        e.doc_mut().select(a, b);
        e
    };
    let click = || {
        let mut e = selected();
        let fx = e.update(right(6));
        (e, fx)
    };
    let (mut menu, fx) = click();
    let ctrl = |c| Action::Key(Key::Ctrl(c));
    let items = [ctrl('x'), ctrl('c'), ctrl('v')];
    t.eq(2676, menus(&menu), items.clone());
    t.ok(2677, fx.is_empty());
    t.eq(2678, menu.doc().selection(), Some((a, b)));
    let mut e = selected();
    e.update(right(1));
    t.ok(2679, e.menu.is_none());
    let mut e = text();
    e.update(right(2));
    t.ok(2680, e.menu.is_none());
    let run = |i| {
        let (mut e, _) = click();
        keys(&mut e, (0..i).map(|_| Key::Nav(Nav::Down, Mods::default())));
        let fx = e.update(Key::Enter);
        (e, fx)
    };
    let copied = |e: &Editor, fx: &[Effect]| matches!(fx, [Effect::Copy]) && e.clipboard == URL;
    let (cut, fx) = run(0);
    t.ok(2681, copied(&cut, &fx));
    t.eq(2682, cut.doc().buffer.line(0), "see  end");
    t.ok(2683, cut.menu.is_none());
    let (copy, fx) = run(1);
    t.ok(2684, copied(&copy, &fx));
    t.eq(2685, copy.doc().buffer.line(0), LINE);
    let (r, _) = menu.menu.as_ref().unwrap().rect(menu.rows, menu.cols);
    let fx = menu.update(event(r.x + 2, r.y + 2, Button::Left, false));
    t.ok(2686, copied(&menu, &fx));
    let mut ro = selected();
    ro.doc_mut().readonly = true;
    ro.update(right(6));
    t.eq(2687, menus(&ro), [ctrl('c')]);
    let f10 = Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    );
    let mut e = selected();
    e.update(f10.clone());
    t.eq(2688, menus(&e), items);
    let (mut e, fx) = run(2);
    t.ok(2689, fx.iter().any(|f| matches!(f, Effect::Paste)));
    t.ok(
        2690,
        e.menu.is_none() && e.doc().selection() == Some((a, b)),
    );
    e.update(Key::Paste("X".into()));
    t.eq(2691, e.doc().buffer.line(0), "see X end");
    let mut e = text();
    e.update(f10);
    t.ok(2692, e.menu.as_ref().is_some_and(|m| m.bar.is_some()));
    let caret = || {
        let mut e = text();
        e.doc_mut().move_to(Pos::new(0, 1), false);
        e
    };
    let mut e = caret();
    let probe = e.update(right(1));
    let [Effect::PasteMenu(target)] = probe[..] else {
        panic!("no clipboard probe at caret")
    };
    t.ok(2694, e.menu.is_none());
    e.paste_menu_ready(target, true);
    t.eq(
        2693,
        e.menu.as_ref().map(|m| (m.y, m.x)),
        Some((l.top, l.left + 1)),
    );
    t.eq(2696, menus(&e), [ctrl('v')]);
    t.ok(
        2697,
        e.update(Key::Enter)
            .iter()
            .any(|f| matches!(f, Effect::Paste)),
    );
    let mut e = caret();
    t.ok(
        2695,
        e.update(right(2)).is_empty() && e.doc().cursor == Pos::new(0, 2),
    );
    let mut e = caret();
    let [Effect::PasteMenu(fresh)] = e.update(right(1))[..] else {
        unreachable!()
    };
    e.paste_menu_ready(fresh, false);
    t.ok(2698, e.menu.is_none() && e.status == "Clipboard is empty");
    e.doc_mut().select(a, b);
    e.paste_menu_ready(fresh, true);
    t.ok(2699, e.menu.is_none());
    let mut ro = caret();
    ro.doc_mut().readonly = true;
    t.ok(
        2700,
        !ro.update(right(1))
            .iter()
            .any(|f| matches!(f, Effect::PasteMenu(_))),
    );
    let mut table = doc("t.csv", "a,b\nc,d");
    table.doc_mut().select(Pos::ZERO, Pos::new(1, 3));
    table.update(right(6));
    t.ok(2701, table.doc().table.is_some() && table.menu.is_none());
}
fn probes(t: &mut Checks) {
    use crate::{
        caps::{Caps, kitty_reply, osc_color},
        config::Config,
    };
    for (i, (s, want)) in [
        ("rgb:1e1e/2a2a/3b3b", Some([30, 42, 59])),
        ("rgb:ff/80/00", Some([255, 128, 0])),
        ("#102030", Some([16, 32, 48])),
        ("cmyk:1/2/3", None),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(2712 + i, osc_color(s), want)
    }
    let raw = |s: &str| {
        let mut d = Decoder::default();
        let mut keys = d.feed(s.as_bytes(), false);
        keys.extend(d.feed(&[], true));
        keys
    };
    let apply = |s: &str| {
        let mut c = Caps::default();
        if let [Key::Reply(r)] = raw(s).as_slice() {
            c.receive(r)
        }
        c
    };
    let palette = |s: &str| apply(&format!("\x1b]4;{s}\x07")).colors.ansi;
    let def = Caps::default().colors.ansi;
    for (id, s, idx, rgb) in [
        (2716, "4;rgb:8181/a2a2/bebe", 4, [129, 162, 190]),
        (2717, "15;rgb:ff/80/00", 15, [255, 128, 0]),
        (2718, "0;#102030", 0, [16, 32, 48]),
    ] {
        let mut want = def;
        want[idx] = rgb;
        t.eq(id, palette(s), want)
    }
    for (i, s) in [
        "16;rgb:ff/00/00",
        "-1;rgb:ff/00/00",
        "999999999999999999999;rgb:ff/00/00",
        "4a;rgb:ff/00/00",
        "4",
        "4;",
        "4;cmyk:1/2/3",
        "4;rgb:ff/00/00;extra",
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(2719 + i, palette(s), def)
    }
    let mut e = editor("");
    e.update(Key::Reply("]11;rgb:1e/2a/3b\x07".into()));
    let dark = !e.light_background;
    e.update(Key::Reply("]11;rgb:fa/fa/f0\x07".into()));
    t.ok(2727, dark && e.light_background);
    for (id, s, want) in [
        (2728, "[?1;5R", [true, true]),
        (2729, "[?1;3R", [false, false]),
        (2730, "[?12;40R", [false, true]),
    ] {
        t.eq(
            id,
            [false, true].map(|rep| {
                let mut c = Caps::default();
                c.rep = rep;
                c.receive(s);
                c.rep
            }),
            want,
        );
    }
    let mut c = Caps::default();
    c.receive("[?64;4;22c");
    c.receive("[6;18;9t");
    let sixel = c
        .pixels()
        .is_some_and(|p| p.0 == crate::caps::Protocol::Sixel);
    for r in ["P>|kitty(0.31.0)", "_Gi=31;OK", "[?1;5R"] {
        c.receive(r)
    }
    t.ok(
        2731,
        sixel
            && c.undercurl
            && c.rep
            && c.pixels()
                .is_some_and(|p| p.0 == crate::caps::Protocol::Kitty),
    );
    let mut c = Caps::default();
    c.receive("P>|MysteryTerm 1.0");
    t.ok(
        2732,
        !c.undercurl && !c.has_graphics() && !c.rep && c.colors.ansi == def,
    );
    for r in [
        "4;#81a2be",
        "0;#1d1f21",
        "16;#ff0000",
        "-1;#00ff00",
        "4;#556677",
    ] {
        c.receive(&format!("]4;{r}"))
    }
    let mut want = def;
    want[0] = [29, 31, 33];
    want[4] = [85, 102, 119];
    t.eq(2733, c.colors.ansi, want);
    t.eq(
        2734,
        apply("\x1b]11;rgb:1e1e/2a2a/3b3b\x07").colors.background,
        Some([30, 42, 59]),
    );
    t.eq(
        2735,
        apply("\x1b]11;rgb:ffff/ffff/ffff\x1b\\").colors.background,
        Some([255; 3]),
    );
    t.eq(
        2736,
        apply("\x1b]4;4;rgb:8181/a2a2/bebe\x07").colors.ansi[4],
        [129, 162, 190],
    );
    t.eq(
        2737,
        apply("\x1b]4;15;rgb:ff/80/00\x1b\\").colors.ansi[15],
        [255, 128, 0],
    );
    let invalid = [
        "\x1b]4;16;rgb:ff/00/00\x07",
        "\x1b]4;abc;rgb:ff/00/00\x07",
        "\x1b]4;4;notacolor\x1b\\",
    ];
    t.eq(
        2738,
        invalid.map(|s| raw(s) == [Key::Unknown] && apply(s).colors.ansi == def),
        [true; 3],
    );
    for (id, s) in [
        (2739, "[?62;4;22c"),
        (2740, "[?1;5R"),
        (2742, "[6;18;9t"),
        (2743, "[4;720;1280t"),
        (2744, "P>|WezTerm 20240203\x1b\\"),
    ] {
        t.eq(id, raw(&format!("\x1b{s}")), [Key::Reply(s.into())])
    }
    t.eq(
        2741,
        raw("\x1b[1;2R"),
        [Key::Function(
            3,
            Mods {
                shift: true,
                ..Default::default()
            },
        )],
    );
    for (id, s, ok) in [(2745, "OK", true), (2746, "ENOTSUPPORTED", false)] {
        let keys = raw(&format!("\x1b_Gi=31;{s}\x1b\\"));
        t.eq(
            id,
            match keys.as_slice() {
                [Key::Reply(r)] => kitty_reply(r.trim_end_matches(['\x1b', '\\'])),
                _ => None,
            },
            Some((31, ok)),
        )
    }
    t.eq(2747, raw("\x1b]"), [Key::Alt(']')]);
    t.eq(2748, raw("\x1bP"), [Key::Alt('P')]);
    let mut cfg = Config {
        theme: "midnight".into(),
        ..Default::default()
    };
    cfg.apply("theme = auto");
    t.eq(2749, cfg.theme, "auto");
    let mut e = editor("");
    t.ok(2750, matches!(Theme::resolve(&e), Theme::Dark(_)));
    e.light_background = true;
    t.ok(2751, matches!(Theme::resolve(&e), Theme::Light(_)));
    e.config.theme = "dark-terminal".into();
    t.ok(2752, matches!(Theme::resolve(&e), Theme::Dark(_)));
}

fn kinds(t: &mut Checks) {
    use crate::folder::Kind;
    // Kind::Other and Kind::Text share the plain-file fallback. Preserve
    // the distinct Haskell expectations for data, markup and binary files.
    for (i, (name, want)) in [
        ("a/b/logo.png", "image"),
        ("Photo.JPG", "image"),
        ("src/Main.hs", "code"),
        ("run.py", "code"),
        ("README.md", "markup"),
        ("index.html", "markup"),
        ("pkg.json", "data"),
        ("rows.csv", "data"),
        ("app.wasm", "binary"),
        ("icon.svg", "image"),
        ("notes.txt", "plain"),
        ("Makefile", "plain"),
    ]
    .into_iter()
    .enumerate()
    {
        let actual = match Kind::of(Path::new(name), false) {
            Kind::Image => "image",
            Kind::Code => "code",
            Kind::Text | Kind::Other => "plain",
            _ => "specialized",
        };
        t.eq(2759 + i, actual, want);
    }
    for (id, bytes, expected) in [(2778, b"Man".as_slice(), "TWFu"), (2779, b"M", "TQ==")] {
        let mut out = String::new();
        crate::encoding::base64(bytes, &mut out);
        t.eq(id, out, expected)
    }
    let mut red = String::new();
    super::graphics::sixel(&mut red, 2, 2, |_, _| [255, 0, 0, 255]);
    t.ok(
        2780,
        red.starts_with("\x1bP0;1;0q")
            && red.ends_with("\x1b\\")
            && red.contains("\"1;1;2;2")
            && red.contains('#'),
    );
    let bmp = crate::formats::image::read(include_bytes!("../fixtures/images/rgb.bmp")).unwrap();
    t.eq(
        2783,
        crate::picture::scale(&bmp, 5, 3, &|| false)
            .unwrap()
            .pixels
            .as_flattened()
            .len(),
        60,
    );
}
fn pointers(t: &mut Checks) {
    use crate::browser::{Entry, Target};
    let hover = |e: &mut Editor, x, y| {
        e.update(event(x, y, Button::None, false));
        pointer(e)
    };
    let mut e = doc("p.txt", "hello world");
    t.eq(2771, hover(&mut e, 10, 5), "text");
    t.eq(2772, hover(&mut e, 3, 0), "pointer");
    t.eq(2773, hover(&mut e, 79, 5), "default");
    e.listed(
        Target::Explorer,
        "/w".into(),
        vec![Entry {
            bytes: 0,
            path: "/w/a.txt".into(),
            dir: false,
        }],
        true,
    );
    let edge = e.layout().sidebar - 1;
    let row = e.layout().top + 1;
    t.eq(2774, hover(&mut e, edge, row), "col-resize");
    t.eq(2775, hover(&mut e, edge - 2, row), "pointer");
    e.update(event(edge, row, Button::Left, false));
    e.update(Key::Mouse(Mouse {
        x: 60,
        y: 5,
        pressed: true,
        drag: true,
        clicks: 1,
        mods: Mods::default(),
        button: Button::Left,
    }));
    t.eq(2776, pointer(&e), "col-resize");
    e.update(Key::Mouse(Mouse {
        x: 60,
        y: 5,
        pressed: false,
        drag: false,
        clicks: 1,
        mods: Mods::default(),
        button: Button::Left,
    }));
    e.explorer.collapsed = true;
    t.eq(2777, hover(&mut e, 0, row), "pointer");
}

pub(crate) fn sixel(w: usize, h: usize, rgba: [u8; 4]) -> String {
    let mut out = String::new();
    super::graphics::sixel(&mut out, w, h, |_, _| rgba);
    out
}

// VtGfxSpec ID allocation. Intervals are half-open. Tiles have the
// remaining high range, including thumbnail, label and badge variants.
fn ids(t: &mut Checks) {
    use super::{
        folder_menu, pages, preview,
        strips::{self, Role},
        term_images, tiles,
    };
    let span = |first: u32, count: u32| u64::from(first)..u64::from(first) + u64::from(count);
    let end = u64::from(u32::MAX) + 1;
    let intervals = [
        span(pages::FIRST, pages::IDS),
        span(Role::Text.first(), strips::IDS),
        span(Role::Grid.first(), strips::IDS),
        span(Role::Menu.first(), strips::IDS),
        span(folder_menu::ID, folder_menu::IDS),
        span(preview::FIRST, preview::IDS),
        u64::from(term_images::FIRST)..u64::from(term_images::LAST),
        u64::from(tiles::FIRST)..end,
    ];
    t.ok(
        7521,
        intervals.iter().enumerate().all(|(i, a)| {
            intervals[i + 1..]
                .iter()
                .all(|b| a.end <= b.start || b.end <= a.start)
        }),
    );
    t.ok(
        7522,
        intervals
            .iter()
            .all(|r| r.start > 0 && r.start < r.end && r.end <= end),
    );
}

fn terminal_palette(t: &mut Checks) {
    t.ok(
        6528,
        ["cherry-blossom", "flashbang", "midnight", "graphite"]
            .iter()
            .all(|name| {
                let mut e = editor("");
                e.config.theme = (*name).into();
                let (fg, bg) = Theme::resolve(&e).rgb(Style::Text);
                let pack = |[r, g, b]: [u8; 3]| u32::from_be_bytes([0, r, g, b]);
                super::terminal_colors(&e) == (pack(fg), pack(bg))
            }),
    );
}
pub(crate) fn tiles(e: &Editor) -> Vec<(usize, bool, crate::dialog::Rect)> {
    super::tiles::Tiles::plan(e, e.doc().folder.as_ref().unwrap(), e.layout())
        .into_iter()
        .filter(|tile| tile.visible())
        .flat_map(|t| t.pieces().map(move |(_, rect)| (t.index, t.label, rect)))
        .collect()
}
pub(crate) fn popup(e: &Editor) -> bool {
    super::folder_menu::plan(e).is_some()
}

pub(crate) fn has_placement(r: &Renderer) -> bool {
    r.placement.is_some()
}
pub(crate) fn strip_active(e: &Editor) -> bool {
    super::pages::strip(e).is_some()
}

fn sixel_damage(t: &mut Checks) {
    use crate::{dialog::Rect, editor::original_picture_ui::editing};
    let e = editing();
    let layout = e.layout();
    let now = screen(&e);
    let diff = |r| {
        let mut old = screen(&e);
        if let Some(rect) = r {
            old.damage(rect)
        }
        emit(Some(&old), &now)
    };
    let r = Rect {
        x: layout.left + 3,
        y: layout.top + 2,
        w: 5,
        h: 4,
    };
    let same = diff(None);
    let damaged = diff(Some(r));
    let cup = |y: usize| format!("\x1b[{};{}H", y + 1, r.x + 1);
    t.ok(6017, !same.contains(&cup(r.y)));
    t.ok(
        6018,
        damaged.len() > same.len() && (r.y..r.y + r.h).all(|y| damaged.contains(&cup(y))),
    );
    // Signed coordinates outside the top left become out-of-domain
    // usize coordinates. Damage clips them with saturating arithmetic.
    t.ok(
        6019,
        diff(Some(Rect {
            x: (-10isize) as usize,
            y: (-10isize) as usize,
            w: 5,
            h: 5,
        })) == same
            && diff(Some(Rect {
                x: 0,
                y: now.rows,
                w: 3,
                h: 3,
            })) == same,
    );
}

pub(crate) fn grid(t: &mut Checks, mut img: crate::formats::image::Image) {
    use crate::formats::image::Mode;
    let mut l = editor("").layout();
    l.left = 0;
    l.top = 0;
    l.view.width = 10;
    l.view.height = 4;
    let mut s = Screen::default();
    s.reset(4, 10);
    img.mode = Mode::Ascii;
    super::image::draw(&mut s, l, &img, None);
    t.ok(
        513,
        (s.rows, s.cols) == (4, 10) && s.cells.len() == 40 && s.cells.iter().any(|c| c.ch != ' '),
    );
}
pub(crate) fn cell_cache(t: &mut Checks, mut e: Editor) {
    use super::image::CELL_DRAWS;
    // Two frames with the same document and viewport. Observe raster
    // work, since comparing cell contents alone would also pass a redraw.
    e.caps = Default::default();
    let v = e.layout().view;
    CELL_DRAWS.set((0, 0, 0));
    let mut r = Renderer::default();
    r.frame(&e);
    let first = CELL_DRAWS.get();
    r.frame(&e);
    let second = CELL_DRAWS.get();
    t.eq(
        3290,
        (first, second.0 - first.0),
        ((1, v.width, v.height), 0),
    );
}
fn csv_reopen(t: &mut Checks) {
    let mut e = doc("quoted.csv", "\"abc\",x");
    let mut r = Renderer::default();
    e.update(Key::Alt('t'));
    r.frame(&e);
    let initial = r.highlight.retains_buffer();
    // Each view owns a frame in Rust. Table drawing is the invalidation
    // boundary, and the next text frame must start without stale runs.
    e.update(Key::Alt('t'));
    r.frame(&e);
    e.update(Key::Alt('t'));
    t.eq(
        189,
        (
            initial,
            r.highlight.retains_buffer(),
            e.doc().table.is_none(),
        ),
        (true, false, true),
    );
}
fn styles(t: &mut Checks) {
    use crate::{lint::Severity, vt::BOLD};
    let base = Paint {
        fg: 2,
        bg: 5,
        flags: BOLD,
    };
    let theme = Theme::default();
    let show = |style| {
        let mut bytes = String::new();
        theme.emit(style, true, &mut bytes);
        bytes
    };
    let mut raw = String::new();
    base.sgr_with(&mut raw, true, 0);
    t.eq(3827, show(Style::Terminal(base)), raw);
    t.ok(3828, !show(Style::Terminal(base)).contains("58:"));
    let green = Paint { fg: 3, ..base };
    t.ok(3829, !show(Style::Terminal(green)).contains("58:"));
    // Underline colour is stored as a severity on the Issue variant.
    // Check the emitted colour itself across a foreground-only update.
    let colour = |style| show(style).split_once(";58:").map(|(_, s)| s.to_owned());
    let mut with = Style::Issue(Severity::Warning, base);
    let old = colour(with);
    if let Style::Issue(_, ref mut paint) = with {
        paint.fg = 4;
    }
    t.ok(3830, old.is_some() && old == colour(with));
}
fn status_prefix(t: &mut Checks) {
    const STATS: &str = "f 1.2/9ms 42MB j1";
    let plain = || {
        let mut e = doc("s.txt", "hello");
        e.resize(24, 100);
        e
    };
    let off = plain();
    let mut on = plain();
    let errors = on.config.apply("debug-stats = on");
    // The application's free-form driver message is a separate part
    // of the status bar. The requested stats must be on the right.
    on.status = STATS.into();
    t.ok(548, !off.status_right().contains("42MB"));
    t.ok(549, on.status_right().contains(STATS));
    // Test dispatch independently. Inject the same text via the actual
    // right-side badge slot and click the editable regions by column.
    let zones = |prefix: &str| {
        let mut e = plain();
        e.issues.badge = prefix.into();
        let text = e.status_right();
        let mut zones = vec![];
        for x in 0..text.len() {
            let mut e = plain();
            e.issues.badge = prefix.into();
            let before = e.doc().format;
            let m = event(e.cols - text.len() + x, e.rows - 2, Button::Left, false);
            e.update(m);
            let k = if e.doc().overwrite {
                1
            } else if e.doc().format.bom != before.bom {
                2
            } else if e.doc().format.eol != before.eol {
                3
            } else {
                0
            };
            if k != 0 {
                zones.push((x, k));
            }
        }
        (text.len(), zones)
    };
    let (n, a) = zones("");
    let (m, b) = zones(STATS);
    let kinds = |v: &[(usize, u8)]| v.iter().map(|x| x.1).collect::<Vec<_>>();
    t.ok(
        550,
        [1, 2, 3].iter().all(|k| kinds(&a).contains(k)) && kinds(&a) == kinds(&b),
    );
    t.ok(
        551,
        m - n == STATS.len() && a.iter().map(|z| z.0 + m - n).eq(b.iter().map(|z| z.0)),
    );
    t.ok(552, errors.is_empty() && on.config != off.config);
    t.ok(
        553,
        !off.status_bar().2.contains("ms ") && off.status.is_empty(),
    );
}

pub(crate) fn dimmed(e: &Editor, name: &str) -> Option<bool> {
    let f = e.doc().folder.as_deref()?;
    super::tiles::Tiles::plan(e, f, e.layout())
        .into_iter()
        .find(|tile| !tile.label && f.entries[tile.index].name == name)
        .map(|t| t.dimmed())
}
