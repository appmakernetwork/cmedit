//! VtGfxSpec. Only the child-side emulator sees control bytes. No
//! graphics packet or file reference reaches a real terminal or the OS.
use super::{Picture, Region, Vt};
use crate::{
    dialog::Rect,
    encoding::{base64, decode64},
    formats::inflate::original::compress,
    original::{
        Checks,
        encode::{png, solid},
    },
    vt::{Event, text},
};
fn term() -> Vt {
    let mut v = Vt::new(10, 40, 100);
    v.set_host(Some((10, 20)), true);
    v
}
fn feed(v: &mut Vt, s: &str) -> Vec<String> {
    v.feed(s.as_bytes())
        .into_iter()
        .filter_map(|e| {
            if let Event::Reply(b) = e {
                Some(String::from_utf8(b).unwrap())
            } else {
                None
            }
        })
        .collect()
}
fn sent(s: &str) -> Vt {
    let mut v = term();
    feed(&mut v, s);
    v
}
fn encoded(b: &[u8]) -> String {
    let mut s = String::new();
    base64(b, &mut s);
    s
}
fn kitty(keys: &str, pay: &str) -> String {
    format!("\x1b_G{keys};{pay}\x1b\\")
}
fn put(keys: &str, bytes: &[u8]) -> String {
    kitty(keys, &encoded(bytes))
}
fn cmd(keys: &str) -> String {
    kitty(keys, "")
}
fn has(v: &Vt, id: u32) -> bool {
    v.pictures.ids.contains_key(&id)
}
fn tops(v: &Vt) -> Vec<isize> {
    v.pictures(0).iter().map(|p| p.top).collect()
}
fn only(v: &Vt, bytes: &[u8]) -> bool {
    matches!(v.pictures(0).as_slice(),[p] if p.picture.rgba==bytes)
}
fn parser(t: &mut Checks) {
    // Rust consumes DCS/APC directly. Check the incremental buffer
    // before termination and that ST returns control to the text parser.
    for (id, fragments, kind, expect) in [
        (7386, vec!["\x1bPq#0!3~"], b'P', "q#0!3~"),
        (7387, vec!["\x1b_Ga=q;AAAA"], b'_', "Ga=q;AAAA"),
        (
            7388,
            vec!["\x1bP1;", "1q\"1;1", ";2;2#0~-~"],
            b'P',
            "1;1q\"1;1;2;2#0~-~",
        ),
        (7389, vec!["\x1bPq\x07~"], b'P', "q\x07~"),
    ] {
        let mut v = term();
        for chunk in fragments {
            feed(&mut v, chunk);
        }
        let right = v.pending_string() == Some((kind, expect.as_bytes()));
        v.feed(b"\x1b");
        v.feed(b"\\");
        t.ok(
            id,
            right && v.pending_string().is_none() && text(&v.view(0, 0)).is_empty(),
        );
    }
    let mut v = sent("\x1b_Gx");
    let right = v.pending_string() == Some((b'_', b"Gx".as_slice()));
    feed(&mut v, "\u{9c}A");
    t.ok(7390, right && text(&v.view(0, 0)) == "A");
    let v = sent("\x1bPq~\x18X");
    t.ok(7391, text(&v.view(0, 0)) == "X" && v.pictures(0).is_empty());
    t.eq(
        7392,
        text(&sent("\x1bXabc\x1b\\\x1b^def\x1b\\Z").view(0, 0)),
        "Z",
    );
    let mut v = sent("\x1bPq");
    let bytes = vec![b'~'; 32 * 1024 * 1024 + 10];
    v.feed(&bytes[..1000000]);
    v.feed(&bytes[1000000..]);
    let dropped = v.pending_string() == Some((0, &[][..]));
    v.feed(b"\x1b\\X");
    t.ok(
        7393,
        dropped && text(&v.view(0, 0)) == "X" && v.pictures(0).is_empty(),
    );
}
fn queries(t: &mut Checks) {
    let plain = || Vt::new(10, 40, 100);
    for (id, query, expected) in [
        (7394, "[c", "[?62;22c"),
        (7395, "[c", "[?62;4;22c"),
        (7396, "[c", "[?62;22c"),
        (7397, "[16t", ""),
        (7398, "[16t", "[6;20;10t"),
        (7399, "[14t", "[4;200;400t"),
        (7400, "[14t", "[4;160;320t"),
        (7401, "[?1;1S", "[?1;0;1024S"),
        (7402, "[?2;1S", "[?2;0;400;200S"),
        (7403, "[?1;1S", ""),
        (7404, "[?1016$p", "[?1016;0$y"),
        (7405, "[?1016$p", "[?1016;2$y"),
        (7409, "[2;5r\x1bP$qr\x1b\\", "P1$r2;5r\x1b\\"),
        (7410, "[5 q\x1bP$q q\x1b\\", "P1$r5 q\x1b\\"),
        (7411, "P$qzz\x1b\\", "P0$r\x1b\\"),
    ] {
        let mut v = if matches!(id, 7394 | 7397 | 7403 | 7404) {
            plain()
        } else {
            term()
        };
        if id == 7396 {
            v.set_host(None, true)
        }
        if id == 7400 {
            v.set_host(Some((8, 16)), false)
        }
        t.eq(
            id,
            feed(&mut v, &format!("\x1b{query}")),
            if expected.is_empty() {
                vec![]
            } else {
                vec![format!("\x1b{expected}")]
            },
        );
    }
    t.eq(
        7406,
        [plain(), term()].map(|mut v| {
            v.feed(b"\x1b[?1006h\x1b[?1016h");
            v.modes.mouse_encoding
        }),
        [1006, 1016],
    );
    t.eq(7407, sent("\x1b[?1016h\x1b[?1016l").modes.mouse_encoding, 0);
    t.eq(
        7408,
        feed(&mut term(), "\x1b[?80h\x1b[?80$p\x1b[?8452$p"),
        ["\x1b[?80;1$y", "\x1b[?8452;2$y"],
    );
    let mut c = crate::caps::Caps::default();
    c.receive("P>|cmedit(0046)");
    t.ok(7412, c.undercurl);
    let mut v = sent(&put(
        "a=T,f=32,s=10,v=20,i=1",
        &[255, 0, 0, 255].repeat(200),
    ));
    v.set_host(Some((10, 20)), false);
    t.ok(7413, tops(&v).is_empty());
    let query = put("i=31,s=1,v=1,a=q,t=d,f=32", &[0; 4]);
    t.eq(7414, feed(&mut term(), &query), ["\x1b_Gi=31;OK\x1b\\"]);
    t.ok(7415, feed(&mut plain(), &query).is_empty());
    t.ok(7416,matches!(feed(&mut term(),&put("i=32,s=1,v=1,a=q,t=s,f=32",b"/x")).as_slice(),[r] if r.contains("i=32;EINVAL")));
    t.eq(
        7417,
        feed(
            &mut term(),
            &put("i=33,s=1,v=1,a=q,t=d,f=32,o=z", &compress(&[1, 2, 3, 4])),
        ),
        ["\x1b_Gi=33;OK\x1b\\"],
    );
    t.ok(
        7418,
        feed(&mut term(), &put("s=1,v=1,a=q,f=32", &[0; 4])).is_empty(),
    );
    t.ok(
        7419,
        feed(&mut term(), &put("i=9,s=1,v=1,a=q,t=f,q=2", &[0; 4])).is_empty(),
    );
    for (id, side, error) in [(7420, 4, "ENODATA"), (7421, 5000, "EFBIG")] {
        t.ok(id,matches!(feed(&mut term(),&put(&format!("i=9,s={side},v={side},a=q,f=32"),&[0;4])).as_slice(),[r] if r.contains(error)));
    }
}
fn places(t: &mut Checks) {
    let red = [255, 0, 0, 255].repeat(20 * 40);
    let first = "ab".to_string() + &put("a=T,f=32,s=20,v=40,i=7", &red);
    let mut v = term();
    let reply = feed(&mut v, &first);
    let p = v.pictures(0);
    t.ok(7422,matches!(p.as_slice(),[a] if (a.top,a.place.col,a.place.region.cols,a.place.region.rows,a.place.sixel)==(0,2,2,2,false)));
    t.eq(7423, v.cursor(), Some((1, 4)));
    t.eq(7424, reply, ["\x1b_Gi=7;OK\x1b\\"]);
    t.ok(7425,matches!(p.as_slice(),[a] if (0..2).all(|x|(0..2).all(|y|[true,false].into_iter().all(|lo|a.half(x,y,lo)==Some(0xff0000))))));
    t.eq(
        7426,
        sent(&put("a=T,f=32,s=20,v=40,i=7,C=1", &red)).cursor(),
        Some((0, 0)),
    );
    for (id, s, n) in [
        (7427, "\rxxxxxx\r\nyyyyy", 1),
        (7428, "\x1b[2J", 0),
        (7429, "\x1b[H\x1b[2K", 1),
    ] {
        t.eq(id, tops(&sent(&format!("{first}{s}"))).len(), n);
    }
    let store = put("a=t,f=32,s=20,v=40,i=9", &red);
    let mut v = term();
    t.ok(
        7430,
        feed(&mut v, &store) == ["\x1b_Gi=9;OK\x1b\\"] && tops(&v).is_empty(),
    );
    let moved = |pos: &str, p| format!("\x1b[{pos}H{}", cmd(&format!("a=p,i=9,p={p}")));
    let fourth = store + &moved("3;5", 3);
    t.ok(7431,matches!(sent(&fourth).pictures(0).as_slice(),[p] if (p.top,p.place.col,p.place.pid)==(2,4,3)));
    t.ok(
        7432,
        matches!(feed(&mut v,&cmd("a=p,i=99")).as_slice(),[s] if s.contains("ENOENT")),
    );
    let fifth = fourth + &moved("6;1", 3);
    t.ok(
        7433,
        matches!(sent(&fifth).pictures(0).as_slice(),[p] if p.top==5&&p.place.col==0),
    );
    let sixth = fifth.clone() + &cmd("a=p,i=9,p=4");
    t.eq(7434, tops(&sent(&sixth)).len(), 2);
    let after = |s: &str| sent(&format!("{sixth}{}", cmd(s)));
    for (id, s, keep) in [(7435, "a=d,d=i,i=9", true), (7436, "a=d,d=I,i=9", false)] {
        let v = after(s);
        t.eq(id, (tops(&v).len(), has(&v, 9)), (0, keep))
    }
    t.eq(
        7437,
        after("a=d,d=i,i=9,p=4")
            .pictures(0)
            .iter()
            .map(|p| p.place.pid)
            .collect::<Vec<_>>(),
        [3],
    );
    t.ok(7438, tops(&after("a=d")).is_empty());
    let clear = format!("{sixth}\x1b[2J\x1b[3J");
    let cleared = |tail: &str| sent(&format!("{clear}{tail}"));
    let v = cleared("");
    t.ok(7439, tops(&v).is_empty() && has(&v, 9));
    t.ok(7440, has(&cleared(&cmd("a=d,d=a")), 9));
    t.ok(7441, !has(&cleared(&cmd("a=d,d=A")), 9));
    let pixel = |id| put(&format!("a=t,f=32,s=1,v=1,i={id}"), &[1, 2, 3, 255]);
    let v = cleared(&(pixel(21) + &cmd("a=p,i=21") + &cmd("a=d,d=Z,z=5")));
    t.ok(7442, has(&v, 21) && !has(&v, 9));
    let v = cleared(&(pixel(22) + &cmd("a=d,d=I,i=22")));
    t.ok(7443, !has(&v, 22) && has(&v, 9));
    let v = sent(
        &(1..=1044)
            .map(|i| put(&format!("a=t,f=32,s=1,v=1,q=2,i={i}"), &[1, 2, 3, 255]))
            .collect::<String>(),
    );
    t.eq(
        7444,
        [1, 20, 21, 1044].map(|id| has(&v, id)),
        [false, false, true, true],
    );
    t.ok(
        7445,
        tops(&sent(&format!("{fifth}{}", cmd("a=d,d=p,x=1,y=6")))).is_empty(),
    );
    t.eq(
        7446,
        tops(&sent(
            &(fifth + &cmd("a=p,i=9,p=5,z=-3") + &cmd("a=d,d=z,z=-3")),
        ))
        .len(),
        1,
    );
    t.ok(7447,matches!(feed(&mut term(),&put("a=t,f=32,s=1,v=1,I=42",&[0;4])).as_slice(),[s] if s.starts_with("\x1b_Gi=")&&s.contains("I=42;OK")));
    let v = sent(&(first + &"\r\n".repeat(12)));
    t.ok(7460, tops(&v).is_empty());
    t.ok(7461, matches!(v.pictures(12).as_slice(),[p] if p.top==0));
    let alt = format!("\x1b[?1049h{}", put("a=T,f=32,s=20,v=40,i=14", &red));
    t.ok(
        7462,
        matches!(sent(&alt).pictures(0).as_slice(),[p] if p.top==0&&p.place.anchor.alt),
    );
    t.ok(7463, tops(&sent(&format!("{alt}\x1b[?1049l"))).is_empty());
    t.ok(
        7464,
        tops(&sent(&format!("{alt}\x1b[3;1H\x1b[3;1H\x1b[2S"))).is_empty(),
    );
    t.eq(
        7465,
        tops(&sent(&format!(
            "\x1b[?1049h\x1b[5;1H{}\x1b[2S",
            put("a=T,f=32,s=20,v=40,i=14,C=1", &red)
        ))),
        [2],
    );
    t.eq(
        7466,
        tops(&sent(&format!(
            "\x1b[4;8r\x1b[5;1H{}\x1b[8;1H\n",
            put("a=T,f=32,s=20,v=40,i=15,C=1", &red)
        ))),
        [3],
    );
    let v = sent(&(sixth + "\x1bc"));
    t.ok(7467, tops(&v).is_empty() && !has(&v, 9));
}
pub(crate) fn run(t: &mut Checks) {
    parser(t);
    queries(t);
    places(t);
    chunks(t);
    geometry(t);
    sixels(t);
    pieces(t);
    hostile(t);
    scroll(t);
}

