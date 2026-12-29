//! Deterministic mutation fuzzer for every untrusted-file parser.
//!
//! `format_fuzz COUNT FILE...` mutates each seed file COUNT times and feeds
//! the mutants to the parsers chosen by its extension. It reports every
//! distinct panic location, and a watchdog aborts on the first case that
//! runs longer than `FUZZ_SECS` (default 20). Set `FUZZ_OUT` to a directory
//! to keep each failing mutant and the case in progress. Run under `ulimit -v`
//! to catch unbounded allocation. `FUZZ_START` sets the first seed, and
//! `FUZZ_ONLY=SEED` replays one case.
use cmedit_rs::{
    formats::{deflate, docx::Book, image, inflate, office, pdf, rtf, svg, xml, zip},
    vector::{self, Matrix, font, pages::Source},
    vt::Vt,
};
use std::{
    collections::BTreeMap,
    fs,
    io::Cursor,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Returns whether the mutant got past the first parsing stage.
type Run = fn(&[u8]) -> bool;

fn none_font(_: &str, _: bool, _: bool) -> Option<Arc<font::Face>> {
    None
}
fn stop() -> bool {
    false
}
/// Rasterise at a small size so that the parsers, not pixels, dominate.
fn raster(scene: &vector::Scene) {
    let s = 160. / scene.width.max(scene.height).max(1.);
    let (w, h) = (
        ((scene.width * s).ceil() as usize).clamp(1, 400),
        ((scene.height * s).ceil() as usize).clamp(1, 400),
    );
    let _ = std::hint::black_box(vector::render(
        scene,
        w,
        h,
        Matrix::scale(s, s),
        [255; 4],
        &stop,
    ));
}

fn run_pdf(b: &[u8]) -> bool {
    let Ok(file) = pdf::Pdf::open(b.to_vec()) else {
        return false;
    };
    let mut drawn = false;
    for page in 0..file.len().min(3) {
        if let Ok(scene) = file.render(page, &none_font, &stop) {
            raster(&scene);
            drawn = true
        }
    }
    let _ = std::hint::black_box(pdf::read(b));
    drawn
}
fn run_docx(b: &[u8]) -> bool {
    let Ok(book) = Book::open(Cursor::new(b), &none_font, &stop) else {
        return false;
    };
    for page in 0..book.count().min(2) {
        if let Ok(scene) = book.render(page, &none_font, &stop) {
            raster(&scene)
        }
    }
    true
}
fn run_office(b: &[u8]) -> bool {
    std::hint::black_box(office::open(Cursor::new(b))).is_ok()
}
fn run_zip(b: &[u8]) -> bool {
    let Ok(mut archive) = zip::Archive::open(Cursor::new(b)) else {
        return false;
    };
    let names: Vec<String> = archive
        .entries
        .iter()
        .take(64)
        .map(|e| e.name.clone())
        .collect();
    let mut read = 0;
    for name in names {
        read += std::hint::black_box(archive.member(&name)).is_ok() as usize
    }
    std::hint::black_box(archive.listing());
    read > 0
}
fn run_svg(b: &[u8]) -> bool {
    let Ok(text) = svg::decode(b) else {
        return false;
    };
    let Ok(scene) = svg::parse_with_fonts(&text, &|_| None, &none_font, &stop) else {
        return false;
    };
    raster(&scene);
    true
}
fn run_font(b: &[u8]) -> bool {
    let bytes: Arc<[u8]> = b.into();
    let mut parsed = false;
    for i in 0..font::face_count(&bytes).min(4) {
        if let Some(face) = font::Face::parse(bytes.clone(), i) {
            parsed = true;
            for g in 0..face.count.min(400) {
                std::hint::black_box((face.path(g), face.advance(g)));
            }
        }
    }
    parsed
}
fn run_rtf(b: &[u8]) -> bool {
    std::hint::black_box(rtf::read(&String::from_utf8_lossy(b))).is_ok()
}
fn run_xml(b: &[u8]) -> bool {
    for event in xml::parse(&String::from_utf8_lossy(b)).take(1_000_000) {
        std::hint::black_box(event);
    }
    true
}
fn run_vt(b: &[u8]) -> bool {
    let mut vt = Vt::new(24, 80, 200);
    vt.set_host(Some((8, 16)), true);
    for (i, chunk) in b.chunks(97).enumerate() {
        std::hint::black_box(vt.feed(chunk));
        if i == 5 {
            vt.resize(13, 41)
        }
    }
    true
}
fn run_inflate(b: &[u8]) -> bool {
    let raw = std::hint::black_box(inflate::raw(b, 1 << 24)).is_ok();
    std::hint::black_box(inflate::zlib(b, 1 << 24)).is_ok() || raw
}
fn run_image(b: &[u8]) -> bool {
    let Ok(img) = image::read(b) else {
        return false;
    };
    assert_eq!(img.pixels.len(), img.width * img.height);
    true
}

fn targets(path: &Path) -> Vec<(&'static str, Run)> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => vec![("pdf", run_pdf)],
        "docx" => vec![("docx", run_docx), ("office", run_office)],
        "xlsx" | "odt" | "ods" | "epub" => vec![("office", run_office), ("zip", run_zip)],
        "zip" => vec![("zip", run_zip), ("office", run_office)],
        "svg" => vec![("svg", run_svg)],
        "ttf" | "otf" | "ttc" | "cff" | "pfa" | "pfb" | "t1" => vec![("font", run_font)],
        "rtf" => vec![("rtf", run_rtf)],
        "xml" => vec![("xml", run_xml)],
        "bin" | "vt" => vec![("vt", run_vt)],
        "deflate" | "zlib" => vec![("inflate", run_inflate)],
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "jxl" | "bmp" | "ppm" => {
            vec![("image", run_image)]
        }
        _ => vec![],
    }
}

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
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

