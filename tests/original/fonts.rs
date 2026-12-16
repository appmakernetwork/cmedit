//! FontSpec. The synthetic fonts and pair tables come from the Haskell
//! fixture builders. Rust paths use ems, point down and express quadratic
//! segments as cubics. Convert expectations at that boundary only.
use super::{Face, Metrics, face_count, gpos::Pairs};
use crate::{
    original::Checks,
    vector::{
        Point,
        Verb::{self, *},
    },
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const TT: &[u8] = include_bytes!("../data/font/simple.ttf");
const TTC: &[u8] = include_bytes!("../data/font/collection.ttc");
const CFF: &[u8] = include_bytes!("../data/font/example.cff");
const CID: &[u8] = include_bytes!("../data/font/cid.cff");
const HOSTILE: &[u8] = include_bytes!("../data/font/bad.cff");
const PFA: &[u8] = include_bytes!("../data/font/example.pfa");
const HEX: &[u8] = include_bytes!("../data/font/hex.pfa");
const PFB: &[u8] = include_bytes!("../data/font/example.pfb");
const GPOS: &[u8] = include_bytes!("../data/font/pairs.gpos");

fn face(b: &[u8]) -> Face {
    Face::parse(b.into(), 0).expect("synthetic font")
}
fn point(x: f32, y: f32) -> Point {
    Point::new(x * 0.001, y * (-0.001))
}
fn square(x: f32, y: f32, w: f32, h: f32) -> [Verb; 5] {
    [
        Move(point(x, y)),
        Line(point(x + w, y)),
        Line(point(x + w, y + h)),
        Line(point(x, y + h)),
        Close,
    ]
}
fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 3. * f32::EPSILON * a.abs().max(b.abs()).max(1.)
}
fn same(a: &[Verb], b: &[Verb]) -> bool {
    let near = |x: Point, y: Point| close(x.x, y.x) && close(x.y, y.y);
    a.len() == b.len()
        && a.iter().zip(b).all(|(&u, &v)| match (u, v) {
            (Move(u), Move(v)) | (Line(u), Line(v)) => near(u, v),
            (Cubic(a, b, c), Cubic(x, y, z)) => near(a, x) && near(b, y) && near(c, z),
            (Close, Close) => true,
            _ => false,
        })
}
fn units(f: &Face, i: usize) -> f32 {
    f.advance(i) * 1000.
}
fn quadratic(start: Point, ctrl: Point, end: Point) -> Verb {
    Cubic(
        (start + ctrl * 2.) * (1. / 3.),
        (end + ctrl * 2.) * (1. / 3.),
        end,
    )
}
fn truetype(t: &mut Checks) {
    let f = face(TT);
    t.ok(
        4271,
        f.program.is_none() && f.count == 7 && f.units.recip() == 0.001,
    );
    t.eq(
        4272,
        (&*f.family, &*f.style, &*f.full_name),
        ("Test Sans", "Bold", "Test Sans Bold"),
    );
    t.ok(
        4273,
        f.bold && !f.italic && f.metrics.ascent == 0.8 && f.metrics.descent == -0.2,
    );
    t.ok(4274, same(&f.path(1).0, &square(0., 0., 500., 700.)));
    let a = point(125., 175.);
    let b = point(375., 175.);
    let c = point(375., 525.);
    let d = point(125., 525.);
    let e = point(600., 200.);
    t.ok(
        4275,
        same(
            &f.path(2).0,
            &[
                Move(a),
                quadratic(a, point(250., 0.), b),
                quadratic(b, point(500., 350.), c),
                quadratic(c, point(250., 700.), d),
                quadratic(d, point(0., 350.), a),
                Close,
                Move(e),
                quadratic(e, point(600., 0.), point(700., 100.)),
                Close,
            ],
        ),
    );
    let g = f.path(3);
    t.ok(
        4276,
        g.0.len() >= 6
            && same(&g.0[..5], &square(1000., -100., 250., 350.))
            && same(&g.0[5..6], &[Move(point(-185., 145.))]),
    );
    t.ok(
        4277,
        f.path(4)
            .0
            .get(5..)
            .is_some_and(|v| same(v, &square(500., 700., 500., 700.))),
    );
    t.ok(4278, (1..100).contains(&f.path(5).0.len()));
    let start = Instant::now();
    std::hint::black_box(f.path(6));
    t.ok(4279, start.elapsed() < Duration::from_secs(5));
    let start = Instant::now();
    let stair = face(include_bytes!("../data/font/components.ttf")).path(2);
    t.ok(
        4280,
        start.elapsed() < Duration::from_secs(10)
            && stair.0.len() == 5 * 1024
            && same(
                &stair.0[5 * 1023..5 * 1023 + 1],
                &[Move(point(500. * 1023., 700. * 1023.))],
            ),
    );
    t.eq(
        4281,
        [0, 1, 2, 3, 6].map(|i| units(&f, i)),
        [500., 600., 700., 700., 700.],
    );
    t.eq(
        4282,
        ['A', 'B', 'C', 'a', 'b', 'Z'].map(|c| f.glyph(c)),
        [Some(1), Some(2), Some(3), Some(4), Some(5), None],
    );
    let cmap = f.table(b"cmap");
    t.ok(
        4283,
        f.code(1, 0, 0x42) == Some(2)
            && f.maps.len() == 2
            && f.maps[0].get(cmap, 3, 1, 65) == Some(1)
            && f.maps[1].get(cmap, 1, 0, 0x42) == Some(2),
    );
    t.ok(
        4284,
        [0, 1, 2, 3].map(|i| f.name(i)) == [".notdef", "square", "diamond", "A"].map(Some)
            && f.named("diamond") == Some(2)
            && f.named("B") == Some(4),
    );
    t.eq(
        4285,
        [f.kern(1, 2) * 1000., f.kern(2, 1) * 1000.],
        [-50., 0.],
    );
    t.ok(
        4286,
        f.cid(3) == Some(3)
            && f.cid(99).is_none()
            && f.path(99).0.is_empty()
            && f.advance(usize::MAX) == 0.,
    );
    let data: Arc<[u8]> = TTC.into();
    t.ok(
        4287,
        face_count(TTC) == 2
            && Face::parse(data.clone(), 1).is_some_and(|v| v.count == 6)
            && Face::parse(data.clone(), 0).is_some_and(|v| v.path(1).0 == f.path(1).0)
            && Face::parse(data, 2).is_none(),
    );
}
fn metric_list(m: Metrics) -> [f32; 10] {
    [
        m.line_gap,
        m.win[0],
        m.win[1],
        m.typo[0],
        m.typo[1],
        m.typo[2],
        m.underline.0,
        m.underline.1,
        m.strike.0,
        m.strike.1,
    ]
}
fn same_metrics(m: Metrics, want: [f32; 10]) -> bool {
    metric_list(m)
        .into_iter()
        .zip(want)
        .all(|(a, b)| close(a, b))
}
fn metrics(t: &mut Checks) {
    let default = [0., 0.8, -0.2, 0.8, -0.2, 0., -0.1, 0.05, 0.24, 0.05];
    let m = face(TT).metrics;
    t.ok(4288, same_metrics(m, default) && !m.use_typo);
    let m = face(include_bytes!("../data/font/typo.ttf")).metrics;
    t.ok(
        4289,
        m.line_gap == 0.067
            && m.win == [0.95, -0.27]
            && m.typo == [0.75, -0.25, 0.09]
            && m.use_typo
            && m.ascent == 0.8
            && m.descent == -0.2,
    );
    t.ok(
        4290,
        m.underline == (-0.14, 0.04) && close(m.strike.0, 0.27) && close(m.strike.1, 0.06),
    );
    t.ok(
        4291,
        !face(include_bytes!("../data/font/typo-off.ttf"))
            .metrics
            .use_typo,
    );
    let m = face(include_bytes!("../data/font/no-hhea.ttf")).metrics;
    t.eq(4292, (m.ascent, m.line_gap), (0.75, 0.09));
    let bare = [0., 0.8, -0.02, 0.8, -0.02, 0., -0.1, 0.05, 0.24, 0.05];
    t.ok(4293, same_metrics(face(CFF).metrics, bare));
    let m = face(include_bytes!("../data/font/underline.cff")).metrics;
    t.eq(4294, (m.underline, m.strike.1), ((-0.15, 0.07), 0.07));
    t.ok(4295, same_metrics(face(PFA).metrics, bare));
    t.eq(
        4296,
        face(include_bytes!("../data/font/underline.pfa"))
            .metrics
            .underline,
        (-0.133, 0.047),
    );
}

