//! FontSpec symbol cases. In Rust the Word numbering reader maps private
//! bullet codes and the text shaper translates a character for display.
//! Observe those paths using the actual font family from each level.
use super::{model::ParagraphStyle, node, number::Numbers, package::Package, style::Sheet};
use crate::{
    original::Checks,
    vector::font::names::{self, Encoding},
};

fn label(sheet: &mut Sheet<'_>, family: &str, code: u32) -> (String, String) {
    let source = format!(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/>
        <w:lvlText w:val="&#x{code:X};"/><w:rPr><w:rFonts w:ascii="{family}"/></w:rPr>
        </w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#
    );
    let element = node::tree(&source).unwrap();
    let mut numbers = Numbers::new(Some(&element), sheet);
    let mut p = ParagraphStyle {
        numbering: Some(1),
        ..Default::default()
    };
    let (text, format, _) = numbers.label(&mut p, &sheet.theme).unwrap();
    let font = sheet.font(format);
    // These assertions check puaToUnicodeFor, before glyph availability
    // is considered. TextShapeSpec separately exercises actual substitutes.
    let display = text
        .chars()
        .map(|c| font.fmt.symbols.and_then(|s| s.mapped(c)).unwrap_or(c))
        .collect();
    (font.fmt.family.to_string(), display)
}
fn mapped(sheet: &mut Sheet<'_>, family: &str, code: u32) -> Option<char> {
    let (_, s) = label(sheet, family, code);
    let c = s.chars().next()?;
    (c as u32 != code).then_some(c)
}

pub(crate) fn run(t: &mut Checks) {
    let mut s = Sheet::new(&Package::default(), None, &|_, _, _| None);
    // Gather the failing codes in full. One missing mapping should not
    // prevent the remaining families or byte positions from being tested.
    let check = |s: &mut Sheet<'_>, values: &[(&str, u32, Option<char>)]| {
        values
            .iter()
            .filter_map(|&(name, code, want)| {
                let got = mapped(s, name, code);
                (got != want).then_some((code, got))
            })
            .collect::<Vec<_>>()
    };
    t.eq(
        4312,
        check(
            &mut s,
            &[
                ("Symbol", 0xf0b7, Some('•')),
                ("Wingdings", 0xf0a7, Some('▪')),
                ("Wingdings", 0xf0d8, Some('\u{2b9a}')),
                ("Wingdings", 0xf0fc, Some('✔')),
                ("Wingdings", 0xf06c, Some('●')),
                ("Wingdings", 0xf06e, Some('■')),
                ("Wingdings", 0xf071, Some('❑')),
                ("Wingdings", 0xf075, Some('◆')),
                ("Wingdings", 0xf076, Some('❖')),
                ("Wingdings", 0xf0a8, Some('◻')),
                ("Wingdings", 0xf0e0, Some('\u{1f86a}')),
            ],
        ),
        vec![],
    );
    t.eq(
        4313,
        check(
            &mut s,
            &[
                ("Symbol", 0x61, Some('α')),
                ("Symbol", 0x44, Some('Δ')),
                ("Symbol", 0x57, Some('Ω')),
                ("Symbol", 0xf0e5, Some('∑')),
                ("Symbol", 0xf0f2, Some('∫')),
                ("Symbol", 0xf0a5, Some('∞')),
                ("Wingdings", 0x5d, Some('☸')),
                ("Wingdings", 0x5e, Some('♈')),
                ("Wingdings", 0x69, Some('♓')),
                ("Wingdings", 0x81, Some('①')),
                ("Wingdings", 0x95, Some('❿')),
                ("Wingdings", 0xc2, Some('🕛')),
                ("Wingdings", 0xf0f0, Some('⇨')),
                ("ZapfDingbats", 0x21, Some('✁')),
                ("ZapfDingbats", 0x6c, Some('●')),
                ("ZapfDingbats", 0xfe, Some('➾')),
                ("ZapfDingbats", 0xd4, Some('➔')),
                ("ZapfDingbats", 0xf0, None),
            ],
        ),
        vec![],
    );
    t.eq(
        4314,
        check(
            &mut s,
            &[
                ("Symbol", 0xf000, None),
                ("Symbol", 0x100, None),
                ("Symbol", 0x1f, None),
                ("Symbol", 0x60, None),
                ("Wingdings", 0xf0a0, None),
                ("Wingdings 2", 0xf0b7, None),
                ("Webdings", 0x61, None),
            ],
        ),
        vec![],
    );
    let disagreed = (0..256)
        .filter_map(|code| {
            let ch = names::unicode(names::name(Encoding::Symbol, code)?)?;
            if ch >= '\u{f000}' || [0x44, 0x57, 0x6d, 0xbd, 0xbe].contains(&code) {
                return None;
            }
            let (_, got) = label(&mut s, "Symbol", code as u32);
            (got != ch.to_string()).then_some(code)
        })
        .collect::<Vec<_>>();
    t.eq(4315, disagreed, vec![]);
    let family = [
        "Wingdings",
        "Wingdings 2",
        "Webdings",
        "Symbol",
        "SymbolMT",
        "ZapfDingbats",
        "Arial",
    ];
    let preserved = family.map(|v| label(&mut s, v, 0xf0d8).0 == v);
    t.eq(
        4316,
        (
            preserved,
            mapped(&mut s, "Wingdings", 0xf0d8),
            mapped(&mut s, "Calibri", 0xf0d8),
        ),
        ([true; 7], Some('\u{2b9a}'), None),
    );
    // FontSpec inspects the ordered candidate list, including alternate
    // glyphs which later layout may choose from a fallback face.
    t.eq(
        4317,
        [
            ("Wingdings", 0xf0d8),
            ("Wingdings", 0xf0fc),
            ("Symbol", 0xf0b7),
            ("Webdings", 0xf0b7),
        ]
        .map(|(n, c)| {
            crate::vector::font::symbols::Symbols::family(n)
                .map(|table| {
                    table
                        .candidates(char::from_u32(c).unwrap())
                        .collect::<String>()
                })
                .unwrap_or_default()
        }),
        ["\u{2b9a}➢►→", "✔✓", "•", ""],
    );
}
