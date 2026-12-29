//! Hand-built DocxViewSpec checkpoints. The original uses an empty model
//! with two sections and precomputed page starts, independent of layout.
//! A Rust checkpoint holds the placed page plus its source paragraph.
use super::super::{Book, Resume, package::deobfuscate, script};
use super::{Model, Page, Position, Section};
use crate::original::Checks;
use std::sync::Arc;

pub(crate) fn prefix(n: usize, done: bool) -> Book {
    checkpoints(&(1..=n).collect::<Vec<_>>(), done, 0)
}
pub(crate) fn checkpoints(order: &[usize], done: bool, retained: usize) -> Book {
    let model = Arc::new(Model {
        sections: vec![
            Section {
                end: 10,
                ..Default::default()
            },
            Section {
                end: 20,
                w: 16838. / 20.,
                h: 11906. / 20.,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    let pages = order
        .iter()
        .enumerate()
        .map(|(i, &k)| {
            let section = usize::from(k > 5);
            let props = &model.sections[section];
            Arc::new(Page {
                start: Position {
                    block: k,
                    section,
                    ..Default::default()
                }
                .start(i),
                paper: model.paper.unwrap_or([255; 4]),
                warnings: vec![],
                width: props.w,
                height: props.h,
                section,
                line: (k - 1) * 8,
                items: vec![],
                retained: if i == 0 { retained } else { 0 },
            })
        })
        .collect();
    let resume = (!done).then(|| Resume {
        model,
        cursor: Position {
            block: order.len(),
            section: usize::from(order.len() >= 5),
            number: order.len() + 1,
            ..Default::default()
        },
        fuel: 48 * 1024 * 1024,
        remaining: 96 * 1024 * 1024,
    });
    Book {
        pages,
        resume,
        pending: !done,
        ..Book::waiting("")
    }
}
pub(crate) fn totals(mut b: Book) -> Book {
    b.totals = true;
    b
}
pub(crate) fn model_sections(b: &Book) -> Option<usize> {
    b.resume.as_ref().map(|r| r.model.sections.len())
}
pub(crate) fn len(b: &Book) -> usize {
    b.pages.len()
}
pub(crate) fn odttf(t: &mut Checks) {
    let guid = "{01234567-89AB-CDEF-0123-456789ABCDEF}";
    let key = [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01];
    let plain = (0..64u8).collect::<Vec<_>>();
    let obf = plain
        .iter()
        .enumerate()
        .map(|(i, b)| if i < 32 { b ^ key[i % 8] } else { *b })
        .collect::<Vec<_>>();
    let decode = |id: &str, s: &[u8]| {
        let mut out = s.to_vec();
        deobfuscate(&mut out, id)?;
        Some(out)
    };
    t.eq(5101, decode(guid, &obf).as_deref(), Some(&plain[..]));
    t.eq(5102, decode(guid, &plain).as_deref(), Some(&obf[..]));
    t.eq(
        5103,
        decode(guid, &obf).as_deref().map(|s| &s[32..]),
        Some(&plain[32..]),
    );
    t.eq(5104, decode("{nonsense}", &obf), None);
    t.eq(
        5105,
        decode(guid, &obf[..10]).as_deref(),
        Some(&plain[..10]),
    );
    t.eq(5118, script("Hello αβ 中文"), None);
    t.eq(5119, script("abc\nשלום"), Some("Hebrew"));
    t.eq(
        5120,
        ["ا", "क", "ก", "ក", "က", "ཀ"].map(script),
        [
            "Arabic",
            "Devanagari",
            "Thai",
            "Khmer",
            "Myanmar",
            "Tibetan",
        ]
        .map(Some),
    );
}

pub(crate) fn environment(b: &Book) -> Option<*const ()> {
    b.resume.as_ref().map(|r| Arc::as_ptr(&r.model).cast())
}

// Probe the page painter's actual preflight. A decode failure on a truncated
// fixture is not a preflight refusal.
pub(crate) fn pictures(t: &mut Checks) {
    use super::super::paint::header;
    use super::super::paint::{RasterPlan, raster_plan};
    let png = |w: u32, h: u32| {
        [
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(),
            &w.to_be_bytes(),
            &h.to_be_bytes(),
            &[8, 6, 0, 0, 0],
        ]
        .concat()
    };
    let gif = |w: u16, h: u16| [b"GIF89a".as_slice(), &w.to_le_bytes(), &h.to_le_bytes()].concat();
    let bmp = |w: i32, h: i32| {
        [
            b"BM".as_slice(),
            &[0; 16],
            &w.to_le_bytes(),
            &h.to_le_bytes(),
            &[0; 8],
        ]
        .concat()
    };
    t.eq(5106, header(&png(5600, 5600)), Some((5600, 5600)));
    t.eq(5107, header(&gif(320, 200)), Some((320, 200)));
    t.eq(
        5108,
        [480, -480].map(|h| header(&bmp(640, h))),
        [Some((640, 480)); 2],
    );
    t.eq(5109, header(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]), None);
    let plan = |b: &[u8]| raster_plan(b, 8 * 1024 * 1024);
    let pixels = |b: &[u8]| {
        let how = plan(b)?;
        let (w, h) = header(b)?;
        let scale = match how {
            RasterPlan::Jpeg(n) | RasterPlan::Reduce(n) => n,
            RasterPlan::Native => 1,
        };
        Some(w.div_ceil(scale) * h.div_ceil(scale))
    };
    t.eq(5110, pixels(&png(5600, 5600)), Some(2800 * 2800));
    t.ok(5111, plan(&png(8000, 8000)).is_none());
    t.ok(5112, plan(&png(0, 10)).is_none());
}