const INSTALLED: [&str; 4] = [
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
    "/usr/share/fonts/opentype/urw-base35/NimbusSans-Regular.otf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
];
pub(crate) fn absent(id: usize) -> bool {
    let i = match id {
        4297..=4300 => id - 4297,
        4311 => 0,
        _ => return false,
    };
    matches!(std::path::Path::new(INSTALLED[i]).try_exists(), Ok(false))
}
// Read only the directory of face zero. Do not reuse Face::table for the
// expected values. This also checks the collection-relative offsets.
fn raw_metrics(b: &[u8]) -> Option<([f32; 10], bool)> {
    let u = |p: usize| Some(u16::from_be_bytes(b.get(p..)?.first_chunk::<2>().copied()?));
    let wide =
        |p: usize| Some(u32::from_be_bytes(b.get(p..)?.first_chunk::<4>().copied()?) as usize);
    let base = if b.starts_with(b"ttcf") { wide(12)? } else { 0 };
    let table = |key: &[u8; 4]| {
        let n = u(base + 4)? as usize;
        let idx = b
            .get(base + 12..)?
            .as_chunks::<16>()
            .0
            .iter()
            .take(n)
            .position(|s| s.starts_with(key))?;
        wide(base + 12 + idx * 16 + 8)
    };
    let em = f32::from(u(table(b"head")? + 18)?);
    let hh = table(b"hhea")?;
    let os = table(b"OS/2")?;
    let po = table(b"post")?;
    let s = |p: usize| Some((u(p)? as i16) as f32);
    let thick = s(po + 10)?;
    let strike = s(os + 26)?;
    Some((
        [
            s(hh + 8)?,
            u(os + 74)? as f32,
            -(u(os + 76)? as f32),
            s(os + 68)?,
            s(os + 70)?,
            s(os + 72)?,
            s(po + 8)? - thick / 2.,
            thick,
            s(os + 28)? - strike / 2.,
            strike,
        ]
        .map(|v| v / em),
        u(os + 62)? & 128 != 0,
    ))
}
fn installed(t: &mut Checks) {
    for (i, path) in INSTALLED.iter().enumerate() {
        if absent(4297 + i) {
            continue;
        }
        let b: Arc<[u8]> = std::fs::read(path).unwrap().into();
        let f = Face::parse(b.clone(), 0);
        t.ok(
            4297 + i,
            f.as_ref()
                .zip(raw_metrics(&b))
                .is_some_and(|(f, (expected, flag))| {
                    same_metrics(f.metrics, expected) && f.metrics.use_typo == flag
                }),
        );
        if i == 0 {
            t.ok(
                4311,
                f.is_some_and(|f| {
                    let a = f.glyph('A').unwrap_or(0);
                    let v = f.glyph('V').unwrap_or(0);
                    let s = f.table(b"GPOS");
                    let g = Pairs::read(s);
                    g.adjustment(s, a, v) < 0 && g.adjustment(s, v, v) == 0
                }),
            );
        }
    }
}
fn gpos(t: &mut Checks) {
    let pairs = Pairs::read(GPOS);
    let k = |(a, b)| pairs.adjustment(GPOS, a, b);
    t.eq(
        4301,
        [(1, 2), (1, 3), (4, 2), (2, 1), (4, 3)].map(k),
        [-55, -30, 20, 0, 0],
    );
    t.eq(4302, k((1, 5)), -7);
    t.eq(
        4303,
        [(10, 20), (12, 21), (11, 22), (11, 23), (13, 20), (14, 20)].map(k),
        [-40, -10, 0, -40, 5, 0],
    );
    t.eq(4304, (k((6, 6)), k((10, 20))), (0, -40));
    let script = |tag: &[u8; 4]| {
        let mut b = GPOS.to_vec();
        let i = b.windows(4).position(|w| w == b"DFLT").unwrap();
        b[i..i + 4].copy_from_slice(tag);
        b
    };
    let pair = |b: &[u8]| Pairs::read(b).adjustment(b, 1, 2);
    t.eq(4305, pair(&script(b"latn")), -55);
    t.eq(4306, pair(include_bytes!("../data/font/latn.gpos")), -50);
    t.eq(
        4307,
        [pair(&script(b"cyrl")), pair(&[]), pair(&[255; 64])],
        [-55, 0, 0],
    );
    let f = face(include_bytes!("../data/font/kern.ttf"));
    t.eq(
        4308,
        [
            f.pair_adjustment(1, 2) * 1000.,
            f.kern(1, 2) * 1000.,
            f.kern(4, 2) * 1000.,
        ],
        [-55., -50., 0.],
    );
    t.eq(
        4309,
        [TT, CFF].map(|b| pair(face(b).table(b"GPOS"))),
        [0, 0],
    );
    let run = |b: &[u8]| {
        let table = Pairs::read(b);
        for a in [0, 1, 4, 6, 10, 12, 13, 65535] {
            for y in [0, 2, 3, 5, 6, 20, 21, 23] {
                std::hint::black_box(table.adjustment(b, a, y));
            }
        }
    };
    let start = Instant::now();
    let total = std::panic::catch_unwind(|| {
        run(GPOS);
        for i in 0..GPOS.len() {
            run(&GPOS[..i]);
            for v in [GPOS[i] ^ (1 << (i % 8)), 0, 255] {
                let mut b = GPOS.to_vec();
                b[i] = v;
                run(&b);
            }
        }
    });
    t.ok(
        4310,
        total.is_ok() && start.elapsed() < Duration::from_secs(30),
    );
}
pub(crate) fn run(t: &mut Checks) {
    truetype(t);
    metrics(t);
    installed(t);
    gpos(t);
    cff(t);
    type1(t);
    mutations(t);
}

