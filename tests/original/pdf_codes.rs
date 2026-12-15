//! PdfImageSpec's simple-font encodings and Differences array.
use super::{Encoding, Engine, Pdf, named_encoding, names};
use crate::{formats::pdf::original_pdf_objects::doc, original::Checks};
pub(crate) fn run(t: &mut Checks) {
    use Encoding::*;
    t.eq(
        4424,
        [65, 0xa4].map(|n| names::name(Standard, n)),
        [Some("A"), Some("fraction")],
    );
    t.eq(
        4425,
        [0x80, 0xad].map(|n| names::name(WinAnsi, n)),
        [Some("Euro"), Some("hyphen")],
    );
    for (id, e, c, s) in [
        (4426, MacRoman, 0xdb, "currency"),
        (4427, Expert, 0x30, "zerooldstyle"),
        (4428, Symbol, 0x61, "alpha"),
        (4429, Dingbats, 0x21, "a1"),
    ] {
        t.eq(id, names::name(e, c), Some(s));
    }
    t.eq(
        4430,
        ["WinAnsiEncoding", "Nonsense"].map(named_encoding),
        [Some(WinAnsi), None],
    );
    let f=Pdf::open(doc("",vec![(10,b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /BaseEncoding /StandardEncoding /Differences [65 /B /C 300 /x] >> >>".to_vec())])).unwrap();
    let mut cx = Engine::new(&f, &|_, _, _| None, &|| false);
    let font = cx.font(f.lookup(10)).unwrap();
    t.eq(
        4431,
        (
            font.names.get(&65).map(AsRef::as_ref),
            font.names.get(&66).map(AsRef::as_ref),
            font.names.len(),
        ),
        (Some("B"), Some("C"), 2),
    );
    t.eq(
        4432,
        ["Euro", "uni0041", "alpha", "a.sc"].map(names::unicode),
        [Some('€'), Some('A'), Some('α'), Some('a')],
    );
    t.eq(
        4433,
        ["u110000", "uFFFFFFF"].map(names::unicode),
        [None, None],
    );
}

pub(in crate::formats::pdf) fn symbolic(f: &super::PdfFont) -> bool {
    f.symbolic
}
