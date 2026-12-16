//! TextOverlaySpec. Exercise the embedded assets, font slots and the
//! actual terminal strip cache without consulting the host's fonts.
use super::{
    CellMetrics, Key, MAX_MASKS, Role, Screen, Strips, Style, TextFaces, Theme, Transport, empty,
};
use crate::{
    config::Config,
    dialog::Rect,
    editor::Editor,
    formats::image::{Image, fits_pixels},
    original::Checks,
    picture::font::Align,
    render::glyphs::{Label, Painter, Slot},
    vector::font::{Face, text::embedded},
    vt::{self, Paint},
};
use std::sync::Arc;
fn parse(s: &str) -> Config {
    let mut cfg = Config::default();
    assert!(cfg.apply(s).is_empty(), "{s}");
    cfg
}
fn config(t: &mut Checks) {
    let defaults = Config::default();
    t.ok(9845, !defaults.graphics);
    t.eq(9846, &defaults.text_font, "builtin");
    let mut cfg = parse("text-render = kitty\n");
    t.ok(9847, cfg.graphics);
    t.ok(9848, parse("text-render = graphics\n").graphics);
    t.ok(9849, !parse("text-render = terminal\n").graphics);
    t.ok(
        9850,
        !Config::default().apply("text-render = sixel\n").is_empty(),
    );
    t.eq(
        9851,
        parse("text-font = JetBrains Mono\n").text_font,
        "JetBrains Mono",
    );
    t.eq(9852, parse("text-font = system\n").text_font, "system");
    cfg.text_font = "JetBrains Mono".into();
    let rt = parse(&crate::settings::rewrite("", &cfg));
    t.ok(9853, rt.graphics && rt.text_font == "JetBrains Mono");
    t.ok(9931, !defaults.prose);
    let yes = parse("prose-mode = on\n");
    t.ok(9932, yes.prose);
    t.ok(9933, !parse("prose-mode = off\n").prose);
    t.ok(
        9934,
        parse(&crate::settings::rewrite("prose-mode = off\n", &yes)).prose,
    );
    t.ok(
        9977,
        defaults.prose_preview
            && [true, false].into_iter().all(|show| {
                let raw = if show {
                    "prose-live-preview = on\n"
                } else {
                    "prose-live-preview = off\n"
                };
                let c = parse(raw);
                c.prose_preview == show
                    && parse(&crate::settings::rewrite("", &c)).prose_preview == show
            }),
    );
}

