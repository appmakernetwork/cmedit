//! Randomised terminal sessions against the deterministic editor core.
//!
//! Each case feeds a seeded stream of keys, mouse reports, pastes, replies,
//! raw bytes and resizes through `input::Decoder` into `Editor::update`.
//! After each batch the differential frame is replayed on the integrated
//! VT and compared with a full redraw. It must not carry a control sequence
//! taken from a document, the cursor must stay inside the buffer, and the
//! undo history must stay bounded. Effects are not interpreted, apart from
//! paste, so nothing touches files, the clipboard or a shell.
//!
//! Usage: editor_fuzz CASES [STEPS]. FUZZ_START moves to fresh seeds,
//! FUZZ_ONLY=SEED replays one case, FUZZ_TRACE prints its input and frames,
//! and FUZZ_SECS limits each case.
use cmedit_rs::{
    buffer::Buffer,
    config::Config,
    document::Document,
    editor::{Editor, Effect},
    formats::image::{Image, Mode},
    input::{Decoder, Key},
    picture::Plan,
    render::{Renderer, Screen, draw},
    vt::Vt,
};
use std::{
    collections::BTreeMap,
    panic::{self, AssertUnwindSafe},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

static PANIC: Mutex<String> = Mutex::new(String::new());
static CASE: Mutex<String> = Mutex::new(String::new());
static STARTED: AtomicU64 = AtomicU64::new(0);
static EDITING: AtomicU64 = AtomicU64::new(0);
static RASTERS: AtomicU64 = AtomicU64::new(0);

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
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
    fn chance(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// Sequences a document must never smuggle into the terminal.
const HOSTILE: [&str; 4] = ["\x1b]0;PWN", "\x1b[PWN", "\x1bPPWN", "\u{9b}PWN"];

fn documents() -> Vec<(&'static str, String)> {
    let mut long = String::new();
    for i in 0..300 {
        long.push_str(&format!(
            "{i:04} fn item_{i}(x: u32) -> u32 {{ x * {i} }} // 中文 é\n"
        ));
    }
    let wide =
        "中文字符 ｗｉｄｅ 😀👍🏽 👨‍👩‍👧 e\u{301}\u{302} ﷽ \u{200b}\u{200f}abc\u{202e}rtl\u{202c}\n";
    let hostile = "plain\x1b]0;PWN\x07 text\x1b[PWN\x1bPPWN\x1b\\ c1 \u{9b}PWN\x07\r\x08\x00\x7f\n\
         https://example.test/a\x1b]0;PWN\x07b link\n\t\ttabs\tand\x0bvt\x0cff\n";
    let csv = (0..60)
        .map(|r| {
            format!(
                "{r},\"quoted, {r}\",=SUM(A1:A{r}),中{r},\"multi\nline\",{}\n",
                "x".repeat(r % 17)
            )
        })
        .collect::<String>();
    vec![
        ("/fuzz/main.rs", long),
        ("/fuzz/wide.txt", wide.repeat(20)),
        ("/fuzz/hostile.txt", hostile.repeat(4)),
        ("/fuzz/table.csv", csv),
        ("/fuzz/tabs.tsv", "a\tb\tc\n1\t\t3\n\"x\ty\"\tz\n".repeat(10)),
        (
            "/fuzz/notes.md",
            "# Title\n\n- item *em* **strong** `code`\n> quote [link](http://x.test)\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n".repeat(8),
        ),
        ("/fuzz/one.py", format!("x = '{}'\n", "y".repeat(5000))),
        ("/fuzz/empty.txt", String::new()),
        ("/fuzz/page.html", "<html><body><p class=\"a\">Hi &amp; <b>there</b></p><!-- c --></body></html>\n".repeat(30)),
        ("/fuzz/data.json", "{\"a\": [1, 2.5e10, \"s\\u00e9\", null, {\"b\": true}]}\n".repeat(30)),
    ]
}

const CHARS: &[&str] = &[
    "a", "b", "Z", " ", "0", "9", "(", ")", "{", "}", "\"", "'", ",", ";", "=", "-", "/", "\\",
    "é", "中", "😀", "e\u{301}", "\u{200d}", "\u{fe0f}", "\t", "|", "#", "*", "`", ">", "<",
];
const KEYS: &[&str] = &[
    "\r",
    "\n",
    "\t",
    "\x7f",
    "\x08",
    "\x1b[Z",
    "\x1b",
    "\x00",
    "\x1b[A",
    "\x1b[B",
    "\x1b[C",
    "\x1b[D",
    "\x1b[H",
    "\x1b[F",
    "\x1b[2~",
    "\x1b[3~",
    "\x1b[5~",
    "\x1b[6~",
    "\x1bOP",
    "\x1bOQ",
    "\x1bOR",
    "\x1bOS",
    "\x1b[15~",
    "\x1b[17~",
    "\x1b[18~",
    "\x1b[19~",
    "\x1b[20~",
    "\x1b[21~",
    "\x1b[23~",
    "\x1b[24~",
    "\x1b[I",
    "\x1b[O",
    "\x1b[13;5u",
    "\x1b[9;5u",
    "\x1b[9;6u",
    "\x1b[13;2u",
    "\x1b[27u",
    "\x1b[127;5u",
];
const REPLIES: &[&str] = &[
    "\x1b[?1;5;1R",
    "\x1b[?62;22c",
    "\x1b[?64;4;22c",
    "\x1b[12;40R",
    "\x1b]11;rgb:0000/0000/0000\x1b\\",
    "\x1b]10;rgb:ffff/ffff/ffff\x07",
    "\x1b[?2026;2$y",
    "\x1b[?1016;1$y",
    "\x1bP1+r524742=382F382F38\x1b\\",
    "\x1b_Gi=31;OK\x1b\\",
    "\x1b[4;600;800t",
    "\x1b[6;16;8t",
    "\x1b[?u",
    "\x1b[?1u",
];

/// One seeded input batch as raw terminal bytes.
fn batch(r: &mut Rng, rows: usize, cols: usize, docs: &[(&str, String)]) -> Vec<u8> {
    let mut out = String::new();
    for _ in 0..1 + r.below(6) {
        match r.below(20) {
            0..=2 => out.push_str(r.pick(CHARS)),
            // Any printable ASCII, which reaches the picture tool hotkeys.
            3 | 4 => out.push((b' ' + r.below(95) as u8) as char),
            5..=8 => out.push_str(r.pick(KEYS)),
            9 => {
                // Ctrl letters, including the editor's menu and file commands.
                out.push((1 + r.below(26)) as u8 as char)
            }
            10 => {
                // Alt letters and Alt+punctuation.
                out.push('\x1b');
                out.push(*r.pick(&[
                    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p',
                    'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z', '.', ',', '/', '[', ']', '1',
                    '2', '0', '\x7f', '\r',
                ]));
            }
            11 => {
                let base = *r.pick(&["A", "B", "C", "D", "H", "F"]);
                let n = *r.pick(&["1", "2", "3", "5", "6", "15", "17", "23"]);
                if r.chance(2) {
                    out.push_str(&format!("\x1b[1;{}{base}", 2 + r.below(15)));
                } else {
                    out.push_str(&format!("\x1b[{n};{}~", 2 + r.below(15)));
                }
            }
            12..=14 => {
                // SGR mouse, sometimes outside the window or with a drag.
                let b = *r.pick(&[0, 1, 2, 3, 32, 33, 34, 35, 64, 65, 66, 67, 128, 129]);
                let m = *r.pick(&[0, 0, 0, 4, 8, 16]);
                let x = 1 + r.below(cols + 3);
                let y = 1 + r.below(rows + 3);
                let end = if r.chance(2) { 'M' } else { 'm' };
                out.push_str(&format!("\x1b[<{};{x};{y}{end}", b + m));
                if r.chance(3) {
                    // A complete click: press then release in place.
                    out.push_str(&format!("\x1b[<{};{x};{y}m", b + m));
                }
            }
            15 => {
                let x = 33 + r.below(cols + 3).min(200);
                let y = 33 + r.below(rows + 3).min(200);
                out.push_str("\x1b[M");
                out.push((32 + r.below(4)) as u8 as char);
                out.push(x as u8 as char);
                out.push(y as u8 as char);
            }
            16 => {
                // Bracketed paste of document text, including hostile bytes.
                let (_, text) = r.pick(docs);
                let start = r.below(text.len() + 1);
                let end = (start + r.below(400)).min(text.len());
                let piece = text.get(start..end).unwrap_or("paste");
                out.push_str("\x1b[200~");
                out.push_str(piece);
                out.push_str("\x1b[201~");
            }
            17 => out.push_str(r.pick(REPLIES)),
            18 => {
                // Kitty keyboard protocol with modifiers and event types.
                let code = *r.pick(&[97, 99, 118, 122, 13, 9, 27, 127, 57399, 57441, 0x4e2d]);
                out.push_str(&format!(
                    "\x1b[{code};{}:{}u",
                    1 + r.below(16),
                    1 + r.below(3)
                ));
            }
            _ => {
                let mut raw = Vec::new();
                for _ in 0..1 + r.below(8) {
                    raw.push(r.next() as u8);
                }
                return [out.into_bytes(), raw].concat();
            }
        }
    }
    out.into_bytes()
}

fn joiner(c: char) -> bool {
    matches!(c as u32, 0x200c | 0x200d | 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
}

/// Returns whether a row was skipped, after which the terminal is stale.
/// With `verify` off (graphics), only report whether the terminal is stale.
fn compare(vt: &Vt, e: &Editor, verify: bool) -> Result<bool, String> {
    let mut s = Screen::default();
    draw(e, &mut s);
    let mut skipped = false;
    for y in 0..s.rows {
        let row = vt.view(0, y);
        // Like the reference, a joiner or variation selector keeps a cell
        // of its own, which the VT (like most terminals) folds into the
        // previous glyph. Rows holding one are known to shift.
        if s.cells[y * s.cols..(y + 1) * s.cols]
            .iter()
            .any(|c| joiner(c.ch))
        {
            skipped = true;
            continue;
        }
        for x in 0..s.cols * usize::from(verify) {
            let want = s.cells[y * s.cols + x].ch;
            let got = row.get(x).map_or(' ', |g| g.ch);
            let same = got == want || (got == '\0' || got == ' ') && (want == '\0' || want == ' ');
            if !same {
                let line = |f: &dyn Fn(usize) -> char| (0..s.cols).map(f).collect::<String>();
                return Err(format!(
                    "frame differs at row {y} col {x}: drawn {want:?}, terminal {got:?}\n  drawn:    {:?}\n  terminal: {:?}",
                    line(&|x| s.cells[y * s.cols + x].ch),
                    line(&|x| row.get(x).map_or(' ', |g| g.ch)),
                ));
            }
        }
    }
    Ok(skipped)
}

fn check(e: &Editor) -> Result<(), String> {
    for d in &e.docs {
        let c = d.cursor;
        let lines = d.buffer.lines();
        if c.line >= lines || c.col > d.buffer.len(c.line) {
            return Err(format!("cursor {c:?} outside {lines} lines"));
        }
        let (a, b) = d.history_depths();
        if a > 1000 || b > 1000 {
            return Err(format!("history depths {a}/{b}"));
        }
        if let Some(img) = &d.image
            && img.pixels.len() != img.width * img.height
        {
            return Err(format!(
                "{}x{} picture holds {} pixels",
                img.width,
                img.height,
                img.pixels.len()
            ));
        }
    }
    Ok(())
}

/// Picture editing input: tools, swatches, sizes, strokes, menus, undo.
fn picture_batch(r: &mut Rng, rows: usize, cols: usize) -> Vec<u8> {
    let mut out = String::new();
    for _ in 0..1 + r.below(4) {
        match r.below(12) {
            0..=2 => out.push(*r.pick(&[
                'a', 'b', 'd', 'h', 'i', 'l', 'm', 'n', 'o', 'p', 'r', 's', 't', 'v', 'x', 'y',
                'z', 'A', 'R', 'T', '1', '4', '8', '[', ']', '{', '}', 'f', '#', 'c', 'C', 'j',
                'g', 'k', 'u', 'w',
            ])),
            3..=6 => {
                // A stroke: press, drag through a few points, release.
                let point = |r: &mut Rng| (1 + r.below(cols + 2), 1 + r.below(rows + 2));
                let button = *r.pick(&[0, 0, 0, 2]);
                let (x, y) = point(r);
                out.push_str(&format!("\x1b[<{button};{x};{y}M"));
                for _ in 0..r.below(6) {
                    let (x, y) = point(r);
                    out.push_str(&format!("\x1b[<{};{x};{y}M", button + 32));
                }
                let (x, y) = point(r);
                out.push_str(&format!("\x1b[<{button};{x};{y}m"));
            }
            7 => out.push_str(r.pick(&[
                "\r", "\t", "\x1a", "\x19", "\x04", "\x7f", "\x1b[3~", "\x1b[Z",
            ])),
            8 => {
                // The Edit menu (turns, crop, resize), then an item.
                out.push_str("\x1be");
                out.push(*r.pick(&['i', 'o', 'r', 'l', 'h', 'v', 't', 's', 'z', '\r']));
            }
            9 => out.push_str(r.pick(&["64\r", "200\t150\r", "0\r", "99999\r", "x\r", "50%\r"])),
            10 => out.push_str("\x1b[O\x1b[I"),
            _ => out.push_str(r.pick(&["\x1b", "e", "q", "\x1b[<64;5;5M", "\x1b[<65;5;5M"])),
        }
    }
    out.into_bytes()
}

/// Interpret the effects that feed back into the editor, like the driver.
fn drive(
    e: &mut Editor,
    mut pending: Vec<Effect>,
    raster: &mut Option<(Plan, usize)>,
    r: &mut Rng,
) {
    let mut rounds = 0;
    while let Some(effect) = pending.pop() {
        rounds += 1;
        if rounds > 16 {
            break;
        }
        match effect {
            Effect::Paste if !e.clipboard.is_empty() => {
                pending.extend(e.update(Key::Paste(e.clipboard.clone())))
            }
            // Starting a job replaces (and so cancels) the previous one.
            Effect::Raster(work) => match e.raster_plan(work) {
                Some(plan) => *raster = Some((plan, r.below(4))),
                None => e.cancel_raster(),
            },
            Effect::CancelPicture if e.raster_active() => {
                *raster = None;
                e.cancel_raster()
            }
            _ => {}
        }
    }
}

fn run(seed: u64, steps: usize, docs: &[(&str, String)]) -> Result<(), String> {
    let mut r = Rng(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1);
    let size = |r: &mut Rng| match r.below(6) {
        0 => (1 + r.below(4), 1 + r.below(12)),
        1 => (2 + r.below(8), 8 + r.below(30)),
        _ => (8 + r.below(50), 20 + r.below(180)),
    };
    let (mut rows, mut cols) = size(&mut r);
    let config = Config {
        wrap: r.chance(2),
        numbers: r.chance(2),
        whitespace: r.chance(3),
        spaces: r.chance(2),
        auto_indent: r.chance(2),
        tab_width: *r.pick(&[1, 2, 4, 8, 16]),
        readonly: r.chance(12),
        prose: r.chance(4),
        ..Config::default()
    };
    let mut e = Editor::new(rows, cols, config);
    for _ in 0..1 + r.below(3) {
        let (path, text) = r.pick(docs);
        let mut d = Document::new(Buffer::new(text), Default::default());
        d.path = Some(path.into());
        e.loaded(d);
    }
    let picture = r.chance(4);
    if picture {
        // A picture on a graphics terminal, often already in edit mode.
        let (w, h) = (1 + r.below(160), 1 + r.below(120));
        let mut d = Document::new(Buffer::new(""), Default::default());
        d.path = Some("/fuzz/photo.png".into());
        d.readonly = true;
        d.image = Some(
            Image {
                width: w,
                height: h,
                mode: Mode::Auto,
                kind: "PNG",
                zoom: 0,
                x: 0,
                y: 0,
                pixels: (0..w * h)
                    .map(|i| [i as u8, (i >> 3) as u8, (i % 13) as u8, (i % 7 * 40) as u8])
                    .collect(),
            }
            .into(),
        );
        e.loaded(d);
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;16;8t");
        if !r.chance(3) {
            e.update(Key::Char('e'));
        }
    }
    // A raster job finishes a few batches later, as on the worker.
    let mut raster: Option<(Plan, usize)> = None;
    let trace = std::env::var_os("FUZZ_TRACE").is_some();
    let mut decoder = Decoder::default();
    let mut renderer = Renderer::default();
    let mut vt = Vt::new(rows, cols, 0);
    vt.feed(b"\x1b[?7l");
    for step in 0..steps {
        if r.chance(40) {
            (rows, cols) = size(&mut r);
            e.resize(rows, cols);
            vt = Vt::new(rows, cols, 0);
            vt.feed(b"\x1b[?7l");
            renderer.invalidate();
        }
        if let Some((plan, wait)) = raster.take() {
            if wait == 0 {
                RASTERS.fetch_add(1, Ordering::Relaxed);
                let effects = e.raster_done(plan.run(|| false));
                drive(&mut e, effects, &mut raster, &mut r);
            } else {
                raster = Some((plan, wait - 1))
            }
        }
        let bytes = if picture && !r.chance(4) {
            if !e.editing_picture() && r.chance(3) {
                e.update(Key::Char('e'));
            }
            picture_batch(&mut r, rows, cols)
        } else {
            batch(&mut r, rows, cols, docs)
        };
        if trace {
            eprintln!("input {step} {:?}", String::from_utf8_lossy(&bytes));
        }
        let mut keys = decoder.feed(&bytes, r.chance(2));
        if r.chance(8) {
            keys.extend(decoder.finish());
        }
        for key in keys {
            if let Key::Reply(reply) = &key {
                e.caps.receive(reply);
                continue;
            }
            let effects = e.update(key);
            drive(&mut e, effects, &mut raster, &mut r);
        }
        check(&e).map_err(|m| format!("step {step}: {m}"))?;
        if e.editing_picture() {
            EDITING.fetch_add(1, Ordering::Relaxed);
        }
        if r.chance(3) || step + 1 == steps {
            let frame = renderer.frame(&e).to_string();
            if trace {
                eprintln!("step {step} {rows}x{cols} {:?}", frame);
            }
            if let Some(h) = HOSTILE.iter().find(|h| frame.contains(**h)) {
                return Err(format!("step {step}: frame carries {h:?}"));
            }
            // Graphical text replaces cells with images, so compare only
            // the cell plane, but replay every frame for later diffs.
            vt.feed(frame.as_bytes());
            let stale = compare(&vt, &e, !e.graphics())
                .map_err(|m| format!("step {step} ({rows}x{cols}): {m}"))?;
            if stale {
                renderer.invalidate()
            }
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let count: u64 = args.next().ok_or("Missing count")?.parse()?;
    let steps: usize = args.next().map(|s| s.parse()).transpose()?.unwrap_or(400);
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let limit = Duration::from_secs(env("FUZZ_SECS").unwrap_or(30));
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
                eprintln!("TIMEOUT\tseed {case}");
                std::process::abort();
            }
        }
    });
    let docs = documents();
    let mut found: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut slowest = (Duration::ZERO, 0);
    for &seed in &seeds {
        *CASE.lock().unwrap() = seed.to_string();
        let start = Instant::now();
        STARTED.store(clock.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
        let result = panic::catch_unwind(AssertUnwindSafe(|| run(seed, steps, &docs)));
        STARTED.store(0, Ordering::Relaxed);
        if start.elapsed() > slowest.0 {
            slowest = (start.elapsed(), seed)
        }
        let failure = match result {
            Ok(Ok(())) => continue,
            Ok(Err(m)) => m,
            Err(_) => format!("panic {}", PANIC.lock().unwrap()),
        };
        // Group by panic location or by the first words of the failure.
        let key = failure
            .split(['\t', ':', '\n'])
            .take(2)
            .collect::<Vec<_>>()
            .join(":");
        let key = if failure.starts_with("panic") {
            key
        } else {
            failure
                .split_once(": ")
                .map_or(failure.clone(), |(_, m)| m.chars().take(24).collect())
        };
        let entry = found.entry(key).or_insert_with(|| (failure.clone(), 0));
        entry.1 += 1;
        if entry.1 == 1 {
            eprintln!("seed {seed}: {failure}");
        }
    }
    println!(
        "{} cases of {steps} steps, slowest {:.2?} (seed {})",
        seeds.len(),
        slowest.0,
        slowest.1
    );
    println!(
        "{} steps editing a picture, {} raster jobs run",
        EDITING.load(Ordering::Relaxed),
        RASTERS.load(Ordering::Relaxed)
    );
    for (n, (what, hits)) in found.values().enumerate() {
        println!(
            "FAIL {}\t{hits}x\t{}",
            n + 1,
            what.lines().next().unwrap_or("")
        );
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("{} distinct failures", found.len()).into())
    }
}