fn encoding(f: &Face) -> Vec<(u8, &str)> {
    (0..=255u8)
        .filter_map(|i| Some((i, f.name(f.builtin(i)?)?)))
        .collect()
}
fn cff(t: &mut Checks) {
    let h = face(HOSTILE);
    let start = Instant::now();
    let sizes = [0, 1, 2, 3, 4].map(|i| h.path(i).0.len());
    t.ok(4326, start.elapsed() < Duration::from_secs(5));
    t.ok(4327, (4..20).contains(&sizes[1]));
    t.ok(
        4328,
        same(
            &h.path(4).0,
            &[Move(point(0., 0.)), Line(point(10., 0.)), Close],
        ),
    );
    let f = face(CFF);
    let matrix = f.program.as_ref().unwrap().dictionaries[0].matrix;
    t.ok(
        4329,
        !f.is_cid()
            && !f.is_type1()
            && f.count == 5
            && f.ps_name == "TestCFF"
            && f.family == "custom"
            && f.style == "Bold"
            && f.bold
            && matrix == crate::vector::Matrix::scale(0.001, 0.001),
    );
    let path = f.path(1);
    t.ok(
        4330,
        same(
            &path.0,
            &[
                Move(point(10., 20.)),
                Line(point(110., 20.)),
                Line(point(110., 120.)),
                Line(point(10., 120.)),
                Line(point(10., 70.)),
                Cubic(point(20., 70.), point(30., 80.), point(30., 90.)),
                Close,
            ],
        ),
    );
    t.ok(
        4331,
        [650., 500., 500.]
            .into_iter()
            .zip([1, 0, 2])
            .all(|(v, i)| close(units(&f, i), v)),
    );
    let mut combined = path.0;
    combined.extend(f.path(2).map(crate::vector::Matrix::translate(0.1, -0.2)).0);
    t.ok(4332, same(&f.path(3).0, &combined));
    t.ok(
        4333,
        same(
            &f.path(4).0,
            &[
                Move(point(10., 0.)),
                Cubic(point(20., 0.), point(40., 30.), point(80., 30.)),
                Cubic(point(130., 30.), point(190., 0.), point(260., 0.)),
                Close,
            ],
        ),
    );
    t.ok(
        4334,
        [0, 1, 2, 3, 4].map(|i| f.name(i))
            == [".notdef", "A", "acute", "Aacute", "custom"].map(Some)
            && f.named("custom") == Some(4)
            && f.named("nope").is_none(),
    );
    t.eq(4335, encoding(&f), [(65, "A"), (194, "acute")]);
    t.eq(
        4336,
        ['A', 'Á', 'b'].map(|c| f.glyph(c)),
        [Some(1), Some(3), None],
    );
    // Both FontFile2 and FontFile3 go through Face::parse, which detects
    // the bytes independently of the font type declared by the PDF.
    t.ok(
        4337,
        super::cff::parse(CFF).is_some_and(|p| p.glyphs.len() == 5)
            && Face::parse(CFF.into(), 0).is_some_and(|f| f.count == 5),
    );
    let f = face(CID);
    t.ok(4338, f.is_cid() && !f.is_type1());
    t.eq(
        4339,
        [0, 100, 101, 102, 103].map(|n| f.cid(n)),
        [Some(0), Some(1), Some(2), Some(3), None],
    );
    t.ok(4340, same(&f.path(1).0, &square(0., 0., 100., 100.)));
    t.ok(
        4341,
        same(&f.path(2).0, &square(0., 0., 200., 200.))
            && close(units(&f, 2), 2000.)
            && close(units(&f, 1), 1000.),
    );
    t.eq(4342, f.name(1), None);
}
fn encrypt(bytes: &[u8]) -> Vec<u8> {
    let mut key = 55665u32;
    bytes
        .iter()
        .map(|&v| {
            let byte = v ^ (key >> 8) as u8;
            key = ((key + u32::from(byte)) * 52845 + 22719) & 0xffff;
            byte
        })
        .collect()
}
fn eexec() -> (&'static [u8], &'static [u8]) {
    let end = PFA.windows(6).position(|p| p == b"eexec\n").unwrap() + 6;
    let (clear, encrypted) = PFA.split_at(end);
    (
        clear,
        encrypted
            .strip_suffix(b"\ncleartomark\n")
            .unwrap()
            .split_at(759)
            .0,
    )
}
fn upper_hex() -> Vec<u8> {
    use std::fmt::Write;
    let (clear, cipher) = eexec();
    let mut input = vec![0x11, 0x22, 0x33, 0x44];
    input.extend_from_slice(b"% filler\n");
    input.extend(
        b"1 2 3 4 5 6 7 8 9 10 11 12 13 14 15\n"
            .iter()
            .cycle()
            .take(50000),
    );
    input.extend(super::type1::decrypt(cipher, 55665, 4));
    let mut hex = String::new();
    for row in encrypt(&input).chunks(32) {
        for b in row {
            write!(hex, "{b:02X}").unwrap();
        }
        hex.push_str("\r\n");
    }
    [clear, hex.as_bytes(), b"cleartomark\r\n"].concat()
}
fn type1(t: &mut Checks) {
    use super::names::{Encoding::*, aliases, name, unicode};
    t.eq(
        4343,
        [
            name(CffStrings, 390) == Some("Semibold") && name(CffStrings, 391).is_none(),
            name(MacGlyphs, 257) == Some("dcroat") && name(MacGlyphs, 258).is_none(),
            name(Standard, 39) == Some("quoteright")
                && name(Standard, 251) == Some("germandbls")
                && (0..256).filter(|&i| name(Standard, i).is_some()).count() == 149,
            name(WinAnsi, 0x80) == Some("Euro") && name(MacRoman, 0xdb) == Some("currency"),
            ["uni20AC", "a.sc", "Eacute"].map(unicode) == ['€', 'a', 'É'].map(Some),
            aliases('µ').next().as_deref() == Some("mu"),
            aliases('😀').last().as_deref() == Some("u1F600"),
        ],
        [true; 7],
    );
    let cipher = encrypt(b"hello");
    t.ok(
        4344,
        cipher == [177, 240, 42, 158, 204] && super::type1::decrypt(&cipher, 55665, 0) == b"hello",
    );
    for (id, bytes) in [(4345, PFA), (4354, HEX), (4363, PFB)] {
        let f = face(bytes);
        let program = f.program.as_ref().unwrap();
        t.eq(
            id,
            [
                f.is_type1() && f.count == 7 && f.ps_name == "TestT1" && f.family == "Test (Serif)",
                f.bold && f.italic && f.fixed && program.angle == -12.,
                f.metrics.ascent == 0.8
                    && f.metrics.descent == -0.02
                    && program.bbox == Some([-10., -20., 900., 800.]),
            ],
            [true; 3],
        );
        t.ok(
            id + 1,
            f.name(0) == Some(".notdef") && f.named("B") == Some(2) && f.name(2) == Some("B"),
        );
        let base = f.path(1);
        t.ok(
            id + 2,
            same(&base.0, &square(20., 0., 100., 100.)) && close(units(&f, 1), 500.),
        );
        t.ok(
            id + 3,
            same(
                &f.path(2).0,
                &[
                    Move(point(0., 100.)),
                    Cubic(point(60., 110.), point(80., 120.), point(100., 120.)),
                    Cubic(point(120., 120.), point(140., 110.), point(150., 100.)),
                    Line(point(150., 0.)),
                    Close,
                ],
            ),
        );
        let mut accent = base.0;
        accent.extend([
            Move(point(40., 200.)),
            Line(point(90., 200.)),
            Line(point(90., 250.)),
            Close,
        ]);
        t.ok(
            id + 4,
            same(&f.path(4).0, &accent) && close(units(&f, 4), 600.),
        );
        t.ok(
            id + 5,
            same(
                &f.path(5).0,
                &[Move(point(3.5, 0.)), Line(point(33.5, 0.)), Close],
            ),
        );
        t.ok(id + 6, (3..20).contains(&f.path(6).0.len()));
        t.eq(
            id + 7,
            encoding(&f),
            [(65, "A"), (66, "B"), (193, "Aacute")],
        );
        t.eq(id + 8, [f.glyph('A'), f.glyph('Á')], [Some(1), Some(4)]);
    }
    let f = face(PFA);
    let upper = Face::parse(upper_hex().into(), 0);
    t.ok(
        4372,
        upper.is_some_and(|u| {
            u.count == 7 && u.path(2).0 == f.path(2).0 && u.advance(4) == f.advance(4)
        }),
    );
    let (clear, cipher) = eexec();
    let raw = [clear.strip_suffix(b"eexec\n").unwrap(), b"EEXEC\n", cipher].concat();
    t.ok(
        4373,
        Face::type1(raw.into(), Some((clear.len(), cipher.len()))).is_some_and(|f| f.count == 7),
    );
    let standard = face(include_bytes!("../data/font/standard.pfa"));
    t.eq(
        4374,
        standard.builtin(65).and_then(|g| standard.name(g)),
        Some("A"),
    );
}