const NUMBERS: [&[u8]; 12] = [
    b"0",
    b"-1",
    b"65535",
    b"65536",
    b"2147483647",
    b"4294967296",
    b"-2147483648",
    b"99999999999999999999",
    b"1e308",
    b"NaN",
    b"0.000001",
    b"-0",
];

/// Replace one ASCII number with a boundary value. Text formats keep their
/// structure, so this reaches far deeper than random bytes.
fn numbers(bytes: &mut Vec<u8>, r: &mut Rng) -> bool {
    let runs: Vec<(usize, usize)> = {
        let mut v = Vec::new();
        let mut i = 0;
        while i < bytes.len() && v.len() < 4096 {
            if bytes[i].is_ascii_digit() {
                let s = i;
                while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1
                }
                v.push((s, i))
            }
            i += 1
        }
        v
    };
    if runs.is_empty() {
        return false;
    }
    let (s, e) = runs[r.below(runs.len())];
    bytes.splice(s..e, NUMBERS[r.below(NUMBERS.len())].iter().copied());
    true
}

fn mutate_flat(data: &[u8], r: &mut Rng, kind: u64) -> Vec<u8> {
    let mut b = data.to_vec();
    if b.is_empty() {
        return b;
    }
    match kind {
        0 | 2 => {
            for _ in 0..=r.below(8) {
                let i = r.below(b.len());
                b[i] = r.next() as u8
            }
            if kind == 2 {
                b.truncate(r.below(b.len()))
            }
        }
        1 => b.truncate(r.below(b.len())),
        3 => {
            if !numbers(&mut b, r) {
                let i = r.below(b.len());
                b[i] ^= 1 << r.below(8)
            }
        }
        _ => {
            // Duplicate or delete a chunk, which shifts every later offset.
            let s = r.below(b.len());
            let n = 1 + r.below((b.len() - s).min(512));
            if r.next() & 1 == 0 {
                let chunk = b[s..s + n].to_vec();
                let at = r.below(b.len());
                b.splice(at..at, chunk);
            } else {
                b.drain(s..s + n);
            }
        }
    }
    b
}

