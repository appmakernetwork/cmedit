use super::Checks;
use crate::vt::graphics::{Picture, decode_sixel};

const BG: [u8; 4] = [10, 20, 30, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn dec(s: &str) -> Option<Picture> {
    decode_sixel(s.as_bytes(), BG, 4_000_000)
}
fn size(p: &Picture) -> (usize, usize) {
    (p.width, p.height)
}
fn pixel(p: &Picture, x: usize, y: usize) -> [u8; 4] {
    let start = 4 * (p.width * y + x);
    p.rgba[start..start + 4].try_into().unwrap()
}

pub(super) fn run(t: &mut Checks) {
    let tiny = dec("\"1;1;3;6#1;2;100;0;0#1~@$#2;2;0;0;100#2?}").unwrap();
    t.eq(7059, size(&tiny), (3, 6));
    let expected = (0..6)
        .flat_map(|y| [RED, if y == 0 { RED } else { BLUE }, BG])
        .flatten()
        .collect::<Vec<_>>();
    t.eq(7060, &tiny.rgba, &expected);
    t.eq(7061, tiny.rgba.len(), 4 * tiny.width * tiny.height);
    let rep = dec("#1;2;100;0;0!5~").unwrap();
    t.eq(7062, size(&rep), (5, 6));
    t.ok(7063, rep.rgba.as_chunks::<4>().0.iter().all(|p| *p == RED));
    for (id, s, w, h) in [
        (7064, "#1!0~!~", 2, 6),
        (7065, "!3?~", 4, 6),
        (7066, "~~!5$~", 2, 6),
        (7067, "~-~", 1, 12),
        (7068, "~-@", 1, 7),
        (7069, "A", 1, 2),
        (7070, "~-", 1, 6),
        (7071, "~~~-~", 3, 12),
        (7074, "~\r\n\t~\x07~", 3, 6),
        (7075, "~ %&'()*+,./:<=>~", 2, 6),
        (7100, "\"1;1;1;1!4~", 4, 6),
        (7101, "\"1;1;7~", 7, 6),
        (7102, "\"2;1;3;4~", 3, 6),
    ] {
        t.eq(id, dec(s).as_ref().map(size), Some((w, h)))
    }
    let o = dec("#1;2;100;0;0~~$#2;2;0;100;0~").unwrap();
    t.eq(7072, (pixel(&o, 0, 3), pixel(&o, 1, 3)), (GREEN, RED));
    let b = dec("#1;2;100;0;0~-#2;2;0;0;100@").unwrap();
    t.eq(7073, (pixel(&b, 0, 5), pixel(&b, 0, 6)), (RED, BLUE));

    let r2 = [204, 33, 33, 255];
    let black = [0, 0, 0, 255];
    for (i, (s, want)) in [
        ("#3;1;120;50;100~", RED),
        ("#3;1;240;50;100~", GREEN),
        ("#3;1;0;50;100~", BLUE),
        ("#3;1;360;50;100~", BLUE),
        ("#3;1;180;50;100~", [255, 255, 0, 255]),
        ("#3;1;60;50;100~", [255, 0, 255, 255]),
        ("#3;1;77;100;40~", [255; 4]),
        ("#3;1;77;0;40~", black),
        ("#3;1;200;20;0~", [51, 51, 51, 255]),
        ("#7;2;0;50;100~", [0, 128, 255, 255]),
        ("#7;2;250;0;0~", RED),
        ("#2~", r2),
        ("#15~", [204, 204, 204, 255]),
        ("~", black),
        ("#40~", black),
        ("#9;2;100;0;0~", RED),
        ("#2;2~", r2),
        ("#2;7;1;2;3~", r2),
        ("#1026~", r2),
        ("#99999999999999;2;100;0;0~", RED),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(7076 + i, dec(s).map(|p| pixel(&p, 0, 0)), Some(want));
    }
    let p = dec("#5;2;100;0;0~#5;2;0;100;0~").unwrap();
    t.eq(7096, (pixel(&p, 0, 0), pixel(&p, 1, 0)), (RED, GREEN));
    let p = dec("\"1;1;10;20#1;2;100;0;0~").unwrap();
    t.eq(7097, size(&p), (10, 20));
    t.eq(7098, (pixel(&p, 5, 15), pixel(&p, 0, 0)), (BG, RED));
    t.ok(
        7099,
        dec("\"1;1;4;3").is_some_and(|p| size(&p) == (4, 3) && p.rgba == BG.repeat(12)),
    );
    let s = "\"1;1;2;6#1;2;100;0;0@";
    let a = decode_sixel(s.as_bytes(), [0; 4], 4_000_000).unwrap();
    t.eq(7103, pixel(&a, 0, 0), RED);
    t.eq(7104, pixel(&a, 0, 1), [0; 4]);
    t.eq(7105, pixel(&a, 1, 3), [0; 4]);
    let b = dec(s).unwrap();
    t.eq(7106, (pixel(&b, 0, 1), pixel(&b, 1, 3)), (BG, BG));

    for (id, s) in [
        (7107, ""),
        (7108, "\r\n\r\n"),
        (7109, "!5?"),
        (7110, "\"1;1;0;0"),
        (7111, "!999999999~"),
        (7112, &format!("!{}~", "9".repeat(5000))),
        (7113, "~!10000~"),
        (7115, "\"1;1;99999;99999~"),
        (7116, "\"1;1;5000;5000~"),
        (7119, &format!("{}~", "-".repeat(2000))),
        (7120, &"-".repeat(100000)),
    ] {
        t.ok(id, dec(s).is_none())
    }
    t.eq(
        7114,
        decode_sixel(b"!10000~", BG, 100_000_000).as_ref().map(size),
        Some((10000, 6)),
    );
    t.ok(7117, decode_sixel(b"!20~", BG, 100).is_none());
    t.eq(
        7118,
        decode_sixel(b"!20~", BG, 120).as_ref().map(size),
        Some((20, 6)),
    );
    let overdraw = format!("\"1;1;10000;6{}", "!10000~$".repeat(200000));
    t.ok(
        7121,
        decode_sixel(overdraw.as_bytes(), BG, 100_000_000).is_none(),
    );
    t.eq(
        7122,
        dec(&"!50~$".repeat(8)).as_ref().map(size),
        Some((50, 6)),
    );
    let alphabet = b"0123456789;;;!!##$-\"~?@A_^`ab\r\n\x1b";
    t.ok(
        7123,
        (1..=300u32).all(|seed| {
            let mut state = seed;
            let data = (0..50 + seed * 7)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    alphabet[((state >> 16) & 0x7fff) as usize % alphabet.len()]
                })
                .collect::<Vec<_>>();
            let bg = if seed % 2 == 0 { BG } else { [0; 4] };
            decode_sixel(&data, bg, 1_000_000).is_none_or(|p| {
                p.width <= 10000
                    && p.height <= 10000
                    && p.width * p.height <= 1_000_000
                    && p.rgba.len() == p.width * p.height * 4
            })
        }),
    );
    let packet = include_bytes!("../fixtures/vt/pal.six").as_slice();
    let body = packet.splitn(2, |&c| c == b'q').nth(1).unwrap();
    let p = decode_sixel(body.strip_suffix(b"\x1b\\").unwrap_or(body), BG, 4_000_000).unwrap();
    let img = crate::formats::image::read(include_bytes!("../fixtures/vt/pal.png")).unwrap();
    t.ok(
        7124,
        size(&p) == (37, 23) && size(&p) == (img.width, img.height),
    );
    t.eq(7125, p.rgba, img.pixels.as_flattened());
}
