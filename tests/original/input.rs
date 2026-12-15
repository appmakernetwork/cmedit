use super::Checks;
use crate::{
    editor::Editor,
    input::{Button, Decoder, Key, Mods},
};

fn packet(data: &[u8], chunk: usize) -> Vec<Key> {
    let mut decoder = Decoder::default();
    let mut out = vec![];
    for b in data.chunks(chunk) {
        out.extend(decoder.feed(b, false))
    }
    if decoder.waiting() {
        out.extend(decoder.feed(&[], true))
    }
    out
}

pub(super) fn run(t: &mut Checks) {
    use crate::input::Nav::*;
    use Key::*;
    let m = Mods::default();
    let sh = Mods { shift: true, ..m };
    let ctrl = Mods { ctrl: true, ..m };
    for (i, (seq, key)) in [
        ("\x1b[A", Nav(Up, m)),
        ("\x01", Ctrl('a')),
        ("\x1b[1;5C", Nav(Right, ctrl)),
        ("\x1b[1;2A", Nav(Up, sh)),
        ("\x1b", Esc),
        ("\r", Enter),
        ("\x1b[3~", Nav(Delete, m)),
        ("\x1b[H", Nav(Home, m)),
        ("\x1b[1;2H", Nav(Home, sh)),
        ("\x1b[1;2F", Nav(End, sh)),
        ("\x1b[7;2~", Nav(Home, sh)),
        ("\x1b[8;2~", Nav(End, sh)),
        ("\x1b[5;2~", Nav(PageUp, sh)),
        ("\x1b[6;2~", Nav(PageDown, sh)),
        ("\x1b[1;6H", Nav(Home, Mods { ctrl: true, ..sh })),
        ("€", Char('€')),
        ("\x1b[27;5;13~", ModEnter),
        ("\x1b[13;5u", ModEnter),
        ("\x1b[13~", Function(3, m)),
        ("\x1b[99~", Unknown),
        ("\x1b[27;2;13~", ModEnter),
        ("\x1b[13;2u", ModEnter),
        ("\x1b[116;3u", Alt('t')),
        ("\x1b[115;4u", Alt('S')),
        ("\x1bS", Alt('S')),
        ("\x1b[50;5u", Ctrl('2')),
        ("\x1b[115;5u", Ctrl('s')),
        ("\x1b[27u", Esc),
        ("\x1b[13u", Enter),
        ("\x1b[57414u", Enter),
        ("\x1b[57414;5u", ModEnter),
        ("\x1b[57404u", Char('5')),
        ("\x1b[57409u", Char('.')),
        ("\x1b[57419u", Nav(Up, m)),
        ("\x1b[57423u", Nav(Home, m)),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(54 + i, packet(seq.as_bytes(), 1), [key]);
    }
    let mouse = |s: &str| match packet(s.as_bytes(), 1).as_slice() {
        [Mouse(event)] => Some(*event),
        _ => None,
    };
    let click = mouse("\x1b[<0;10;5M");
    t.eq(89, click.map(|m| m.x), Some(9));
    t.eq(90, click.map(|m| m.y), Some(4));
    t.ok(91, click.is_some_and(|m| m.pressed));
    t.eq(3031, packet(b"\x1b[1114112u", 1), [Unknown]);
    t.ok(
        3032,
        mouse("\x1b[<128;5;5M").is_some_and(|m| m.button == Button::Back && m.pressed && !m.drag),
    );
    t.ok(
        3033,
        mouse("\x1b[<129;5;5m").is_some_and(|m| m.button == Button::Forward && !m.pressed),
    );
    t.ok(
        3034,
        mouse("\x1b[<160;6;5M").is_some_and(|m| m.button == Button::None && m.drag),
    );
    t.eq(
        3035,
        mouse("\x1b[<130;5;5M").map(|m| m.button),
        Some(Button::None),
    );
    t.eq(
        3036,
        mouse("\x1b[<0;5;5M").map(|m| m.button),
        Some(Button::Left),
    );

    for (i, size) in [1, 2, 3, 4, 5, 6, 7, 13, 4096].into_iter().enumerate() {
        t.eq(
            2449 + i,
            packet(b"\x1b[200~hello\nworld\x1b[201~", size),
            [Paste("hello\nworld".into())],
        )
    }
    for (i, size) in [1, 3, 6, 4096].into_iter().enumerate() {
        t.eq(
            2458 + i,
            packet(b"\x1b[200~abc\x1b[201~z", size),
            [Paste("abc".into()), Char('z')],
        )
    }
    t.eq(
        2462,
        packet(b"\x1b[200~a\x1b[201b\x1b[201~", 4096),
        [Paste("a\x1b[201b".into())],
    );
    // EOF ends the input stream. No closing marker is synthesized by the driver.
    t.eq(2463, packet(b"\x1b[200~tail", 4096), [Paste("tail".into())]);
    t.eq(
        2464,
        packet(b"\x1b[200~\xffA\x1b[201~", 4096),
        [Paste("�A".into())],
    );
    t.eq(
        2465,
        packet(b"\x1b[200~\x1b[201~", 4096),
        [Paste(String::new())],
    );
    let mut e = Editor::new(24, 80, Default::default());
    e.update(Truncated("abc".into()));
    t.eq(2466, e.doc().buffer.line(0), "abc");
    t.ok(2467, e.status.contains("too large"));
    pixel_probe(t);
    for (id, seq, want) in [
        (3330, b"\x1b[102;6u".as_slice(), Key::CtrlShift('f')),
        (3331, b"\x1b[104;6u", Key::CtrlShift('h')),
        (3332, b"\x1b[102;5u", Key::Ctrl('f')),
    ] {
        t.eq(id, packet(seq, 64), [want]);
    }
}

fn pixel_probe(t: &mut Checks) {
    use crate::caps::Caps;
    let reply = |n| Key::Reply(format!("[?1016;{n}$y"));
    t.eq(5722, packet(b"\x1b[?1016;2$y", 64), [reply(2)]);
    for (i, (n, supported)) in [(2, true), (0, false), (1, true), (4, false), (3, false)]
        .into_iter()
        .enumerate()
    {
        let mut c = Caps::default();
        c.receive(&format!("[?1016;{n}$y"));
        t.eq(5723 + i, c.pixel_mode.is_some(), supported);
    }
    let mut c = Caps::default();
    c.receive("[?1016;2$y");
    c.receive("[?1016;4$y");
    t.eq(5728, c.pixel_mode, None);
    let mut c = Caps::default();
    c.receive("[?2026;2$y");
    t.eq(5729, format!("{c:?}"), format!("{:?}", Caps::default()));
    t.eq(
        5730,
        packet(b"\x1b\x1b[?1016;1$y", 64),
        [Key::Esc, reply(1)],
    );
    t.ok(
        5731,
        matches!(&packet(b"\x1b[<0;101;41M",64)[..],[Key::Mouse(m)] if m.x==100&&m.y==40),
    );
}