// Force all lazily decoded data used by FontSpec.forceFont. A rejected
// variant is valid here. The property is termination without a panic.
fn force(bytes: &[u8]) {
    use std::hint::black_box;
    let Some(f) = Face::parse(bytes.into(), 0) else {
        return;
    };
    for i in 0..f.count.min(64) {
        black_box((f.path(i), f.name(i), f.advance(i)));
    }
    for map in &f.maps {
        for c in ['\0', 'A', '€', '😀'] {
            black_box(map.glyph(f.table(b"cmap"), c));
        }
    }
    if let Some(p) = &f.program {
        black_box(p.dictionaries.first().map(|d| d.matrix));
        black_box(encoding(&f));
    }
    black_box((
        &f.family,
        &f.style,
        &f.ps_name,
        f.units,
        metric_list(f.metrics),
        f.metrics.use_typo,
    ));
    black_box((
        f.glyph('A'),
        f.cid(1),
        f.named("A"),
        f.kern(1, 2),
        f.pair_adjustment(1, 2),
        f.pair_adjustment(2, 1),
    ));
}
fn bounded(run: impl FnOnce() + std::panic::UnwindSafe) -> bool {
    let start = Instant::now();
    std::panic::catch_unwind(run).is_ok() && start.elapsed() < Duration::from_secs(60)
}
fn mutations(t: &mut Checks) {
    let small = include_bytes!("../data/font/tt-fuzz.ttf").as_slice();
    for (i, b) in [small, TTC, CFF, CID, HOSTILE, PFA, HEX, PFB]
        .into_iter()
        .enumerate()
    {
        let step = if i >= 5 { 3 } else { 1 };
        let id = 4385 + i * 3;
        t.ok(
            id,
            bounded(|| {
                for k in (0..=b.len()).step_by(if i == 6 { 4 } else { 1 }) {
                    force(&b[..k]);
                }
            }),
        );
        t.ok(
            id + 1,
            bounded(|| {
                let mut data = b.to_vec();
                for k in (0..b.len()).step_by(step) {
                    data[k] ^= 1 << (k % 8);
                    force(&data);
                    data[k] = b[k];
                }
            }),
        );
        t.ok(
            id + 2,
            bounded(|| {
                let mut data = b.to_vec();
                for k in (0..b.len()).step_by(5 * step) {
                    for v in [0, 255] {
                        data[k] = v;
                        force(&data);
                    }
                    data[k] = b[k];
                }
            }),
        );
    }
}