use crate::render::original_frames::sixel;
fn chunks(t: &mut Checks) {
    let raw = [0, 0, 255, 255].repeat(800);
    let s = encoded(&raw);
    let (a, rest) = s.split_at(4096);
    let (b, c) = rest.split_at(4096.min(rest.len()));
    let first = kitty("a=T,f=32,s=20,v=40,i=11,m=1", a);
    let v = sent(&format!("{first}{}{}", kitty("m=1", b), kitty("m=0", c)));
    t.ok(7448, only(&v, &raw));
    let mut v = term();
    let start = feed(&mut v, &first);
    t.ok(
        7449,
        start.is_empty() && feed(&mut v, &kitty("m=0", rest)) == ["\x1b_Gi=11;OK\x1b\\"],
    );
    let raw = [9, 8, 7, 255].repeat(9);
    t.ok(
        7450,
        only(
            &sent(&(put("a=T,f=32,s=3,v=3,i=13,m=1", &raw[..16]) + &put("m=0", &raw[16..]))),
            &raw,
        ),
    );
    let mut v = sent(&kitty("a=T,f=32,s=20,v=40,i=14,m=1", a));
    let bad = feed(&mut v, &kitty("m=1", "!!!!"));
    let last = feed(&mut v, &kitty("m=0", c));
    t.ok(
        7451,
        bad.is_empty()
            && last == ["\x1b_Gi=14;EINVAL:bad base64 data\x1b\\"]
            && tops(&v).is_empty(),
    );
    feed(&mut v, &put("a=T,f=32,s=1,v=1,i=15", &[0; 4]));
    t.eq(7452, tops(&v).len(), 1);
    let mut v = sent(&put("a=t,t=f,f=32,s=1,v=1,i=16,m=1", b"/etc/passwd"));
    t.eq(
        7453,
        feed(&mut v, &kitty("m=0", "AAAA")),
        ["\x1b_Gi=16;EINVAL:unsupported transmission medium\x1b\\"],
    );
    t.ok(
        7454,
        (0..=300).all(|n| {
            let b = (0..n).map(|i| (i * 37 + 11) as u8).collect::<Vec<_>>();
            decode64(&encoded(&b)) == Some(b)
        }),
    );
    t.ok(
        7455,
        decode64("QUJDRA").as_deref() == Some(&b"ABCD"[..])
            && decode64("QUI").as_deref() == Some(&b"AB"[..]),
    );
    t.ok(
        7456,
        ["Q", "QUJ=D", "QU\nJD", "QU*D", "QUJDR"]
            .iter()
            .all(|s| decode64(s).is_none()),
    );
    t.ok(
        7457,
        only(
            &sent(&put("a=T,f=24,s=2,v=2,i=12", &[10, 20, 30].repeat(4))),
            &[10, 20, 30, 255].repeat(4),
        ),
    );
    let img = png(&solid(3, 2, [0, 200, 0, 255]));
    t.ok(7458,matches!(sent(&put("a=T,f=100,i=13",&img)).pictures(0).as_slice(),[p] if (p.picture.width,p.picture.height)==(3,2)));
    t.ok(7459,matches!(feed(&mut term(),&put("a=T,f=100,i=13",b"GIF89a....")).as_slice(),[s] if s.contains("EBADPNG")));
}
fn rect(x: usize, y: usize, w: usize, h: usize) -> Rect {
    Rect { x, y, w, h }
}
fn geometry(t: &mut Checks) {
    let p = Picture::new(25, 30, vec![0; 25 * 30 * 4]);
    let native = Rect::default();
    let region = |src, off, size| Region::new(&p, src, off, size, (10, 20));
    let a = region(native, (0, 0), (0, 0)).unwrap();
    t.eq(
        7468,
        (a.src, a.offset, (a.cols, a.rows), a.scaled),
        (rect(0, 0, 25, 30), (0, 0), (3, 2), false),
    );
    let b = region(native, (6, 15), (0, 0)).unwrap();
    t.eq(7469, (b.offset, b.cols, b.rows), ((6, 15), 4, 3));
    // Send the negative y offset through the wire parser (Region takes usize).
    let v = sent(&put("a=T,f=32,s=25,v=30,X=99,Y=-4", &p.rgba));
    t.eq(
        7470,
        v.pictures(0).first().map(|p| p.place.region.offset),
        Some((9, 0)),
    );
    let stretch = region(native, (0, 0), (5, 7)).unwrap();
    t.eq(
        7471,
        (stretch.cols, stretch.rows, stretch.scaled),
        (5, 7, true),
    );
    let auto = region(native, (0, 0), (5, 0)).unwrap();
    t.eq(7472, (auto.cols, auto.rows), (5, 3));
    t.eq(
        7473,
        region(rect(20, 10, 100, 0), (0, 0), (0, 0)).unwrap().src,
        rect(20, 10, 5, 20),
    );
    t.ok(7474, region(rect(25, 0, 0, 0), (0, 0), (0, 0)).is_none());
}
fn sixels(t: &mut Checks) {
    let six = sixel(20, 40, [0, 255, 0, 255]);
    let s1 = format!("ab{six}");
    let v = sent(&s1);
    let pics = v.pictures(0);
    t.ok(7475,matches!(pics.as_slice(),[p] if (p.top,p.place.sixel,p.place.col,p.place.region.cols,p.place.region.rows)==(0,true,2,2,2)));
    t.eq(7476, v.cursor(), Some((2, 0)));
    t.ok(7477,matches!(pics.as_slice(),[p] if p.picture.width==20&&p.picture.height==40&&p.picture.rgba.starts_with(&[0,255,0,255])));
    let mut plain = Vt::new(10, 40, 100);
    feed(&mut plain, &six);
    t.ok(7478, tops(&plain).is_empty());
    t.eq(
        7479,
        sent(&format!("\x1b[?8452hab{six}")).cursor(),
        Some((1, 4)),
    );
    let v = sent(&format!("\x1b[?80h\x1b[5;5H{six}"));
    t.ok(
        7480,
        v.cursor() == Some((4, 4))
            && matches!(v.pictures(0).as_slice(),[p] if (p.top,p.place.col)==(0,0)),
    );
    for (id, s, expected) in [
        (7481, "\x1b[1;3HX", vec![0]),
        (7482, "\x1b[2;1H\x1b[K", vec![2, 3]),
    ] {
        let v = sent(&format!("{s1}{s}"));
        let erased = v.pictures(0).first().map(|p| {
            (0..4)
                .filter(|i| p.place.erased(i % 2, i / 2))
                .collect::<Vec<_>>()
        });
        t.eq(id, erased, Some(expected))
    }
    t.ok(
        7483,
        tops(&sent(&format!("{s1}\x1b[1;1H\x1b[K\x1b[2;1H\x1b[K"))).is_empty(),
    );
    t.ok(7484, tops(&sent(&format!("{s1}\x1b[2J"))).is_empty());
    let mut v = sent(&sixel(10, 280, [9, 9, 9, 255]));
    t.ok(
        7485,
        v.cursor() == Some((9, 0))
            && matches!(v.pictures(5).as_slice(),[p] if p.top==0&&p.place.region.rows==14),
    );
    feed(&mut v, &"\n".repeat(200));
    t.ok(7486, v.pictures(100).is_empty());
    let v = sent("\x1bP0;1;0q\"1;1;4;6#1;2;100;0;0#1!4~\x1b\\");
    t.ok(7487,matches!(v.pictures(0).as_slice(),[p] if p.picture.width==4&&p.picture.height==6&&p.picture.rgba[3]==255));
    let osc = |s: &str| {
        let mut v = Vt::new(5, 20, 100);
        feed(&mut v, s);
        v
    };
    let orange = "\x1b]12;#ff8000\x07";
    t.eq(7488, osc(orange).cursor_color(), Some([255, 128, 0]));
    t.eq(
        7489,
        osc("\x1b]12;rgb:00/80/ff\x1b\\").cursor_color(),
        Some([0, 128, 255]),
    );
    t.eq(
        7490,
        osc(&format!("{orange}\x1b]112\x07")).cursor_color(),
        None,
    );
    t.eq(
        7491,
        feed(&mut osc(orange), "\x1b]12;?\x07"),
        ["\x1b]12;rgb:ffff/8080/0000\x07"],
    );
    t.eq(7492, osc("\x1b]22;pointer\x07").pointer(), Some("pointer"));
    t.eq(7493, osc("\x1b]22;a b\x07").pointer(), None);
    t.eq(7494, osc("\x1b]22;text\x07\x1b]22;\x07").pointer(), None);
    t.eq(7538, tops(&sent(&six)).len(), 1);
    for (i, action) in [
        "a=d,d=i",
        "a=d,d=I",
        "a=d,d=r,x=0,y=5",
        "a=d,d=n",
        "a=d,d=a",
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(
            7539 + i,
            tops(&sent(&format!("{six}{}", cmd(action)))).len(),
            usize::from(i < 4),
        )
    }
}
fn pieces(t: &mut Checks) {
    use super::{Anchor, Piece, Place, Visible};
    let up = put("a=T,f=32,s=1,v=1,i=30,c=40,r=20", &[0, 0, 255, 255]);
    let v = sent(&up);
    t.ok(7495,matches!(v.pictures(0).as_slice(),[p] if [0,7,19].into_iter().all(|y|[0,13,39].into_iter().all(|x|[false,true].into_iter().all(|lo|p.half(x,y,lo)==Some(255))))));
    let many = (1..=50)
        .map(|i| cmd(&format!("a=p,i=30,C=1,q=2,c=10,r=6,p={i}")))
        .collect::<String>();
    let mut v = Vt::new(6, 10, 100);
    v.set_host(Some((10, 20)), true);
    feed(&mut v, &format!("{up}\x1b[H{many}"));
    let seen = v
        .pictures(0)
        .iter()
        .map(|p| (p.top, p.place.col, p.place.pid))
        .collect::<Vec<_>>();
    t.eq(
        7496,
        (v.pictures.places.len(), seen),
        (51, vec![(0, 0, 49), (0, 0, 50)]),
    );
    let free = v
        .pictures
        .places
        .iter()
        .filter(|pl| {
            let p = Visible {
                top: 100,
                place: pl,
                picture: &v.pictures.images[&pl.image],
            };
            let b = p.bounds((10, 6));
            b.w * b.h == 0
        })
        .count();
    t.eq(7497, free, 51);
    let img = Picture::new(25, 30, vec![0; 25 * 30 * 4]);
    let r = Region::new(&img, Rect::default(), (0, 0), (0, 0), (10, 20)).unwrap();
    let mut pl = Place::new(
        1,
        Anchor {
            alt: false,
            line: 0,
        },
        2,
        r,
        true,
    );
    let get = |pl: &Place, top, cols, cell| {
        let mut out = vec![];
        Visible {
            top,
            place: pl,
            picture: &img,
        }
        .pieces(cell, (cols, 10), |p| {
            out.push(p);
            true
        });
        out
    };
    let part = |cells, src, dest, native| Piece {
        cells,
        src,
        dest,
        native,
        offset: (0, 0),
    };
    t.eq(
        7498,
        get(&pl, 1, 40, (10, 20)),
        [part(rect(2, 1, 3, 2), rect(0, 0, 25, 30), (25, 30), true)],
    );
    t.eq(
        7499,
        get(&pl, -1, 4, (10, 20)),
        [part(rect(2, 0, 2, 1), rect(0, 20, 20, 10), (20, 10), true)],
    );
    t.eq(
        7501,
        get(&pl, 0, 40, (20, 40)),
        [part(rect(2, 0, 3, 2), rect(0, 0, 25, 30), (50, 60), false)],
    );
    pl.erase(pl.anchor, 3, 4);
    t.eq(
        7500,
        get(&pl, 0, 40, (10, 20)),
        [
            part(rect(2, 0, 1, 1), rect(0, 0, 10, 20), (10, 20), true),
            part(rect(4, 0, 1, 1), rect(20, 0, 5, 20), (5, 20), true),
            part(rect(2, 1, 3, 1), rect(0, 20, 25, 10), (25, 10), true),
        ],
    );
    let img = Picture::new(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    let p = part(rect(0, 0, 1, 1), rect(0, 0, 2, 1), (2, 1), true);
    let pixels = (0..4)
        .flat_map(|i| p.sample(&img, i % 2, i / 2))
        .collect::<Vec<_>>();
    t.eq(
        7502,
        pixels,
        [255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0],
    );
}

fn hostile(t: &mut Checks) {
    let streams = [
        kitty("a=T,f=32,s=-5,v=3,i=1", "AAAA"),
        kitty("a=T,f=32,s=99999999999,v=99999999999,i=1", "AAAA"),
        put("a=T,f=32,s=1,v=1,i=1,c=999999,r=999999", &[1; 4]),
        put("a=T,f=32,s=1,v=1,i=1,x=-5,y=-5,w=-1,h=-1", &[1; 4]),
        kitty("a=T,f=32,s=2,v=2,o=z,i=1", "!!!!"),
        put("a=T,f=32,s=2,v=2,o=z,i=1", b"not zlib at all"),
        put("a=T,f=100,i=1", b"\x89PNG\r\n\x1a\nbroken"),
        cmd("a=d,d=r,x=5,y=1"),
        cmd("a=p"),
        kitty("=====,,,;;;", "%%%"),
        kitty("a=T,m=1,i=4,f=32,s=1,v=1", "AA") + "plain text in between" + &kitty("m=0", "AA"),
        "\x1bP9;9;9q\"0;0;0;0#99999;2;999;999;999!99999999~$-$-~\x1b\\".into(),
        "\x1bPq!2147483647~\x1b\\".into(),
        "\x1bP$q\x1b\\".into(),
        format!("\x1b]12;rgb:zz/zz/zz\x07\x1b]22;{}\x07", "a".repeat(5000)),
    ];
    for (i, s) in streams.iter().enumerate() {
        t.ok(
            7503 + i,
            std::panic::catch_unwind(|| {
                let mut v = term();
                let n = v.feed(s.as_bytes()).len();
                n + v.pictures(0).len() + (0..10).map(|y| text(&v.view(0, y)).len()).sum::<usize>()
            })
            .is_ok(),
        );
    }
    let many =
        sent(&(put("a=t,f=32,s=1,v=1,i=1", &[1, 1, 1, 255]) + &cmd("a=p,i=1,C=1").repeat(1500)));
    t.ok(
        7518,
        many.pictures.places.len() <= 1024 && many.pictures(0).len() <= 1024,
    );
    // Share the encoded input between all seven transmissions. Very large
    // stored pictures have to evict the first one under the 96 MiB cap.
    let large = encoded(&[1, 1, 1, 255].repeat(4096 * 1024));
    let mut v = term();
    for id in 1..=7 {
        feed(&mut v, &format!("\x1b_Ga=t,f=32,s=4096,v=1024,i={id};"));
        feed(&mut v, &large);
        feed(&mut v, "\x1b\\");
    }
    t.eq(7519, (1..=7).filter(|&i| has(&v, i)).count(), 6);
    t.ok(
        7520,
        feed(&mut v, &cmd("a=p,i=7,C=1"))
            .iter()
            .any(|s| s.contains("OK")),
    );
}

fn pic(row: usize, col: usize, height: usize, rgb: [u8; 4]) -> String {
    format!(
        "\x1b[{row};{col}H{}",
        put(
            &format!("a=T,f=32,s=10,v={},C=1", height * 20),
            &rgb.repeat(200 * height)
        )
    )
}
fn script(mut seed: usize) -> String {
    let mut next = || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345) % 2147483648;
        seed / 65536
    };
    let six = sixel(10, 40, [0, 9, 0, 255]);
    let mut out = String::new();
    for _ in 0..150 {
        let (a, b, c) = (next(), next(), next());
        let row = 1 + b % 10;
        out.push_str(&match a % 12 {
            0 => format!("\x1b[{}S", 1 + b % 3),
            1 => format!("\x1b[{}T", 1 + b % 3),
            2 => format!("\x1b[10;1H{}", "\n".repeat(1 + b % 4)),
            3 => "\x1b[1;1H\x1bM".into(),
            4 => format!("\x1b[{};{}r", 1 + b % 5, 3 + b % 5 + c % 5),
            5 => "\x1b[r".into(),
            6 => match b % 4 {
                0 => "\x1b[?1049h",
                1 => "\x1b[?1049l",
                _ => "\x1b[3;1H\n\n",
            }
            .into(),
            7 => pic(row, 1 + c % 30, 1 + c % 12, [5, 6, 7, 255]),
            8 => format!("\x1b[{row};1Hxyz"),
            9 => format!("\x1b[{row};1H{six}"),
            10 => format!("\x1b[{row};1H\x1b[K"),
            _ => format!("\x1b[{row};1H{}", "\n".repeat(1 + c % 3)),
        });
    }
    out
}
fn agree(s: &str, nonempty: bool) -> bool {
    let shape = |v: Vt| {
        let mut out = vec![];
        for back in [0, 5, 20] {
            for p in v.pictures(back) {
                let pl = p.place;
                out.push((
                    back,
                    p.top,
                    pl.anchor.line,
                    pl.region.rows,
                    pl.col,
                    pl.anchor.alt,
                ))
            }
        }
        out
    };
    let mut v = term();
    for c in s.as_bytes().chunks(1) {
        v.feed(c);
    }
    let whole = shape(sent(s));
    (!nonempty || !whole.is_empty()) && whole == shape(v)
}
fn scroll(t: &mut Checks) {
    let alt = format!(
        "\x1b[?1049h\x1b[3;1H{}\x1b[10;1H",
        put(
            "a=T,f=32,s=40,v=120,i=21,C=1",
            &[255, 0, 0, 255].repeat(4800)
        )
    );
    let region = format!(
        "\x1b[2;9r\x1b[3;1H{}\x1b[9;1H",
        put(
            "a=T,f=32,s=40,v=80,i=22,C=1",
            &[0, 0, 255, 255].repeat(3200)
        )
    );
    for (id, (s, n, expected)) in [
        (&alt, 0, vec![2]),
        (&alt, 3, vec![-1]),
        (&alt, 7, vec![-5]),
        (&alt, 8, vec![]),
        (&region, 0, vec![2]),
        (&region, 2, vec![0]),
        (&region, 5, vec![]),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(
            7523 + id,
            tops(&sent(&format!("{s}{}", "\n".repeat(n)))),
            expected,
        )
    }
    let pics = [(2, 1, 1), (4, 5, 3), (6, 9, 2), (9, 13, 5), (1, 17, 9)]
        .into_iter()
        .map(|(r, c, h)| pic(r, c, h, [1, 2, 3, 255]))
        .collect::<String>();
    let cmds = format!(
        "{pics}\x1b[3;8r\x1b[8;1H\n\n\n\x1b[2T\n\n\x1b[r\x1b[10;1H\n\n\x1b[?1049h{pics}\x1b[10;1H\n\n\n\n\x1b[4;7r\x1b[3S\x1b[1T\x1b[7;1H{}\x1b[?1049l\x1b[2;6r\x1b[6;1H\n\n\n\x1b[1T{}",
        "\n".repeat(6),
        "\n".repeat(9)
    );
    t.ok(7530, agree(&cmds, true));
    t.ok(7531, (1..=12).all(|n| agree(&script(n), false)));
    for (i, (r, h, pair, want)) in [
        (1, 1, "\x1b[S\x1b[T", vec![]),
        (10, 1, "\x1b[T\x1b[S", vec![]),
        (1, 3, "\x1b[2S\x1b[2T", vec![0]),
        (7, 2, "\x1b[T\x1b[S", vec![6]),
        (7, 2, "\x1b[2T\x1b[2S", vec![]),
    ]
    .into_iter()
    .enumerate()
    {
        let s = String::from(if i < 3 { "\x1b[?1049h" } else { "\x1b[3;8r" })
            + &pic(r, 1, h, [7, 7, 7, 255]);
        t.eq(
            7532 + i,
            [pair.len(), 1].map(|n| {
                let mut v = sent(&s);
                for chunk in pair.as_bytes().chunks(n) {
                    v.feed(chunk);
                }
                tops(&v)
            }),
            [want.clone(), want],
        );
    }
    t.eq(
        7537,
        [(23, "4294967295"), (24, "-4294967295")].map(|(id, z)| {
            let v = sent(&put(
                &format!("a=T,f=32,s=20,v=40,i={id},C=1,z={z}"),
                &[9, 9, 9, 255].repeat(800),
            ));
            v.pictures(0).first().map(|p| p.place.z)
        }),
        [Some(i32::MAX), Some(i32::MIN)],
    );
}
