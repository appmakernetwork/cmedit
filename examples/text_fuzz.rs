//! Grammar-driven fuzzing for the text parsers: the regex engine, syntax
//! lexers, CSV tables, Markdown spans, URL detection, width and wrapping,
//! configuration lines, session and journal files, and spreadsheet
//! formulas. Besides panics it checks that ranges stay inside their input
//! and that sessions, journals and quoting survive a round trip.
//!
//! Usage: text_fuzz CASES. FUZZ_START moves to fresh seeds, FUZZ_ONLY=SEED
//! replays one case, FUZZ_TARGET limits the run to one target and
//! FUZZ_SECS limits each case. FUZZ_TRACE prints regex cases as they run.
use cmedit_rs::{
    buffer::{Buffer, Pos},
    config::Config,
    csv::Table,
    document::Document,
    formats::{inflate, office},
    link,
    persistence::{self, Journal, Session},
    prose::markdown,
    regex::Regex,
    syntax::{self, Lang, State},
    vt::{Event, Vt},
    width,
};
use std::{
    collections::BTreeMap,
    io::Cursor,
    panic::{self, AssertUnwindSafe},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

static PANIC: Mutex<String> = Mutex::new(String::new());
static CASE: Mutex<String> = Mutex::new(String::new());
static STARTED: AtomicU64 = AtomicU64::new(0);

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 16
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { self.next() as usize % n }
    }
    fn pick<'a, T: ?Sized>(&mut self, items: &'a [&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
    fn chance(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

const PIECES: &[&str] = &[
    "a",
    "Z",
    "0",
    "9",
    " ",
    "  ",
    "\t",
    "_",
    "-",
    "+",
    "*",
    "/",
    "\\",
    "\"",
    "'",
    "`",
    "#",
    "//",
    "/*",
    "*/",
    "<!--",
    "-->",
    "<",
    ">",
    "</",
    "{",
    "}",
    "[",
    "]",
    "(",
    ")",
    "{{",
    "}}",
    "{%",
    "%}",
    "$",
    "${",
    "@",
    "!",
    "=",
    "==",
    ":",
    ";",
    ",",
    ".",
    "..",
    "...",
    "'''",
    "\"\"\"",
    "```",
    "~~~",
    "|",
    "\r",
    "\u{0}",
    "\u{1b}",
    "\u{7f}",
    "\u{85}",
    "é",
    "e\u{301}",
    "\u{301}",
    "中",
    "😀",
    "👨\u{200d}👩",
    "\u{200b}",
    "\u{200d}",
    "\u{fe0f}",
    "\u{202e}",
    "\u{feff}",
    "ß",
    "İ",
    "ı",
    "Σ",
    "ς",
    "\u{2028}",
    "\u{a0}",
    "--",
    "**",
    "__",
    "~~",
    "> ",
    "- ",
    "1. ",
    "# ",
    "http://",
    "https://x.test/",
    "www.",
    "mailto:",
    "file:///",
    "?q=",
    "&a=1",
    "%20",
    "#frag",
    "r#\"",
    "\"#",
    "b'",
    "0x1F",
    "1e9",
    "-0.5",
    "true",
    "null",
    "fn",
    "let",
    "def",
    "class",
    "SELECT",
    "--",
    "[[",
    "]]",
    "key = ",
    "[section]",
    "{#",
    "#}",
    "\\x",
    "\\u{",
    "\\",
];

fn text(r: &mut Rng, max: usize) -> String {
    let mut s = String::new();
    for _ in 0..r.below(max + 1) {
        s.push_str(r.pick(PIECES))
    }
    s
}

// --- regex ----------------------------------------------------------------

const ATOMS: &[&str] = &[
    "a", "b", "é", "中", "😀", " ", ".", "\\d", "\\w", "\\s", "\\D", "\\W", "\\S", "\\b", "\\B",
    "^", "$", "[a-z]", "[^0-9]", "[\\]x-]", "[é-ü]", "[z-a]", "[^]]", "[\\w\\s]", "\\.", "\\\\",
    "\\(", "\\n", "\\t", "\\1", "-", "]", "}", "{", "x{", "a|", "|b", "",
    // Rarely valid: these mostly check the error paths.
    "(?i)", "(?=", "[", ")", "\\",
];
const QUANTIFIERS: &[&str] = &[
    "", "", "", "", "*", "+", "?", "*?", "+?", "??", "{2}", "{0,}", "{1,3}", "{3,1}", "{0}",
    "{,5}", "{2,}?", "{40}", "{1000}", "{65535}", "**",
];

fn pattern(r: &mut Rng, depth: usize) -> String {
    let mut s = String::new();
    for _ in 0..1 + r.below(6) {
        if depth < 6 && r.chance(4) {
            let open = r.pick(&["(", "(", "(?:", "(?:", "(?!"]);
            s.push_str(open);
            s.push_str(&pattern(r, depth + 1));
            if r.chance(3) {
                s.push('|');
                s.push_str(&pattern(r, depth + 1));
            }
            if !r.chance(40) {
                s.push(')')
            }
        } else {
            // The last five atoms are rarely valid; keep them rare.
            let n = if r.chance(15) {
                ATOMS.len()
            } else {
                ATOMS.len() - 5
            };
            s.push_str(ATOMS[r.below(n)])
        }
        s.push_str(r.pick(QUANTIFIERS));
    }
    s
}

fn regex(r: &mut Rng) -> Result<bool, String> {
    let p = pattern(r, 0);
    let trace = std::env::var_os("FUZZ_TRACE").is_some();
    if trace {
        eprintln!("pattern {p:?}");
    }
    let Ok(re) = Regex::compile(&p, r.chance(2)) else {
        return Ok(false);
    };
    for _ in 0..4 {
        let mut line = text(r, 30);
        // Collecting every match restarts the scan after each one, so it
        // is quadratic in the line for a greedy prefix (as in most regex
        // engines). The workspace search polls for cancellation meanwhile.
        // Long subjects are paired with large programs only rarely.
        if r.chance(8) {
            let big = p.contains("{1000}") || p.contains("{65535}");
            line = line.repeat(1 + r.below(if big { 8 } else { 200 }));
        }
        let chars = line.chars().count();
        let mut last = 0;
        let limit = 1 + r.below(2000);
        if trace {
            eprintln!(
                "line of {chars} chars, limit {limit}: {:?}",
                line.chars().take(80).collect::<String>()
            );
        }
        let clock = Instant::now();
        let hits = re.matches(&line, limit);
        if trace {
            eprintln!("  {} matches in {:.2?}", hits.len(), clock.elapsed());
        }
        for (start, len) in hits {
            if start + len > chars || start < last {
                return Err(format!("match {start}+{len} in {chars} chars for {p:?}"));
            }
            last = start;
        }
        let template = r.pick(&[
            "", "x", "$1", "\\1", "$&", "$$", "\\\\", "$9", "\\", "$", "${1}",
        ]);
        let clock = Instant::now();
        let _ = re.replace(&line, template);
        if trace {
            eprintln!("  replace {template:?} in {:.2?}", clock.elapsed());
        }
    }
    Ok(true)
}

// --- syntax and markdown ---------------------------------------------------

const LANGS: [Lang; 20] = [
    Lang::Plain,
    Lang::Sql,
    Lang::Python,
    Lang::Markdown,
    Lang::Html,
    Lang::Js,
    Lang::Css,
    Lang::Shell,
    Lang::Json,
    Lang::Yaml,
    Lang::Toml,
    Lang::Ini,
    Lang::Ftl,
    Lang::Jinja,
    Lang::Haskell,
    Lang::Rust,
    Lang::Cpp,
    Lang::Rtf,
    Lang::Csv,
    Lang::Archive,
];

fn lex(r: &mut Rng) -> Result<bool, String> {
    let lang = LANGS[r.below(LANGS.len())];
    let mut state = State::default();
    let mut runs = Vec::new();
    let mut in_code = false;
    for _ in 0..20 {
        let line = text(r, 24);
        state = syntax::lex(lang, state, &line, &mut runs);
        // Run ends count characters.
        let (mut last, chars) = (0, line.chars().count());
        for run in &runs {
            if run.end < last || run.end > chars {
                return Err(format!("{lang:?} run end {} in {:?}", run.end, line));
            }
            last = run.end;
        }
        let chars: Vec<char> = line.chars().collect();
        let md = lang == Lang::Markdown;
        if markdown::fence(&chars) {
            in_code = !in_code
        }
        let kind = markdown::kind(md, in_code, &chars);
        let _ = std::hint::black_box(markdown::spans(&chars, md, kind));
    }
    Ok(true)
}

// --- CSV --------------------------------------------------------------------

fn csv(r: &mut Rng) -> Result<bool, String> {
    let sep = *r.pick(&[&',', &'\t', &';', &'|']);
    let pieces: &[&str] = &[
        "a",
        "1",
        "-2.5",
        "=SUM(A1:B2)",
        "\"",
        "\"\"",
        "\"q,\"",
        "\n",
        "\r\n",
        "\r",
        " ",
        "中",
        "e\u{301}",
        "😀",
        "\t",
        ",",
        ";",
        "|",
        "x".repeat(40).leak(),
        "",
    ];
    let mut s = String::new();
    for _ in 0..r.below(300) {
        s.push_str(r.pick(pieces))
    }
    let buf = Buffer::new(&s);
    let Ok(table) = Table::build(&buf, sep) else {
        return Ok(false);
    };
    for row in 0..table.rows().min(50) {
        let _ = std::hint::black_box(table.row_text(&buf, row));
        for col in 0..table.row_len(row).min(10) {
            let _ = std::hint::black_box(table.value(&buf, cmedit_rs::csv::Cell::new(row, col)));
        }
    }
    let _ = table.cols();
    Ok(true)
}

// --- links and width --------------------------------------------------------

fn links(r: &mut Rng) -> Result<bool, String> {
    let s = text(r, 40);
    for span in link::urls(&s) {
        let chars = s.chars().count();
        if span.start > span.end || span.end > chars.max(s.len()) {
            return Err(format!("link {}..{} in {s:?}", span.start, span.end));
        }
        if span.uri.chars().any(char::is_control) {
            return Err(format!("link {:?} carries a control character", span.uri));
        }
    }
    Ok(true)
}

fn widths(r: &mut Rng) -> Result<bool, String> {
    let s = text(r, 40);
    let w = r.below(30);
    let tab = *r.pick(&[&0usize, &1, &4, &8]);
    let mut at = 0;
    for (start, end) in width::wrap(&s, w, tab) {
        if start != at || end < start {
            return Err(format!("wrap {start}..{end} after {at} in {s:?} width {w}"));
        }
        at = end;
    }
    let chars = s.chars().count();
    if at != chars && at != 0 {
        return Err(format!("wrap stops at {at} of {chars} in {s:?} width {w}"));
    }
    let _ = width::take_cells(&s, w);
    let _ = width::suffix(&s, w);
    let _ = width::input_window(&s, r.below(chars + 1), w);
    let d = width::display(&s, r.below(chars + 2), tab);
    let _ = width::column(&s, d, tab);
    Ok(true)
}

// --- configuration, sessions, journals ---------------------------------------

const OPTIONS: &[&str] = &[
    "tab-width",
    "spaces",
    "auto-indent",
    "wrap",
    "numbers",
    "whitespace",
    "graphics",
    "theme",
    "text-font",
    "pdf-view",
    "terminal-key",
    "lint",
    "folder-order",
    "nonsense",
    "",
];
const VALUES: &[&str] = &[
    "yes",
    "no",
    "on",
    "true",
    "0",
    "1",
    "-1",
    "8",
    "99999999999999999999",
    "auto",
    "dark",
    "page",
    "ctrl+`",
    "f12",
    "",
    " ",
    "中",
    "\u{1b}[2J",
    "name",
];

fn config(r: &mut Rng) -> Result<bool, String> {
    let mut lines = String::new();
    for _ in 0..r.below(12) {
        let sep = r.pick(&["=", " = ", ":", " ", ""]);
        lines.push_str(&format!("{}{sep}{}", r.pick(OPTIONS), r.pick(VALUES)));
        lines.push_str(r.pick(&["\n", "\r\n", " # note\n", "\n\n"]));
    }
    let mut c = Config::default();
    let _ = c.apply(&lines);
    let _ = c.set(r.pick(OPTIONS), r.pick(VALUES));
    Ok(true)
}

fn persistence(r: &mut Rng) -> Result<bool, String> {
    // Quoting round trip with control and non-ASCII characters.
    let s = text(r, 20);
    if persistence::unquote(&persistence::quote(&s)).as_deref() != Some(&*s) {
        return Err(format!("quote round trip of {s:?}"));
    }
    // A journal written by the editor must read back exactly.
    let body = text(r, 60);
    let mut d = Document::new(Buffer::new(&body), Default::default());
    let name: String = text(r, 6).chars().filter(|&c| c != '\0').collect();
    d.path = Some(PathBuf::from(format!("/fuzz/{name}")));
    let lines = d.buffer.lines();
    d.cursor = Pos::new(r.below(lines), 0);
    let j = Journal::capture(&d);
    let written = j.header() + &j.buffer.text();
    match Journal::parse(&written) {
        Some(back) if back.path == j.path && back.cursor == j.cursor => {
            if back.buffer.text() != j.buffer.text() {
                return Err(format!("journal body changed for {body:?}"));
            }
        }
        Some(back) => {
            return Err(format!(
                "journal header changed: {:?} {:?} -> {:?} {:?}",
                j.path, j.cursor, back.path, back.cursor
            ));
        }
        // A path with a newline cannot be journalled by name. Like the
        // reference, a journal with NUL is refused although paste or a NUL
        // beyond the 8 KiB binary check can put one in a buffer.
        None if name.contains(['\n', '\r']) || body.contains('\0') => {}
        None => return Err(format!("journal for {:?} does not parse", j.path)),
    }
    // Damaged journals and sessions must be rejected or read, never panic.
    let mut damaged = written.clone().into_bytes();
    for _ in 0..1 + r.below(4) {
        if damaged.is_empty() {
            break;
        }
        let i = r.below(damaged.len());
        match r.below(3) {
            0 => damaged[i] = r.next() as u8,
            1 => damaged.truncate(i),
            _ => {
                let piece = r.pick(&[
                    ":",
                    "\n",
                    "--\n",
                    "99999999999999999999999",
                    "-1",
                    "\\",
                    "\"",
                ]);
                damaged.splice(i..i, piece.bytes());
            }
        }
    }
    let damaged = String::from_utf8_lossy(&damaged);
    let _ = std::hint::black_box(Journal::parse(&damaged));
    let mut session = String::from(r.pick(&["cmedit-session 2\n", "cmedit-session 1\n", ""]));
    for _ in 0..r.below(8) {
        let line = match r.below(5) {
            0 => format!("folder: {}\n", text(r, 4)),
            1 => format!("closed: {}\nactive: {}\n", r.pick(VALUES), r.pick(VALUES)),
            _ => format!(
                "{}:{}:{}:/{}\n",
                r.pick(VALUES),
                r.pick(VALUES),
                r.pick(&["-", "0", "170000000000000000000", "-5"]),
                text(r, 4)
            ),
        };
        session.push_str(&line)
    }
    let Some(s) = Session::parse(&session) else {
        return Ok(false);
    };
    // Encoding drops a folder or file whose path has CR or LF.
    let again = Session::parse(&s.encode());
    if again.as_ref() != Some(&s) && s.files.len() <= 50 && !session.contains('\r') {
        return Err(format!("session round trip of {session:?}"));
    }
    Ok(true)
}

// --- spreadsheet formulas ----------------------------------------------------

const FUNCTIONS: &[&str] = &[
    "ABS",
    "AND",
    "AVERAGE",
    "AVERAGEIF",
    "CEILING",
    "CONCAT",
    "CONCATENATE",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "EXP",
    "FALSE",
    "FLOOR",
    "HLOOKUP",
    "IF",
    "IFERROR",
    "IFNA",
    "INDEX",
    "INT",
    "ISBLANK",
    "ISERROR",
    "ISNUMBER",
    "ISTEXT",
    "LEFT",
    "LEN",
    "LN",
    "LOG10",
    "LOWER",
    "MATCH",
    "MAX",
    "MEDIAN",
    "MID",
    "MIN",
    "MOD",
    "N",
    "NOT",
    "OR",
    "PI",
    "POWER",
    "PRODUCT",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SIGN",
    "SQRT",
    "SUBSTITUTE",
    "SUM",
    "SUMIF",
    "SUMPRODUCT",
    "TEXTJOIN",
    "TRIM",
    "TRUE",
    "TRUNC",
    "UPPER",
    "VLOOKUP",
    "NOSUCH",
    "_xlfn.CONCAT",
    "sum",
];
const OPERANDS: &[&str] = &[
    "A1",
    "B2",
    "C3",
    "$A$1",
    "A1:C3",
    "A:A",
    "1:1",
    "A1:XFD1048576",
    "Two!A1",
    "'Two'!B1:B4",
    "Nope!A1",
    "1",
    "0",
    "-1",
    "2.5",
    "1E+308",
    "1E-308",
    "\"\"",
    "\"text\"",
    "\"中\"",
    "\"a\"\"b\"",
    "TRUE",
    "FALSE",
    "#REF!",
    "#N/A",
    "#DIV/0!",
    "{1,2;3,4}",
    "D4",
    "ZZZ99999999",
    "999999999999999999999",
    "Name",
    "(",
    ")",
];
const OPERATORS: &[&str] = &[
    "+", "-", "*", "/", "^", "&", "=", "<>", "<", ">=", "%", ":", " ", ",", "",
];

fn formula(r: &mut Rng, depth: usize) -> String {
    if depth > 40 || r.chance(3) {
        return r.pick(OPERANDS).to_string();
    }
    match r.below(4) {
        0 => format!(
            "{}{}{}",
            formula(r, depth + 1),
            r.pick(OPERATORS),
            formula(r, depth + 1)
        ),
        1 => format!("({})", formula(r, depth + 1)),
        2 => format!("-{}", formula(r, depth + 1)),
        _ => {
            let args: Vec<String> = (0..r.below(5)).map(|_| formula(r, depth + 1)).collect();
            let sep = if r.chance(10) { ";" } else { "," };
            format!("{}({})", r.pick(FUNCTIONS), args.join(sep))
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn stored_zip(members: &[(&str, String)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, body) in members {
        let body = body.as_bytes();
        let offset = out.len() as u32;
        let crc = inflate::crc32(body);
        let header = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes())
            }
            h.extend(20u16.to_le_bytes());
            h.extend([0; 8]); // flags, stored, time, date
            h.extend(crc.to_le_bytes());
            h.extend((body.len() as u32).to_le_bytes());
            h.extend((body.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0; 2]);
            if central {
                h.extend([0; 10]); // comment, disk, attributes
                h.extend(offset.to_le_bytes())
            }
            h.extend(name.as_bytes());
            h
        };
        out.extend(header(0x04034b50, false));
        out.extend(body);
        central.extend(header(0x02014b50, true));
    }
    let start = out.len() as u32;
    let n = members.len() as u16;
    out.extend(&central);
    out.extend(0x06054b50u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

fn formulas(r: &mut Rng) -> Result<bool, String> {
    const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    let sheet = |r: &mut Rng| {
        let mut rows = String::new();
        for row in 1..=1 + r.below(5) {
            rows.push_str(&format!("<row r=\"{row}\">"));
            for col in ["A", "B", "C", "D"] {
                let cell = match r.below(4) {
                    0 => format!("<c r=\"{col}{row}\"><v>{}</v></c>", r.pick(OPERANDS)),
                    1 => format!(
                        "<c r=\"{col}{row}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                        escape(r.pick(OPERANDS))
                    ),
                    _ => format!("<c r=\"{col}{row}\"><f>{}</f></c>", escape(&formula(r, 0))),
                };
                rows.push_str(&cell)
            }
            rows.push_str("</row>")
        }
        format!(
            "<?xml version=\"1.0\"?><worksheet xmlns=\"{MAIN}\"><sheetData>{rows}</sheetData></worksheet>"
        )
    };
    let members = [
        (
            "[Content_Types].xml",
            format!(
                "<?xml version=\"1.0\"?><Types xmlns=\"{PACKAGE}/content-types\"><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/></Types>"
            ),
        ),
        (
            "_rels/.rels",
            format!(
                "<?xml version=\"1.0\"?><Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{RELS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
            ),
        ),
        (
            "xl/workbook.xml",
            format!(
                "<?xml version=\"1.0\"?><workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELS}\"><sheets><sheet name=\"One\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Two\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>"
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                "<?xml version=\"1.0\"?><Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{RELS}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{RELS}/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>"
            ),
        ),
        ("xl/worksheets/sheet1.xml", sheet(r)),
        ("xl/worksheets/sheet2.xml", sheet(r)),
    ];
    let bytes = stored_zip(&members);
    Ok(std::hint::black_box(office::open(Cursor::new(bytes))).is_ok())
}

// --- terminal emulator -------------------------------------------------------

const PARAMS: &[&str] = &[
    "",
    "0",
    "1",
    "2",
    "3",
    "5",
    "7",
    "24",
    "80",
    "255",
    "256",
    "1000",
    "32767",
    "65535",
    "4294967296",
    "99999999999999999999",
    "-1",
];
const FINALS: &[u8] = b"@ABCDEFGHIJKLMPSTXZ`abcdefghijklmnpqrstuvwxyz{|}~";
const MODES: &[&str] = &[
    "1", "3", "4", "5", "6", "7", "9", "12", "25", "47", "69", "1000", "1002", "1003", "1004",
    "1005", "1006", "1015", "1016", "1047", "1048", "1049", "2004", "2026", "2027", "80",
];

fn base64(r: &mut Rng, n: usize) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s: String = (0..n).map(|_| A[r.below(64)] as char).collect();
    while !s.len().is_multiple_of(4) {
        s.push('=')
    }
    s
}

fn sequence(r: &mut Rng) -> String {
    let st = |r: &mut Rng| {
        r.pick(&["\x1b\\", "\x07", "\u{9c}", "", "\x1b"])
            .to_string()
    };
    match r.below(16) {
        0..=2 => text(r, 12),
        3 => r
            .pick(&[
                "\r", "\n", "\t", "\x08", "\x0b", "\x0c", "\x0e", "\x0f", "\x07", "\x1b", "\u{85}",
                "\u{9b}",
            ])
            .to_string(),
        4 => {
            let e = r.pick(&[
                "7", "8", "c", "D", "E", "M", "H", "#8", "(0", "(B", ")0", "=", ">", "N", "O", "Z",
                "%G", " F",
            ]);
            format!("\x1b{e}")
        }
        5..=7 => {
            // CSI with parameters, sub-parameters and intermediates.
            let prefix = r.pick(&["", "", "", "?", ">", "=", "<"]);
            let n = r.below(6);
            let params: Vec<String> = (0..n)
                .map(|_| {
                    let p = r.pick(PARAMS).to_string();
                    if r.chance(6) {
                        format!("{p}:{}:{}", r.pick(PARAMS), r.pick(PARAMS))
                    } else {
                        p
                    }
                })
                .collect();
            let mid = r.pick(&["", "", "", " ", "$", "\"", "!", "'", "*"]);
            let fin = FINALS[r.below(FINALS.len())] as char;
            format!("\x1b[{prefix}{}{mid}{fin}", params.join(";"))
        }
        8 => {
            let set = r.pick(&["h", "l", "$p"]);
            format!("\x1b[?{}{set}", r.pick(MODES))
        }
        9 => {
            // SGR with colour forms.
            let sgr = r.pick(&[
                "38;5;196",
                "48;2;1;2;3",
                "38:2::255:0:0",
                "4:3",
                "58;5;9",
                "1;3;4;5;7;8;9",
                "0",
                "21",
                "53",
                "38;5",
                "38;2;999;999",
                "48:5:300",
            ]);
            format!("\x1b[{sgr}m")
        }
        10 => {
            let (code, body) = match r.below(9) {
                0 => ("0", text(r, 20)),
                1 => ("2", "t".repeat(r.below(70000))),
                2 => (
                    "4",
                    format!(
                        "{};rgb:ff/00/{}",
                        r.pick(PARAMS),
                        r.pick(&["00", "zz", "fff", ""])
                    ),
                ),
                3 => ("7", format!("file://host/{}", text(r, 6))),
                4 => (
                    "8",
                    format!(
                        "id={};{}",
                        text(r, 2),
                        r.pick(&["http://x.test/", "", "javascript:x", "file:///etc"])
                    ),
                ),
                5 => (
                    "52",
                    format!(
                        "c;{}",
                        if r.chance(2) {
                            let n = r.below(200);
                            base64(r, n)
                        } else {
                            "?".into()
                        }
                    ),
                ),
                6 => (
                    "133",
                    r.pick(&["A", "B", "C", "D;0", "D;-1", "P;k=i", "L"])
                        .to_string(),
                ),
                7 => (
                    "10",
                    r.pick(&["?", "rgb:0/0/0", "#123", "#12345", "nonsense"])
                        .to_string(),
                ),
                _ => (
                    "22",
                    r.pick(&["pointer", "text", "", "\x1b[2J"]).to_string(),
                ),
            };
            format!("\x1b]{code};{body}{}", st(r))
        }
        11 => {
            // Sixel with colours, repeats and band changes.
            let mut body = String::from(r.pick(&["q", "0;1;0q", "\"1;1;64;64q", "9q"]));
            for _ in 0..r.below(30) {
                body.push_str(r.pick(&[
                    "#1;2;100;0;0",
                    "#2;1;360;50;50",
                    "#300",
                    "!9999~",
                    "!0?",
                    "!4294967296~",
                    "~~~~",
                    "$",
                    "-",
                    "#1",
                    "@",
                    "?",
                    "\"0;0;65535;65535",
                ]));
            }
            format!("\x1bP{body}{}", st(r))
        }
        12 => {
            let dcs = r.pick(&["$qm", "$q\"p", "$qr", "+q544e", "+q", "1$r", "=1s", "=2s"]);
            format!("\x1bP{dcs}{}", st(r))
        }
        13 => {
            // Kitty graphics: transmit, place, delete, animate, chunked.
            let keys = [
                "a=T",
                "a=t",
                "a=p",
                "a=d",
                "a=q",
                "a=f",
                "a=a",
                "a=c",
                "f=24",
                "f=32",
                "f=100",
                "s=1",
                "s=4",
                "s=65535",
                "v=1",
                "v=4",
                "v=65535",
                "i=1",
                "i=4294967295",
                "p=7",
                "c=5",
                "r=3",
                "c=1000",
                "x=2",
                "y=99999",
                "w=3",
                "h=0",
                "z=-1073741824",
                "m=1",
                "m=0",
                "q=2",
                "d=a",
                "d=I",
                "d=p",
                "C=1",
                "U=1",
                "o=z",
                "t=d",
                "t=f",
                "X=7",
                "Y=9",
                "S=10",
                "O=4",
                "garbage",
            ];
            let n = 1 + r.below(7);
            let control: Vec<&str> = (0..n).map(|_| keys[r.below(keys.len())]).collect();
            let n = r.below(96);
            let payload = base64(r, n);
            format!("\x1b_G{};{payload}{}", control.join(","), st(r))
        }
        14 => r
            .pick(&[
                "\x1b[?1049h",
                "\x1b[?1049l",
                "\x1b[?69h\x1b[5;20s",
                "\x1b[3;8r",
                "\x1b[r",
                "\x1b[?6h",
                "\x1b[2J",
                "\x1b[3J",
                "\x1b[1;1H",
                "\x1b[999;999H",
                "\x1b[18t",
                "\x1b[c",
                "\x1b[6n",
                "\x1b[>c",
                "\x1b[?u",
                "\x1b[>1u",
                "\x1b[<u",
                "\x1b[=5;1u",
                "\x1b[>4;2m",
                "\x1b[14t",
                "\x1b[16t",
                "\x1b[22;0t",
                "\x1b[23;0t",
            ])
            .to_string(),
        _ => {
            let mut raw = String::new();
            for _ in 0..1 + r.below(8) {
                raw.push(char::from_u32(r.below(0x250) as u32).unwrap_or('?'))
            }
            raw
        }
    }
}

fn terminal(r: &mut Rng) -> Result<bool, String> {
    let (mut rows, mut cols) = (1 + r.below(40), 1 + r.below(120));
    let history = *r.pick(&[&0usize, &10, &1000]);
    let mut vt = Vt::new(rows, cols, history);
    if r.chance(2) {
        vt.set_host(Some((1 + r.below(16), 1 + r.below(32))), !r.chance(4));
    }
    let mut replies = 0usize;
    for step in 0..60 {
        let mut chunk = String::new();
        for _ in 0..1 + r.below(8) {
            chunk.push_str(&sequence(r))
        }
        let bytes = chunk.into_bytes();
        // Split anywhere, including inside UTF-8 and escape sequences.
        let cut = r.below(bytes.len() + 1);
        for part in [&bytes[..cut], &bytes[cut..]] {
            for event in vt.feed(part) {
                if let Event::Reply(b) = event {
                    replies += b.len()
                }
            }
        }
        if r.chance(12) {
            (rows, cols) = (1 + r.below(40), 1 + r.below(120));
            vt.resize(rows, cols);
        }
        if let Some((y, x)) = vt.cursor()
            && (y >= vt.rows() || x > vt.cols())
        {
            return Err(format!(
                "cursor {y},{x} outside {}x{} at step {step}",
                vt.rows(),
                vt.cols()
            ));
        }
        if vt.history_len() > history.max(1) {
            return Err(format!("history {} above {history}", vt.history_len()));
        }
        for y in 0..vt.rows() {
            let n = vt.view(0, y).len();
            if n > vt.cols() {
                return Err(format!("row {y} holds {n} cells in {} columns", vt.cols()));
            }
        }
        let _ = std::hint::black_box(vt.pictures(0).len());
    }
    if replies > 1 << 20 {
        return Err(format!("{replies} reply bytes"));
    }
    let _ = vt.all_text();
    Ok(true)
}

type Target = fn(&mut Rng) -> Result<bool, String>;
const TARGETS: [(&str, Target); 10] = [
    ("vt", terminal),
    ("regex", regex),
    ("lex", lex),
    ("csv", csv),
    ("links", links),
    ("width", widths),
    ("config", config),
    ("persistence", persistence),
    ("formulas", formulas),
    ("regex-long", |r| {
        // Pathological backtracking shapes on long subjects.
        let p = r.pick(&[
            "(a*)*b",
            "(a|aa)+$",
            "(a+)+b",
            "(.*a){12}",
            "(?:a?){30}a{30}",
            "(\\w+\\s?)*$",
        ]);
        let re = Regex::compile(p, false).map_err(|e| e.to_string())?;
        let line = "a".repeat(1 + r.below(5000)) + r.pick(&["", "!", "b", " "]);
        Ok(!std::hint::black_box(re.matches(&line, 100)).is_empty())
    }),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let count: u64 = std::env::args().nth(1).ok_or("Missing count")?.parse()?;
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let limit = Duration::from_secs(env("FUZZ_SECS").unwrap_or(20));
    let only = std::env::var("FUZZ_TARGET").ok();
    let seeds: Vec<u64> = match env("FUZZ_ONLY") {
        Some(s) => vec![s],
        None => {
            let first = env("FUZZ_START").unwrap_or(1);
            (first..first + count).collect()
        }
    };
    panic::set_hook(Box::new(|info| {
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        *PANIC.lock().unwrap_or_else(|e| e.into_inner()) = format!("{place}\t{msg}");
    }));
    let clock = Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            let started = STARTED.load(Ordering::Relaxed);
            let now = clock.elapsed().as_millis() as u64;
            if started != 0 && now.saturating_sub(started) > limit.as_millis() as u64 {
                let case = CASE.lock().unwrap_or_else(|e| e.into_inner()).clone();
                eprintln!("TIMEOUT\t{case}");
                std::process::abort();
            }
        }
    });
    let mut found: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut slowest = (Duration::ZERO, String::new());
    let mut total = 0;
    let mut accepted: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (name, run) in TARGETS {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        for &seed in &seeds {
            let case = format!("{name} {seed}");
            *CASE.lock().unwrap() = case.clone();
            let mut r = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) ^ name.len() as u64);
            let start = Instant::now();
            STARTED.store(clock.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
            let result = panic::catch_unwind(AssertUnwindSafe(|| run(&mut r)));
            STARTED.store(0, Ordering::Relaxed);
            total += 1;
            let tally = accepted.entry(name).or_default();
            tally.0 += matches!(result, Ok(Ok(true))) as u64;
            tally.1 += 1;
            if start.elapsed() > slowest.0 {
                slowest = (start.elapsed(), case.clone())
            }
            let (key, what) = match result {
                Ok(Ok(_)) => continue,
                Ok(Err(m)) => {
                    let words: Vec<&str> = m.split(' ').take(2).collect();
                    (format!("{name}: {}", words.join(" ")), m)
                }
                Err(_) => {
                    let p = PANIC.lock().unwrap().clone();
                    (p.split('\t').next().unwrap_or_default().to_string(), p)
                }
            };
            let entry = found
                .entry(key)
                .or_insert_with(|| (format!("{case}\t{what}"), 0));
            entry.1 += 1;
        }
    }
    println!("{total} cases, slowest {:.2?} ({})", slowest.0, slowest.1);
    for (name, (ok, n)) in &accepted {
        println!("{name}: {ok}/{n} past the first stage")
    }
    for (n, (what, hits)) in found.values().enumerate() {
        println!(
            "FAIL {}\t{hits}x\t{}",
            n + 1,
            what.chars().take(400).collect::<String>()
        );
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("{} distinct failures", found.len()).into())
    }
}