fn fonts(t: &mut Checks) {
    let f = embedded(4);
    let mut s = Strips::default();
    t.ok(9854, f.glyph('M').is_some());
    t.ok(9855, Arc::ptr_eq(s.faces.face(4), f));
    for c in 'A'..='Z' {
        s.mask(c, 8, 16, 4);
    }
    t.eq(9856, s.glyphs.len(), 26);
    let mut e = Editor::new(16, 40, Config::default());
    s.sync(&e);
    for c in 'A'..='Z' {
        s.mask(c, 8, 16, 4);
    }
    t.eq(9857, s.glyphs.len(), 26);
    // Unlike the single-size cache, the strip cache can retain multiple
    // sizes. Populate one new glyph and count the old size still held.
    s.mask('A', 10, 20, 4);
    t.eq(9858, s.glyphs.keys().filter(|k| k.2 == 16).count(), 0);
    e.faces.version += 1;
    s.sync(&e);
    t.eq(9859, s.glyphs.len(), 0);
    let mut painter = Painter::default();
    let slanted = Slot {
        face: 4,
        size: 16,
        slant: true,
    };
    for c in 'A'..='Z' {
        painter.get(&s.faces, slanted, c, 0);
    }
    let size = |slot| {
        painter
            .counts()
            .filter(|&(k, _)| k == slot)
            .map(|(_, n)| n)
            .sum::<usize>()
    };
    t.eq(
        9860,
        (
            size(slanted),
            size(Slot {
                slant: false,
                ..slanted
            }),
        ),
        (26, 0),
    );
    t.ok(
        9861,
        fits_pixels(1000, 10, 100)
            && !fits_pixels(1000, 10, 101)
            && !fits_pixels(1000, 0, 10)
            && !fits_pixels(1000, usize::MAX, 2),
    );
    t.eq(9862, MAX_MASKS, 256);
    let covers = |id, s: &str| {
        s.chars()
            .all(|c| embedded(id).glyph(c).is_some_and(|g| g > 0))
    };
    t.ok(9863, covers(4, "Az0─→🔥🙂"));
    t.ok(9864, (0..8).all(|id| covers(id, "Aafvwyz0éß─→🔥")));
    t.ok(
        9865,
        (0..8).all(|id| covers(id, "⇅∕⊞⌕□▦▪▰▴▸▾◆◩☰⚠⚡✕✦❏⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")),
    );
    let outline = |id, c| embedded(id).path(embedded(id).glyph(c).unwrap()).0;
    t.ok(
        9866,
        [0, 1].into_iter().all(|id| {
            "unhmwbpdHMNUWO"
                .chars()
                .all(|c| outline(id, c) != outline(id + 2, c))
        }),
    );
    let faces = TextFaces::default();
    t.ok(
        9867,
        (4..8).all(|id| {
            let face = faces.face(id);
            faces.select(id, 'A').0 == id
                && face.bold == (id & 1 != 0)
                && face.italic == (id & 2 != 0)
                && (4..id).all(|other| !Arc::ptr_eq(face, faces.face(other)))
        }),
    );
    let mut p = Painter::default();
    let mut label = |bold| {
        let mut img = empty(160, 22);
        img.pixels.fill([20, 20, 20, 255]);
        p.label(
            &mut img,
            Rect {
                x: 0,
                y: 0,
                w: 160,
                h: 22,
            },
            "Hamburgefonstiv",
            Label {
                bold,
                size: 15.,
                color: [240, 240, 240, 255],
                align: Align::Left,
            },
        );
        img.pixels
    };
    t.ok(
        9868,
        label(false) != label(true) && p.counts().any(|(k, n)| k.face == 1 && n > 0),
    );
    for (id, w, h, min) in [(9869, 8, 16, 6.), (9870, 12, 24, 10.)] {
        let m = CellMetrics::new(f, w, h, true);
        let (size, y) = m.ppem_baseline();
        t.ok(
            id,
            (min..=h as f32).contains(&size) && y > 0. && y < h as f32 && m.stroke >= 1,
        );
    }
}
fn transport() -> Transport<'static> {
    Transport {
        local: None,
        zlib: false,
        stats: Default::default(),
        mode: "",
    }
}
fn opaque(img: &Image) -> bool {
    img.pixels.iter().all(|p| p[3] == 255)
}
fn rows(t: &mut Checks) {
    let paint = Paint {
        underline: 0,
        fg: 16,
        bg: vt::TRUE | 0x141820,
        flags: 0,
    };
    let row = |text: &str, flags| {
        let mut s = Screen::default();
        s.reset(1, 10);
        s.string(0, 0, text, Style::Terminal(Paint { flags, ..paint }));
        s.cells
    };
    let mut strips = Strips::default();
    let a = row("hello_1234", 0);
    let b = row("hello_1235", 0);
    let wide = row("🔥fire_ok!", 0);
    let absent = row("😀        ", 0);
    let combining = row("e\u{301}         ", 0);
    let k = Key {
        role: Role::Text,
        theme: Theme::default(),
        w: 12,
        h: 24,
        caret: None,
    };
    let cursor = Key {
        caret: Some(super::Caret {
            column: 2,
            block: false,
            ink: [0xff, 0x00, 0x80],
        }),
        ..k
    };
    let mut lookup =
        |key, bytes: &[_]| strips.resident(key, bytes, true, &mut transport(), &mut String::new());
    let first = lookup(k, &a);
    t.ok(9871, first.is_some());
    t.eq(9872, lookup(k, &a), first);
    t.ok(9873, lookup(k, &b).is_some_and(|id| Some(id) != first));
    t.ok(9874, lookup(cursor, &a).is_some_and(|id| Some(id) != first));
    t.ok(9875, lookup(k, &wide).is_some());
    t.ok(9876, lookup(k, &absent).is_none());
    t.ok(9877, lookup(k, &combining).is_none());

    let mut s = Strips::default();
    let regular = s.raster(k, &a);
    let cold = s.glyphs.len();
    let again = s.raster(k, &a);
    t.eq(9878, regular.pixels.len() * 4, 10 * 12 * 24 * 4);
    t.ok(9879, opaque(&regular));
    t.eq(9880, again.pixels, regular.pixels.clone());
    t.ok(9881, cold > 0 && s.glyphs.len() == cold);
    const BG: [u8; 4] = [20, 24, 32, 255];
    t.ok(9882, regular.pixels.contains(&BG));
    let alt = s.raster(k, &row("hello_1234", vt::BOLD | vt::ITALIC));
    t.ok(9883, alt.pixels != regular.pixels && opaque(&alt));
    let fire = s.raster(k, &wide);
    t.ok(
        9884,
        fire.pixels.len() == 10 * 12 * 24
            && opaque(&fire)
            && fire
                .pixels
                .as_chunks::<120>()
                .0
                .iter()
                .any(|r| r[..24].iter().any(|v| *v != BG)),
    );
    // Request the custom primary directly. The ordinary monospace selection
    // path already retries with the bundled Mono face for a missing glyph.
    let primary = Face::parse(
        Arc::from(include_bytes!("../data/font/square.ttf").as_slice()),
        0,
    )
    .unwrap();
    let mut fallback = Strips::default();
    fallback.faces.primary = Some(Arc::new(primary));
    let missing = fallback.faces.select(8, '🔥').1 == 0;
    fallback.faces.fallback.push(embedded(4).clone());
    t.ok(
        9885,
        missing
            && fallback.faces.select(8, '🔥').0 == 9
            && fallback.mask('🔥', 24, 24, 8).iter().any(|v| *v != 0),
    );
    let bar = s.raster(cursor, &a);
    let block = s.raster(
        Key {
            caret: Some(super::Caret {
                column: 2,
                block: true,
                ink: [0xff, 0x88, 0x00],
            }),
            ..k
        },
        &a,
    );
    t.ok(9886, bar.pixels.contains(&[255, 0, 128, 255]));
    t.ok(9887, block.pixels.contains(&[255, 136, 0, 255]));
    let mut error = row("error_here", 0);
    for c in &mut error {
        c.style = Style::Undercurl([0xe0, 0x20, 0x30], paint);
    }
    let curl = s.raster(k, &error);
    t.ok(9888, curl.pixels.contains(&[224, 32, 48, 255]));
}
pub(crate) fn run(t: &mut Checks) {
    config(t);
    fonts(t);
    rows(t);
    kitty::run(t);
}
#[path = "overlay_kitty.rs"]
pub(crate) mod kitty;