/// Rebuild a ZIP with one stored member mutated, so that XML inside
/// Office, ODF and EPUB packages is reached with valid checksums.
fn mutate_member(data: &[u8], r: &mut Rng) -> Option<Vec<u8>> {
    rebuild(data, Some(r))
}
/// Store every member again, mutating one of them when `r` is given.
/// Markup members are chosen three times out of four.
fn rebuild(data: &[u8], r: Option<&mut Rng>) -> Option<Vec<u8>> {
    let mut archive = zip::Archive::open(Cursor::new(data)).ok()?;
    let names: Vec<String> = archive
        .entries
        .iter()
        .filter(|e| !e.directory)
        .map(|e| e.name.clone())
        .collect();
    if names.is_empty() {
        return None;
    }
    let mut r = r;
    let target = r.as_mut().map(|r| {
        let markup: Vec<usize> = (0..names.len())
            .filter(|&i| {
                let n = names[i].to_ascii_lowercase();
                [".xml", ".rels", ".opf", ".ncx", ".xhtml", ".html", ".htm"]
                    .iter()
                    .any(|e| n.ends_with(e))
            })
            .collect();
        if !markup.is_empty() && r.below(4) != 0 {
            markup[r.below(markup.len())]
        } else {
            r.below(names.len())
        }
    });
    let mut members = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut body = archive.member(name).ok()?;
        if let Some(r) = r.as_mut()
            && target == Some(i)
        {
            let kind = [0, 3, 3, 4][r.below(4)];
            body = mutate_flat(&body, r, kind)
        }
        members.push((name.clone(), body))
    }
    Some(stored_zip(&members))
}
fn stored_zip(members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, body) in members {
        let offset = out.len() as u32;
        let crc = inflate::crc32(body);
        let header = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes())
            }
            h.extend(20u16.to_le_bytes());
            h.extend([0; 4]); // flags, stored
            h.extend([0; 4]); // time, date
            h.extend(crc.to_le_bytes());
            h.extend((body.len() as u32).to_le_bytes());
            h.extend((body.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0; 2]);
            if central {
                h.extend([0; 6]); // comment length, disk, internal attributes
                h.extend([0; 4]);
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

const OPERATORS: [&[u8]; 56] = [
    b"q", b"Q", b"cm", b"re", b"f", b"S", b"s", b"B*", b"f*", b"BT", b"ET", b"Tf", b"Td", b"TD",
    b"Tm", b"T*", b"TJ", b"Tj", b"'", b"Do", b"sh", b"gs", b"w", b"W", b"W*", b"n", b"m", b"l",
    b"c", b"v", b"h", b"BI", b"ID", b"EI", b"d0", b"d1", b"Tz", b"TL", b"Tr", b"Tc", b"scn",
    b"SCN", b"cs", b"CS", b"g", b"rg", b"k", b"d", b"BDC", b"EMC", b"[", b"]", b"<<", b">>", b"(",
    b"<",
];

/// Flate streams in file order as (dictionary start, data start, data end).
/// Streams with any other filter are left alone.
fn flate_streams(b: &[u8]) -> Vec<(usize, usize, usize)> {
    let find = |from: usize, needle: &[u8]| {
        b.get(from..)?
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|i| from + i)
    };
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(p) = find(at, b"stream") {
        at = p + 6;
        if p >= 3 && &b[p - 3..p] == b"end" {
            continue;
        }
        let Some(dict) = b[..p].windows(3).rposition(|w| w == b"obj").map(|i| i + 3) else {
            continue;
        };
        let head = &b[dict..p];
        let other = [
            &b"DCT"[..],
            b"ASCII",
            b"LZW",
            b"RunLength",
            b"JBIG2",
            b"JPX",
            b"CCITT",
        ];
        if !head.windows(11).any(|w| w == b"FlateDecode")
            || other.iter().any(|o| head.windows(o.len()).any(|w| w == *o))
        {
            continue;
        }
        let mut start = p + 6;
        start += usize::from(b.get(start) == Some(&b'\r'));
        start += usize::from(b.get(start) == Some(&b'\n'));
        let Some(mut end) = find(start, b"endstream") else {
            break;
        };
        at = end;
        while end > start && matches!(b[end - 1], b'\r' | b'\n') {
            end -= 1
        }
        out.push((dict, start, end));
    }
    out
}

