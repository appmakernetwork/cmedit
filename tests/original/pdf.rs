//! Spec.hs synthetic PDFs. The stored streams deliberately keep the
//! original dummy Adler checksum and the filter samples are exact bytes.
use super::{Pdf, read, sniff};
use crate::{formats::Section, original::Checks};
const CATALOG: &str = "<< /Type /Catalog /Pages 2 0 R >>";
const RES: &str = "<< /Font << /F1 5 0 R >> >>";
const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
const WIN: &str =
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
const SHOWN: &str = "BT /F1 12 Tf 1 0 0 1 72 700 Tm (Shared) Tj ET\n";
const TRAILER: &str = "trailer\n<< /Size 9 /Root 1 0 R >>\n%%EOF\n";

pub(crate) fn stream(dict: &str, data: impl AsRef<[u8]>) -> Vec<u8> {
    let b = data.as_ref();
    let mut x = format!("<< {dict} /Length {} >>\nstream\n", b.len()).into_bytes();
    x.extend(b);
    x.extend(b"\nendstream");
    x
}
fn stored(b: &str) -> Vec<u8> {
    let mut v = vec![0x78, 1, 1];
    let n = b.len() as u16;
    v.extend(n.to_le_bytes());
    v.extend((!n).to_le_bytes());
    v.extend(b.as_bytes());
    v.extend([0, 0, 0, 1]);
    v
}
pub(crate) fn pdf(objects: Vec<(usize, Vec<u8>)>) -> Vec<u8> {
    let mut v = b"%PDF-1.4\n".to_vec();
    for (id, data) in objects {
        v.extend(format!("{id} 0 obj\n").as_bytes());
        v.extend(data);
        v.extend(b"\nendobj\n");
    }
    v.extend(TRAILER.as_bytes());
    v
}
fn page(res: &str, contents: &str, attributes: &str) -> Vec<u8> {
    format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792]{attributes} /Resources {res} /Contents {contents} >>").into()
}
fn single(body: Vec<u8>, font: &str) -> Vec<(usize, Vec<u8>)> {
    vec![
        (1, CATALOG.into()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (3, page(RES, "4 0 R", "")),
        (4, body),
        (5, font.into()),
    ]
}
fn one(body: &str) -> Vec<u8> {
    pdf(single(stream("", body), WIN))
}
fn text(v: &[u8]) -> String {
    read(v)
        .map(|r| texts(&r.parts).join("\n"))
        .unwrap_or_else(|s| s.into())
}
fn texts(parts: &[Section]) -> Vec<String> {
    parts.iter().map(|p| p.body.text().into_owned()).collect()
}
#[test]
fn missing_adler_is_recoverable_for_content_only() {
    let data = stored("BT /F1 12 Tf 1 0 0 1 72 700 Tm (Recovered) Tj ET");
    assert!(crate::formats::inflate::zlib(&data, 65536).is_err());
    let file = |b| pdf(single(stream("/Filter /FlateDecode", b), FONT));
    let r = read(&file(data.clone())).unwrap();
    assert!(r.load_note().unwrap().contains("Unverified PDF"));
    assert_eq!(r.body().text(), "Recovered");
    let mut bad = corrected(&data);
    assert!(read(&file(bad.clone())).unwrap().load_note().is_none());
    bad[7] ^= 2;
    assert!(!text(&file(bad)).contains("Recovered"));
}
fn basic(t: &mut Checks) {
    t.ok(846, sniff(b"%PDF-1.7\n..."));
    t.ok(
        847,
        sniff(format!("{}%PDF-1.4", "x".repeat(200)).as_bytes()),
    );
    t.ok(848, !sniff(b"hello, world"));
    t.ok(
        849,
        !sniff(format!("{}%PDF-1.4", "x".repeat(4000)).as_bytes()),
    );
    let h = one("BT /F1 12 Tf 1 0 0 1 72 700 Tm (Hello) Tj 1 0 0 1 110 700 Tm (world) Tj ET");
    t.eq(850, read(&h).unwrap().parts.len(), 1);
    t.eq(851, text(&h), "Hello world");
    t.eq(
        852,
        text(&one(
            "BT /F1 12 Tf 1 0 0 1 72 700 Tm [(Hel) -20 (lo) -15 (,) 0 ( there)] TJ ET",
        )),
        "Hello, there",
    );
    t.eq(
        853,
        text(&one(
            r"BT /F1 12 Tf 1 0 0 1 72 700 Tm (\223q\224\227\351) Tj ET",
        )),
        "“q”—é",
    );
    let font = WIN.replace("Helvetica", "Helvetica-BoldOblique");
    let bold = read(&pdf(single(
        stream("", "BT /F1 12 Tf 1 0 0 1 72 700 Tm (Heavy) Tj ET"),
        &font,
    )))
    .unwrap();
    t.ok(
        854,
        !bold.parts[0].spans.is_empty()
            && bold.parts[0]
                .spans
                .iter()
                .all(|s| s.style.bold && s.style.italic),
    );
    let mut lig = single(
        stream("", r"BT /F1 12 Tf 1 0 0 1 72 700 Tm (\001rst) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /AAAAAA+Minion /ToUnicode 6 0 R >>",
    );
    lig.push((
        6,
        stream(
            "",
            "begincodespacerange <00> <ff> endcodespacerange\n1 beginbfchar <01> <FB01> endbfchar",
        ),
    ));
    t.eq(855, text(&pdf(lig)), "first");
    let flate = stored("BT /F1 12 Tf 1 0 0 1 72 700 Tm (Compressed) Tj ET");
    t.eq(
        856,
        [flate.clone(), corrected(&flate)]
            .map(|b| text(&pdf(single(stream("/Filter /FlateDecode", b), FONT)))),
        ["Compressed"; 2],
    );
    let hex = b"BT /F1 12 Tf 1 0 0 1 72 700 Tm (Hex) Tj ET"
        .iter()
        .map(|n| format!("{n:02X}"))
        .collect::<String>()
        + ">";
    t.eq(
        857,
        text(&pdf(single(stream("/Filter [/ASCIIHexDecode]", hex), FONT))),
        "Hex",
    );
    let mut obj = single(
        stream("", "BT /F1 12 Tf 1 0 0 1 72 700 Tm (Streamed) Tj ET"),
        FONT,
    );
    obj[0] = (
        7,
        stream(
            "/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode",
            stored(&format!("1 0 {CATALOG}")),
        ),
    );
    t.eq(858, text(&pdf(obj)), "Streamed");
    let mut form = single(stream("", "/X1 Do"), FONT);
    form[2].1 = page(
        "<< /Font << /F1 5 0 R >> /XObject << /X1 6 0 R >> >>",
        "4 0 R",
        "",
    );
    form.push((
        6,
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792]",
            "BT /F1 12 Tf 1 0 0 1 72 700 Tm (Inside) Tj ET",
        ),
    ));
    t.eq(859, text(&pdf(form)), "Inside");
    let landscape = (0..4)
        .map(|i| {
            format!(
                "BT /F1 12 Tf 0 1 -1 0 {} 100 Tm (Landscape {i}) Tj ET\n",
                100 + 16 * i
            )
        })
        .collect::<String>();
    let mut rotated = single(stream("", landscape), FONT);
    rotated[2].1 = page(RES, "4 0 R", " /Rotate 90");
    let s = text(&pdf(rotated));
    t.ok(
        860,
        s.contains("Landscape 0")
            && s.contains("Landscape 3")
            && s.matches("Landscape").count() == 4,
    );
    t.ok(861, !s.contains("Landscape 0Landscape"));
    let encrypted = format!(
        "%PDF-1.4\n1 0 obj\n{CATALOG}\nendobj\ntrailer\n<< /Size 9 /Root 1 0 R /Encrypt 8 0 R >>\n%%EOF\n"
    );
    t.ok(
        862,
        read(encrypted.as_bytes()).is_err_and(|s| s.contains("encrypted")),
    );
    for (i, s) in [
        "%PDF-1.4",
        "%PDF-1.4\n1 0 obj\n<< /Type",
        "%PDF-1.4\n1 0 obj\nstream\n",
        "%PDF-1.4\n<< >>\ntrailer",
        "%PDF-1.4\n0 0 obj\n(",
        "%PDF-1.4\n1 0 obj\n[[[[",
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(
            863 + i,
            std::panic::catch_unwind(|| read(s.as_bytes())).is_ok(),
        );
    }
    for (i, (dict, b)) in FILTERS.iter().enumerate() {
        let want = r"Filtered text, and par(en)s AB\ <ok>";
        let decode = |b: &[u8]| {
            text(&pdf(single(stream(dict, b), WIN)))
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let id = 883 + i;
        if id == 887 || id >= 889 {
            let fixed = if id == 887 {
                A85_CORRECT.to_vec()
            } else {
                corrected(b)
            };
            t.eq(id, [decode(b), decode(&fixed)], [want; 2]);
        } else {
            t.eq(id, decode(b), want);
        }
    }
    t.eq(
        892,
        text(&one(
            "BT /F1 12 Tf 1 0 0 1 72 700 Tm <48 65 6C\n6c 6F 2> Tj (!) Tj ET",
        )),
        "Hello !",
    );
    for (i, body) in [
        "[".repeat(200_000),
        "<</K ".repeat(200_000),
        format!("({}) Tj", "a".repeat(1_000_000)),
        format!("<{}> Tj", "4".repeat(1_000_000)),
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(
            893 + i,
            std::panic::catch_unwind(|| text(&one(&body))).is_ok(),
        )
    }
}

pub(crate) fn run(t: &mut Checks) {
    basic(t);
    budgets(t);
    layout(t);
    interaction(t);
}

#[rustfmt::skip]
const FILTERS:[(&str,&[u8]);9]=[
    ("",&[66,84,32,47,70,49,32,49,50,32,84,102,32,49,32,48,32,48,32,49,32,55,50,32,55,48,48,32,84,109,32,40,70,105,108,116,101,114,101,100,32,32,32,32,32,32,116,101,120,116,44,32,97,110,100,32,112,97,114,92,40,101,110,92,41,115,32,92,49,48,49,92,49,48,50,92,92,32,60,111,107,62,41,32,84,106,32,69,84]),
    ("/Filter /ASCII85Decode",&[54,60,35,39,92,55,80,81,35,63,49,42,66,80,46,43,62,70,117,109,43,62,61,111,109,43,63,41,37,117,50,95,90,112,46,60,44,69,97,43,55,86,81,91,92,65,84,68,63,109,43,60,86,100,76,43,60,89,99,59,71,93,89,74,90,64,59,93,84,117,69,43,42,99,108,45,116,82,58,36,46,60,63,86,58,48,101,98,61,101,48,101,98,64,102,62,84,99,46,73,67,72,97,48,105,60,44,42,79,69,59,117,126,62]),
    ("/Filter /RunLengthDecode",&[0,66,0,84,0,32,0,47,0,70,0,49,0,32,0,49,0,50,0,32,0,84,0,102,0,32,0,49,0,32,0,48,0,32,0,48,0,32,0,49,0,32,0,55,0,50,0,32,0,55,255,48,0,32,0,84,0,109,0,32,0,40,0,70,0,105,0,108,0,116,0,101,0,114,0,101,0,100,251,32,0,116,0,101,0,120,0,116,0,44,0,32,0,97,0,110,0,100,0,32,0,112,0,97,0,114,0,92,0,40,0,101,0,110,0,92,0,41,0,115,0,32,0,92,0,49,0,48,0,49,0,92,0,49,0,48,0,50,255,92,0,32,0,60,0,111,0,107,0,62,0,41,0,32,0,84,0,106,0,32,0,69,0,84,128]),
    ("/Filter /LZWDecode",&[128,16,138,130,1,121,24,98,32,24,140,132,5,67,48,128,98,32,24,8,6,2,1,136,128,110,50,16,13,198,3,1,1,80,218,32,20,17,141,38,195,161,148,228,101,50,8,4,2,1,0,128,64,116,50,158,14,130,193,1,132,220,100,16,28,12,39,34,224,160,202,110,46,10,78,98,2,224,196,96,49,46,12,70,3,34,225,112,64,60,55,154,199,194,145,1,80,212,32,34,149,32,32]),
    ("/Filter [/A85 /Fl]",&[71,81,64,104,74,33,50,102,99,95,60,36,51,104,96,48,100,38,50,43,43,66,50,113,113,48,100,38,46,109,48,72,96,40,109,50,95,108,76,55,48,74,70,86,75,68,39,49,53,114,66,108,37,109,38,69,98,47,99,40,43,60,86,100,76,43,69,86,49,62,70,61,92,80,67,68,73,97,108,47,64,60,44,85,36,65,83,116,97,37,70,33,43,94,66,48,74,81,102,101,48,74,90,109,60,43,63,88,82,88,52,116,46,85,82,67,42,53,114,69,33,33,33,33,34,126,62]),
    ("/Filter [/LZW /RL]",&[128,0,8,64,2,160,0,64,0,23,128,8,192,1,136,0,64,0,24,128,6,64,1,0,0,168,0,51,0,4,0,1,136,0,64,0,24,0,4,0,1,128,0,64,0,24,128,4,0,1,184,0,100,0,16,0,6,239,241,128,0,64,0,42,0,13,160,1,0,0,80,0,35,0,13,32,3,96,0,232,0,50,128,14,64,3,40,0,200,251,16,0,14,128,3,40,0,240,0,58,0,5,128,1,0,0,194,0,55,0,12,128,1,4,0,0,112,0,24,64,7,32,1,112,0,40,0,25,64,6,224,1,112,0,41,0,28,192,2,0,1,112,0,49,0,12,0,3,16,1,112,0,49,0,12,0,3,39,249,112,0,32,0,15,0,6,240,1,172,0,62,0,10,64,2,0,1,80,0,106,0,8,0,4,80,1,81,1,1]),
    ("/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 7 /BitsPerComponent 8 >>",&[120,1,1,102,0,153,255,0,66,84,32,47,70,49,32,1,49,1,238,52,18,186,17,2,239,254,0,220,186,17,239,0,55,50,32,55,48,48,32,1,84,25,179,8,30,35,3,2,32,248,82,61,30,183,180,0,32,32,32,32,116,101,120,1,116,184,244,65,13,246,188,2,252,53,82,251,186,1,78,0,92,41,115,32,92,49,48,1,49,43,213,255,2,42,0,2,239,224,62,59,12,205,196,0,84,106,32,69,84,0,0,0,1]),
    ("/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns 100000 /BitsPerComponent 8 >>",&[120,1,1,90,0,165,255,0,66,84,32,47,70,49,32,49,50,32,84,102,32,49,32,48,32,48,32,49,32,55,50,32,55,48,48,32,84,109,32,40,70,105,108,116,101,114,101,100,32,32,32,32,32,32,116,101,120,116,44,32,97,110,100,32,112,97,114,92,40,101,110,92,41,115,32,92,49,48,49,92,49,48,50,92,92,32,60,111,107,62,41,32,84,106,32,69,84,0,0,0,1]),
    ("/Filter /FlateDecode /DecodeParms << /Predictor 2 /Columns 5 /BitsPerComponent 8 >>",&[120,1,1,89,0,166,255,66,18,204,15,23,49,239,17,1,238,84,18,186,17,239,48,240,16,240,17,32,23,251,238,23,48,0,240,52,25,32,8,30,35,3,116,241,13,243,255,32,0,0,0,0,32,84,241,19,252,44,244,65,13,246,32,80,241,17,234,40,61,9,238,205,115,173,60,213,255,49,43,213,255,2,92,0,196,28,51,107,211,235,247,52,106,182,37,15,0,0,0,1]),
];
// ASCII85 of filter 887 with just the four Adler bytes corrected.
const A85_CORRECT:&[u8]=br##"GQ@hJ!2fc_<$3h`0d&2++B2qq0d&.m0H`(m2_lL70JFVKD'15rBl%m&Eb/c(+<VdL+EV1>F=\PCDIal/@<,U$ASta%F!+^B0JQfe0JZm<+?XRX4t.URC*5rEdlnR(~>"##;
fn corrected(b: &[u8]) -> Vec<u8> {
    let mut out = b.to_vec();
    let n = b.len() - 4;
    out[n..].copy_from_slice(&crate::formats::inflate::adler32(1, &b[7..n]).to_be_bytes());
    out
}

fn shared(count: usize, contents: &str, res: &str, extra: Vec<(usize, Vec<u8>)>) -> Vec<u8> {
    let pages = (101..101 + count)
        .map(|i| format!("{i} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        (1, CATALOG.into()),
        (
            2,
            format!("<< /Type /Pages /Kids [{pages}] /Count {count} >>").into_bytes(),
        ),
    ];
    objects.extend((101..101 + count).map(|n| (n, page(res, contents, ""))));
    objects.extend(extra);
    pdf(objects)
}
fn budgets(t: &mut Checks) {
    let within = |bytes: &[u8], decoded, tokens| {
        let file = Pdf::open(bytes.to_vec()).unwrap();
        file.reading_within(&|| false, decoded, tokens).unwrap()
    };
    let doc = |n, contents: &str, body: &str| {
        shared(
            n,
            contents,
            RES,
            vec![(4, stream("", body)), (5, WIN.into())],
        )
    };
    let padding = format!("{SHOWN}{}", " ".repeat(4000));
    let data = doc(50, "4 0 R", &padding);
    let full = read(&data).unwrap();
    t.eq(869, texts(&full.parts), vec!["Shared"; 50]);
    t.eq(870, full.load_note().unwrap_or_default(), "");
    let cut = within(&data, 20000, usize::MAX);
    // Keep the actual page count and notes, even if a reader retains
    // placeholders for pages beyond its text budget.
    t.ok(871, (1..=6).contains(&cut.parts.len()));
    t.ok(872, cut.load_note().is_some_and(|s| s.contains("decoding")));
    t.eq(
        873,
        texts(&cut.parts).into_iter().take(4).collect::<Vec<_>>(),
        ["Shared"; 4],
    );
    let array = doc(1, &format!("[{}]", "4 0 R ".repeat(400)), &padding);
    t.ok(
        874,
        within(&array, 20000, usize::MAX)
            .load_note()
            .is_some_and(|s| s.contains("decoding")),
    );
    let operators = doc(50, "4 0 R", &format!("{}{SHOWN}", "q Q\n".repeat(2000)));
    t.eq(875, read(&operators).unwrap().parts.len(), 50);
    t.ok(
        876,
        (1..=6).contains(&within(&operators, usize::MAX, 20000).parts.len()),
    );
    t.eq(
        877,
        text(&one(&format!("{} n\n{SHOWN}", "0 ".repeat(100000)))),
        "Shared",
    );
    let res = "<< /Font << /F1 5 0 R >> /XObject << /X 7 0 R /T 8 0 R >> >>";
    let form = "/Type /XObject /Subtype /Form /BBox [0 0 9 9]";
    let forms = shared(
        20,
        "4 0 R",
        res,
        vec![
            (
                4,
                stream("", format!("{}{SHOWN}/T Do\n", "/X Do\n".repeat(50))),
            ),
            (5, WIN.into()),
            (7, stream(form, "q Q\n".repeat(2000))),
            (
                8,
                stream(
                    &format!("{form} /Resources {RES}"),
                    "BT /F1 9 Tf 1 0 0 1 72 40 Tm (Footer) Tj ET",
                ),
            ),
        ],
    );
    let cut = within(&forms, 100_000, usize::MAX);
    t.eq(
        878,
        (cut.parts.len(), cut.load_note().unwrap_or_default()),
        (20, String::new()),
    );
    let parts = texts(&cut.parts);
    t.eq(
        879,
        parts.iter().filter(|s| s.contains("Footer")).count(),
        20,
    );
    t.eq(880, texts(&read(&forms).unwrap().parts), parts);
    let font = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 9 0 R >>";
    for (id, inline) in [(881, false), (882, true)] {
        let mut extra = vec![
            (
                4,
                stream(
                    "",
                    format!(
                        "{}BT /F1 12 Tf 1 0 0 1 72 700 Tm (A) Tj ET",
                        "/F1 12 Tf ".repeat(300)
                    ),
                ),
            ),
            (
                9,
                stream(
                    "",
                    format!(
                        "1 beginbfchar\n<41> <0058>\nendbfchar\n{}",
                        " ".repeat(6000)
                    ),
                ),
            ),
        ];
        if !inline {
            extra.push((6, font.into()))
        }
        let data = shared(
            10,
            "4 0 R",
            &format!(
                "<< /Font << /F1 {} >> >>",
                if inline { font } else { "6 0 R" }
            ),
            extra,
        );
        let r = within(&data, 100_000, usize::MAX);
        t.eq(
            id,
            (texts(&r.parts), r.load_note().unwrap_or_default()),
            (vec![String::from("X"); 10], String::new()),
        )
    }
}

use crate::{
    app,
    buffer::Pos,
    document::{Document, Row, Viewport},
    editor::{Editor, Effect},
    formats::Kind,
    input::{Button, Key, Mods, Mouse, Nav},
    original::{
        Scratch,
        editor::{editor, keys, screen},
    },
    render::Style,
    width,
};
use std::sync::OnceLock;
pub(crate) fn many_pages() -> &'static [u8] {
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    DATA.get_or_init(||{
        let mut items=vec![
            (1,CATALOG.into()),(2,b"<< /Type /Pages /Count 3 /Kids [10 0 R 11 0 R 12 0 R ] >>".to_vec()),(5,FONT.into())
        ];
        for k in 0..3{
            items.push((10+k,page(RES,&format!("{} 0 R",20+k),"")));
            let body=(0..20).map(|i|format!("BT /F1 11 Tf 1 0 0 1 72 {} Tm (Page {} line {i} with several more words on it so that the line is a long one.) Tj ET\n",700-14*i,k+1)).collect::<String>();
            items.push((20+k,stream("",body)));
        }
        pdf(items)
    })
}
fn opened() -> Editor {
    let mut e = editor("");
    e.config.tab_width = 8;
    let mut d = Document::reader(read(many_pages()).unwrap());
    d.path = Some("paper.pdf".into());
    e.loaded(d);
    e.status.clear();
    e
}
fn current(e: &Editor) -> usize {
    e.doc().reader.as_ref().unwrap().current + 1
}
fn sel(e: &Editor) -> String {
    e.doc()
        .selection()
        .map_or_else(String::new, |_| e.doc().clipboard_text())
}
fn view(width: usize) -> Viewport {
    Viewport {
        width,
        height: 10,
        tab: 8,
        wrap: true,
    }
}
fn rows(d: &Document, v: Viewport) -> Vec<Row> {
    let mut list = vec![];
    let mut r = Row::default();
    loop {
        list.push(r);
        let next = d.step_row(r, 1, v);
        if next == r {
            break;
        }
        assert!(next > r);
        r = next;
    }
    list
}
fn layout(t: &mut Checks) {
    let mut e = opened();
    let n = e.doc().reader.as_ref().unwrap().parts.len();
    t.eq(897, n, 3);
    for (id, w) in [(898, 20), (902, 40), (906, 80)] {
        let v = view(w);
        let mut starts = vec![];
        let (mut fits, mut ranges, mut total) = (true, true, 0);
        for j in 0..n {
            e.doc_mut().set_part(j);
            let d = e.doc();
            let r = d.reader.as_ref().unwrap();
            let lines = rows(d, v);
            if !lines.is_empty() && r.current == j {
                starts.push(total)
            }
            total += lines.len();
            for row in lines {
                let (lo, hi) = d.row_bounds(row, v);
                let a = Pos::new(row.line, lo);
                let b = Pos::new(row.line, hi);
                let s = d.buffer.range(a, b);
                fits &= width::cells(&s) <= w;
                ranges &= lo <= hi && hi <= d.buffer.len(row.line);
            }
            ranges &= r
                .view()
                .spans
                .iter()
                .all(|s| s.start <= s.end && s.end <= d.buffer.stream_len());
        }
        t.ok(id, fits);
        t.ok(id + 1, ranges);
        t.eq(id + 2, starts.len(), 3);
        t.ok(
            id + 3,
            starts.windows(2).all(|a| a[0] < a[1]) && starts.iter().all(|&n| n < total),
        );
    }
    let mut narrow = 0;
    let mut wide = 0;
    for i in 0..n {
        e.doc_mut().set_part(i);
        narrow += rows(e.doc(), view(30)).len();
        wide += rows(e.doc(), view(80)).len();
    }
    t.ok(910, narrow >= wide);
    let mut e = opened();
    e.resize(13, 61);
    e.ensure_visible();
    let v = e.layout().view;
    t.eq(911, current(&e), 1);
    e.update(Key::Char(']'));
    t.eq(912, current(&e), 2);
    e.update(Key::Char('['));
    t.eq(913, current(&e), 1);
    e.doc_mut().set_part(98);
    t.eq(914, current(&e), 3);
    keys(&mut e, (0..6).map(|_| Key::Char('[')));
    t.eq(915, current(&e), 1);
    e.doc_mut().set_part(1);
    let start = e.doc().top;
    e.doc_mut().scroll(1, v);
    t.eq(916, current(&e), 2);
    e.update(Key::Char('['));
    t.eq(917, (current(&e), e.doc().top), (2, start));
    e.doc_mut().set_part(0);
    e.doc_mut().scroll(-99, v);
    t.eq(918, e.doc().top, Row::default());
    e.doc_mut().scroll(999, v);
    let lines = rows(e.doc(), v);
    t.ok(
        919,
        lines
            .iter()
            .position(|&p| p == e.doc().top)
            .is_some_and(|k| k <= lines.len().saturating_sub(v.height)),
    );
    e.doc_mut().scroll(-999, v);
    e.doc_mut().scroll(3, v);
    let old = e.doc().top;
    e.resize(13, 61);
    t.eq(920, e.doc().top, old);
    e.doc_mut().select_all();
    e.resize(13, 42);
    e.ensure_visible();
    t.eq(969, e.doc().selection(), None);
}
fn click(x: usize, y: usize, pressed: bool, drag: bool, clicks: u8) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        pressed,
        drag,
        clicks,
        mods: Mods::default(),
        button: Button::Left,
    })
}
fn interaction(t: &mut Checks) {
    let mut e = opened();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let normal = Mods::default();
    let nav = |n| Key::Nav(n, normal);
    t.ok(
        921,
        e.doc().reader.as_ref().is_some_and(|r| r.kind == Kind::Pdf) && !e.doc().showing_vector(),
    );
    t.ok(922, e.doc().readonly);
    t.ok(923, e.doc().buffer.lines() <= 1);
    t.ok(924, screen(&e).cursor.is_none());
    let top = e.doc().top;
    e.update(Key::Char('X'));
    t.ok(925, !e.doc().modified());
    t.eq(926, e.doc().top, top);
    e.update(Key::Char(']'));
    t.eq(927, current(&e), 2);
    let place = e.doc().reading_position();
    e.update(Key::Char('['));
    t.eq(928, current(&e), 1);
    keys(&mut e, [Key::Char(']'), Key::Function(2, normal)]);
    let _state = app::original_session::isolate();
    let tmp = Scratch::new();
    let path = tmp.file("paper.pdf", many_pages());
    e.doc_mut().path = Some(path.clone());
    app::original_session::save_reading(&e);
    let mut resumed = editor("");
    app::load(&mut resumed, &path);
    t.eq(930, resumed.doc().reading_position(), place);
    resumed.update(nav(Nav::Home));
    app::load(&mut resumed, &path);
    t.eq(
        931,
        resumed.doc().reading_position(),
        opened().doc().reading_position(),
    );
    keys(&mut e, [nav(Nav::Home), Key::Function(2, shift)]);
    t.eq(929, e.doc().reading_position(), place);
    e.update(Key::Function(2, normal));
    t.ok(932, e.doc().bookmarks.is_empty());
    let mut e = opened();
    e.update(Key::Ctrl('g'));
    t.eq(
        935,
        e.dialog.as_ref().map(|d| d.title.as_str()),
        Some("Go to Page"),
    );
    keys(&mut e, [Key::Char('2'), Key::Enter]);
    t.eq(936, current(&e), 2);
    let mut e = opened();
    e.update(Key::Ctrl('s'));
    t.ok(937, !e.status.is_empty());
    for (id, key) in [(938, 'v'), (939, 'x')] {
        let mut e = opened();
        let before = rows(e.doc(), e.layout().view).len();
        e.update(Key::Ctrl(key));
        t.eq(id, rows(e.doc(), e.layout().view).len(), before)
    }
    let mut e = opened();
    let first = e.doc().buffer.line(0).into_owned();
    e.update(Key::Ctrl('a'));
    // Haskell selects all three pages. Matching only the active page
    // is insufficient even if the two ends span its entire local buffer.
    t.ok(
        940,
        e.doc()
            .selection()
            .is_some_and(|(a, b)| a == Pos::ZERO && b == e.doc().buffer.end())
            && sel(&e).contains("Page 3 line 19"),
    );
    t.ok(941, sel(&e).starts_with(&first));
    t.ok(950, screen(&e).cursor.is_none());
    let fx = e.update(Key::Ctrl('c'));
    t.ok(942, fx.iter().any(|x| matches!(x, Effect::Copy)));
    t.eq(943, &e.clipboard, &sel(&e));
    t.ok(944, !e.doc().modified());
    e.update(Key::Esc);
    t.eq(948, e.doc().selection(), None);
    let mut e = opened();
    t.ok(945, e.update(Key::Ctrl('c')).is_empty());
    t.ok(946, !e.status.is_empty());
    t.ok(947, screen(&opened()).cursor.is_none());
    let mut e = opened();
    keys(
        &mut e,
        [Key::Nav(Nav::Right, shift), Key::Nav(Nav::Right, shift)],
    );
    let s = screen(&e);
    t.ok(949, s.cursor.is_some());
    t.eq(951, sel(&e).chars().count(), 2);
    let l = e.layout();
    let style = |i: usize| s.cells[l.top * s.cols + l.left + i].style;
    t.ok(966, (0..2).all(|i| style(i) == Style::Selected));
    t.ok(967, style(2) != Style::Selected);
    let before = sel(&e);
    keys(&mut e, [nav(Nav::Down), nav(Nav::Down)]);
    t.eq(952, sel(&e), before);
    t.eq(
        953,
        e.doc().top,
        e.doc().step_row(Row::default(), 2, l.view),
    );
    let mut e = opened();
    keys(
        &mut e,
        [
            click(0, 1, true, false, 1),
            click(12, 1, true, true, 1),
            click(12, 1, false, false, 1),
        ],
    );
    t.eq(954, sel(&e), first.chars().take(12).collect::<String>());
    let mut e = opened();
    keys(
        &mut e,
        [click(5, 1, true, false, 1), click(5, 1, false, false, 1)],
    );
    t.eq(955, e.doc().selection(), None);
    e.update(click(2, 1, true, false, 2));
    t.ok(956, !sel(&e).is_empty() && !sel(&e).contains(' '));
    let open = |s: &str| {
        let mut e = opened();
        e.update(Key::Ctrl('f'));
        keys(&mut e, s.chars().map(Key::Char));
        e
    };
    let mut e = open("Page");
    t.ok(957, e.dialog.is_some());
    t.ok(968, screen(&e).cells.iter().any(|c| c.style == Style::Find));
    e.update(Key::Enter);
    t.eq(958, sel(&e), "Page");
    t.ok(959, e.status.starts_with("Match 1 of "));
    let p = e.doc().cursor;
    e.update(Key::Function(3, normal));
    t.ok(960, e.doc().cursor != p);
    t.eq(961, sel(&e), "Page");
    e.update(Key::Function(3, shift));
    t.eq(962, e.doc().cursor, p);
    let mut miss = open("zqx");
    miss.update(Key::Enter);
    t.ok(963, miss.status.starts_with("Not found"));
    t.eq(964, miss.doc().selection(), None);
    let mut far = open("Second");
    far.update(Key::Enter);
    let d = far.doc();
    let v = far.layout().view;
    t.ok(
        965,
        rows(d, v)
            .iter()
            .skip_while(|&&r| r != d.top)
            .take(v.height)
            .any(|&r| r == d.row_at(d.cursor, v)),
    );
    let mut e = opened();
    let l = e.layout();
    let bar = e.vertical_bar(l);
    let mut total = 0;
    for i in 0..3 {
        e.doc_mut().set_part(i);
        total += rows(e.doc(), l.view).len()
    }
    e.doc_mut().set_part(0);
    t.eq(970, bar.as_ref().map(|b| b.total), Some(total));
    if let Some(b) = bar {
        e.update(click(b.rect.x, b.rect.y + b.rect.h - 1, true, false, 1));
    }
    t.ok(971, e.doc().top != Row::default());
}
