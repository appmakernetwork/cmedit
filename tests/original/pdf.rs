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

fn stream(dict: &str, data: impl AsRef<[u8]>) -> Vec<u8> {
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
fn pdf(objects: Vec<(usize, Vec<u8>)>) -> Vec<u8> {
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
        let parts = file.reading_within(&|| false, decoded, tokens).unwrap();
        crate::formats::Reader::new(crate::formats::Kind::Pdf, parts)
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