/// Replace a direct `/Length` value. An indirect length stays stale, which
/// the reader recovers from by scanning for `endstream`.
fn set_length(dict: &mut Vec<u8>, n: usize) {
    let Some(i) = dict.windows(7).position(|w| w == b"/Length") else {
        return;
    };
    let mut s = i + 7;
    if dict.get(s).is_some_and(|c| c.is_ascii_alphanumeric()) {
        return;
    }
    while dict.get(s).is_some_and(|c| c.is_ascii_whitespace()) {
        s += 1
    }
    let mut e = s;
    while dict.get(e).is_some_and(|c| c.is_ascii_digit()) {
        e += 1
    }
    let rest = &dict[e..];
    let indirect = rest
        .iter()
        .skip_while(|c| c.is_ascii_whitespace())
        .skip_while(|c| c.is_ascii_digit())
        .find(|c| !c.is_ascii_whitespace())
        == Some(&b'R');
    if e > s && !indirect {
        dict.splice(s..e, n.to_string().into_bytes());
    }
}

/// Decode, mutate one stream's content and compress it again, so that
/// content operators, embedded fonts and object streams are reached.
fn mutate_content(data: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut b = data.to_vec();
    if b.is_empty() {
        return b;
    }
    match r.below(6) {
        0 => {
            if !numbers(&mut b, r) {
                b = mutate_flat(&b, r, 0)
            }
        }
        1 | 2 => {
            // Replace a whitespace-delimited token with an operator.
            let starts: Vec<usize> = (0..b.len())
                .filter(|&i| {
                    !b[i].is_ascii_whitespace() && (i == 0 || b[i - 1].is_ascii_whitespace())
                })
                .take(65536)
                .collect();
            if let Some(&s) = starts.get(r.below(starts.len())) {
                let mut e = s;
                while e < b.len() && !b[e].is_ascii_whitespace() {
                    e += 1
                }
                b.splice(s..e, OPERATORS[r.below(OPERATORS.len())].iter().copied());
            }
        }
        3 => {
            // Repeat one line many times to exercise the operator budgets.
            let lines: Vec<&[u8]> = b.split(|&c| c == b'\n').collect();
            let line = lines[r.below(lines.len())].to_vec();
            let at = r.below(b.len());
            let times = [2, 50, 3000][r.below(3)];
            let mut chunk = Vec::new();
            for _ in 0..times {
                chunk.extend(&line);
                chunk.push(b'\n')
            }
            b.splice(at..at, chunk);
        }
        4 => b = mutate_flat(&b, r, 4),
        _ => b = mutate_flat(&b, r, 0),
    }
    b
}

/// Recompress every Flate stream, mutating one of them when `r` is given.
fn rebuild_pdf(data: &[u8], r: Option<&mut Rng>) -> Option<Vec<u8>> {
    let streams = flate_streams(data);
    if streams.is_empty() {
        return None;
    }
    let mut r = r;
    let target = r.as_mut().map(|r| r.below(streams.len()));
    let mut out = Vec::with_capacity(data.len() + 1024);
    let mut copied = 0;
    for (i, &(dict, start, end)) in streams.iter().enumerate() {
        let Ok(mut body) = inflate::zlib(&data[start..end], 1 << 24) else {
            continue;
        };
        if let Some(r) = r.as_mut()
            && target == Some(i)
        {
            body = mutate_content(&body, r)
        }
        let mut z = deflate::Zlib::default();
        let mut packed = z.feed(&body);
        packed.extend(z.finish());
        out.extend(&data[copied..dict]);
        let mut head = data[dict..start].to_vec();
        set_length(&mut head, packed.len());
        out.extend(head);
        out.extend(packed);
        copied = end;
    }
    out.extend(&data[copied..]);
    Some(out)
}

fn mutate(data: &[u8], seed: u64, zipped: bool) -> Vec<u8> {
    let mut r = Rng(seed.wrapping_mul(2654435761).wrapping_add(1));
    let kind = seed % 6;
    // Packages reject most flat mutations at the checksum, so half of
    // their cases mutate a member instead.
    if kind >= 3
        && zipped
        && let Some(b) = mutate_member(data, &mut r)
    {
        return b;
    }
    if kind >= 3
        && data.starts_with(b"%PDF")
        && let Some(b) = rebuild_pdf(data, Some(&mut r))
    {
        return b;
    }
    mutate_flat(data, &mut r, kind.min(4))
}

static STARTED: AtomicU64 = AtomicU64::new(0);
static CASE: Mutex<String> = Mutex::new(String::new());
static PANIC: Mutex<String> = Mutex::new(String::new());

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let count: u64 = args
        .next()
        .ok_or("Missing count")?
        .to_string_lossy()
        .parse()?;
    let files: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let limit = Duration::from_secs(env("FUZZ_SECS").unwrap_or(20));
    let out = std::env::var_os("FUZZ_OUT").map(PathBuf::from);
    let seeds: Vec<u64> = match env("FUZZ_ONLY") {
        Some(s) => vec![s],
        None => {
            let first = env("FUZZ_START").unwrap_or(1);
            (first..first + count).collect()
        }
    };
    if let Some(dir) = &out {
        fs::create_dir_all(dir)?
    }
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
    {
        let out = out.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let started = STARTED.load(Ordering::Relaxed);
                let now = clock.elapsed().as_millis() as u64;
                if started != 0 && now.saturating_sub(started) > limit.as_millis() as u64 {
                    let case = CASE.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    eprintln!("TIMEOUT\t{case}");
                    if let Some(dir) = &out {
                        let _ = fs::write(dir.join("timeout.txt"), &case);
                    }
                    std::process::abort();
                }
            }
        });
    }
    let mut found: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let (mut total, mut slowest) = (0u64, (Duration::ZERO, String::new()));
    let mut accepted: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for path in &files {
        let source = fs::read(path)?;
        let zipped = source.starts_with(b"PK\x03\x04");
        // A broken rebuild would silently waste the member mutations.
        if zipped
            && let Some(copy) = rebuild(&source, None)
            && run_office(&source) != run_office(&copy)
        {
            return Err(format!("Stored copy of {} is not equivalent", path.display()).into());
        }
        if source.starts_with(b"%PDF")
            && let Some(copy) = rebuild_pdf(&source, None)
            && run_pdf(&source) != run_pdf(&copy)
        {
            return Err(format!("Recompressed {} is not equivalent", path.display()).into());
        }
        for (name, run) in targets(path) {
            for &seed in &seeds {
                let mutant = mutate(&source, seed, zipped);
                let case = format!("{name}\t{}\t{seed}", path.display());
                if let Some(dir) = &out {
                    // Kept so that an abort from memory exhaustion or the
                    // watchdog still leaves its reproducer behind.
                    fs::write(dir.join("current.bin"), &mutant)?;
                }
                *CASE.lock().unwrap() = case.clone();
                let start = Instant::now();
                STARTED.store(clock.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
                let result = panic::catch_unwind(AssertUnwindSafe(|| run(&mutant)));
                STARTED.store(0, Ordering::Relaxed);
                let elapsed = start.elapsed();
                if elapsed > slowest.0 {
                    slowest = (elapsed, case.clone())
                }
                total += 1;
                let tally = accepted.entry(name).or_default();
                tally.0 += matches!(result, Ok(true)) as u64;
                tally.1 += 1;
                if result.is_err() {
                    let what = PANIC.lock().unwrap().clone();
                    let place = what.split('\t').next().unwrap_or_default().to_string();
                    let entry = found
                        .entry(place)
                        .or_insert_with(|| (format!("{what}\t{case}"), 0));
                    entry.1 += 1;
                    if entry.1 == 1
                        && let Some(dir) = &out
                    {
                        let stem = path.file_name().unwrap().to_string_lossy();
                        fs::write(dir.join(format!("{name}-{stem}-{seed}.bin")), &mutant)?;
                    }
                }
            }
        }
    }
    println!("{total} cases, slowest {:.2?} ({})", slowest.0, slowest.1);
    for (name, (ok, n)) in &accepted {
        println!("{name}: {ok}/{n} mutants parsed")
    }
    for (n, (what, hits)) in found.values().enumerate() {
        println!("PANIC {}\t{hits}x\t{what}", n + 1);
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("{} distinct panic locations", found.len()).into())
    }
}
