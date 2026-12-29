//! QuickLookSpec loader tests. All file IO takes place inside a fresh
//! directory. These ZIPs are the original inputs, including their zero CRCs.
use super::{
    Cancellation, Driver, Editor, Entry, Icon, Kind, Options, Pdf, Preview, Request, Result,
    eligible, extension, mini_lines, mini_page, package, preview, resolve, word,
};
use crate::{
    folder::{
        Visit,
        original_dir_sort::{folder, get, gfx},
    },
    formats::{inflate::crc32, zip::original_archive::package as archive},
    input::Key,
    original::{Checks, Scratch, encode::solid},
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const PDF: &[u8] = include_bytes!("../fixtures/quick_look/two.pdf");
const DOCX: &[u8] = include_bytes!("../fixtures/quick_look/letter.docx");
const ODT: &[u8] = include_bytes!("../fixtures/quick_look/report.odt");
const EPUB: &[u8] = include_bytes!("../fixtures/quick_look/book.epub");
const CHAPTER: &[u8] = include_bytes!("../fixtures/quick_look/nocover.epub");
const PNG: &[u8] = include_bytes!("../fixtures/quick_look/image.png");

// Only used on the four fixed, uncompressed fixtures. Compute the CRC
// of the same bytes without changing either the XML or the image streams.
fn checksummed(src: &[u8]) -> Vec<u8> {
    let word = |i| u32::from_le_bytes(src[i..i + 4].try_into().unwrap()) as usize;
    let short = |i| u16::from_le_bytes(src[i..i + 2].try_into().unwrap()) as usize;
    let mut out = src.to_vec();
    let mut cd = word(src.len() - 6);
    while word(cd) == 0x02014b50 {
        let offset = word(cd + 42);
        assert_eq!(word(offset), 0x04034b50);
        assert_eq!(short(offset + 8), 0);
        let pos = offset + 30 + short(offset + 26) + short(offset + 28);
        let crc = crc32(&src[pos..pos + word(cd + 20)]).to_le_bytes();
        for field in [offset + 14, cd + 16] {
            assert_eq!(word(field), 0);
            out[field..field + 4].copy_from_slice(&crc);
        }
        cd += 46 + short(cd + 28) + short(cd + 30) + short(cd + 32);
    }
    assert_eq!(word(cd), 0x06054b50);
    out
}
fn options(stop: &Cancellation, thumb: bool, page: usize) -> Options<'_> {
    Options {
        pixels: if thumb { (96, 128) } else { (800, 600) },
        cells: (80, 30),
        page,
        thumb,
        stop,
    }
}
fn load(path: &Path, thumb: bool, page: usize) -> Result<Preview> {
    let start = Instant::now();
    let result =
        options(&Cancellation::default(), thumb, page).load(path, Kind::of(path, path.is_dir()));
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "preview loader stalled"
    );
    result
}
fn thumb(path: &Path) -> Result<Preview> {
    load(path, true, 0)
}
fn open(path: &Path) -> Result<Preview> {
    load(path, false, 0)
}
fn picture(v: &Preview, w: usize, h: usize) -> bool {
    !v.card
        && v.image.as_ref().is_some_and(|im| {
            (1..=w).contains(&im.width)
                && (1..=h).contains(&im.height)
                && im.pixels.len() == im.width * im.height
        })
}
fn mini(t: &mut Checks) {
    let rows = |s: &[u8]| preview::lines(s).and_then(|ls| mini_lines(&ls).ok());
    t.ok(
        8822,
        rows(b"a\tb\nc").is_some_and(|v| v == ["a    b", "c"])
            && rows(&b"line\n".repeat(50)).is_some_and(|v| v.len() == 20)
            && rows(&[b'y'; 300]).is_some_and(|v| v == ["y".repeat(80)])
            && rows(b"x\0y").is_none()
            && rows(b"  \n\t\n").is_none(),
    );
    t.ok(
        8823,
        mini_page(&["hello".into(), "world".into()], 96, 128)
            .is_ok_and(|im| im.pixels.len() == 96 * 128)
            && mini_page(&["x".into()], 4, 4).is_err(),
    );
    let side = |h| {
        Options {
            pixels: (980, h * 20),
            cells: (98, h),
            page: 0,
            thumb: false,
            stop: &Cancellation::default(),
        }
        .card(Icon::Folder, String::new(), vec![String::new(); 4])
        .unwrap()
        .image
        .map_or(0, |im| im.width)
    };
    t.eq(8805, [side(26), side(6), side(3)], [192, 20, 0]);
}
fn kinds(t: &mut Checks, root: &Scratch) {
    let kind = |name: &str| Kind::of(Path::new(name), false);
    t.ok(
        8790,
        ["a.png", "b.JPG", "c.webp", "d.jxl", "e.svg", "f.gif"]
            .into_iter()
            .all(|p| kind(p) == Kind::Image),
    );
    let xlsx = archive(&[
        (
            "xl/workbook.xml",
            r#"<workbook><sheets><sheet name="Data" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet><sheetData><row><c r="A1"><v>7</v></c></row></sheetData></worksheet>"#,
        ),
    ]);
    let ext = |p: &str| extension(Path::new(p));
    let book = root.file("a.epub", checksummed(EPUB));
    let sheet = root.file("a.xlsx", xlsx);
    let document = root.file("a.docx", checksummed(DOCX));
    let package_file = root.file("a.odp", checksummed(ODT));
    let text_file=root.file("a.odt",archive(&[("content.xml",r#"<office:document-content><office:body><office:text><text:p>A</text:p></office:text></office:body></office:document-content>"#)]));
    t.eq(
        8791,
        [
            kind("a.pdf") == Kind::Pdf,
            word(&ext("a.docx")),
            open(&book).is_ok_and(|p| p.facts.starts_with("EPUB")),
            open(&text_file).is_ok_and(|p| p.facts == "ODT"),
            open(&sheet).is_ok_and(|p| p.facts == "XLSX"),
            package(&ext("a.odp"))
                && open(&package_file).is_ok_and(|p| p.facts == "Embedded preview"),
        ],
        [true; 6],
    );
    t.ok(
        8792,
        ["a.hs", "notes", "a.txt"].iter().all(|name| {
            open(&root.file(name, "sample")).is_ok_and(|v| !v.card && v.lines == ["sample"])
        }),
    );
    t.ok(
        8793,
        Kind::of(Path::new("x.pdf"), true) == Kind::Directory
            && open(&root.file("a.zip", b"zip")).is_ok_and(|v| v.card),
    );
    let doc_thumb = |name: &str| {
        let e = Entry::new(name.into(), false, 0, 0);
        e.kind != Kind::Image && eligible(&e)
    };
    // A heavy preview rasterises a page. The EPUB decodes a bitmap directly.
    let heavy = |p: &Path| {
        thumb(p)
            .ok()
            .and_then(|v| v.image)
            .map(|v| v.kind == "Vector")
    };
    t.eq(
        8876,
        (
            [
                "a.pdf", "b.docx", "c.epub", "d.odt", "e.odp", "f.txt", "g.md", "LICENSE",
            ]
            .into_iter()
            .all(doc_thumb),
            ["a.hs", "b.zip", "c.png"].into_iter().any(doc_thumb),
            heavy(&root.file("a.pdf", PDF)),
            heavy(&document),
            heavy(&book),
        ),
        (true, false, Some(true), Some(true), Some(false)),
    );
}
pub(crate) fn run(t: &mut Checks) {
    let root = Scratch::new();
    mini(t);
    kinds(t, &root);
    loaders(t, &root);
    session(t, &root);
}

fn loaders(t: &mut Checks, root: &Scratch) {
    let txt = root.file("notes.txt", "Dear diary,\n\tToday I wrote a test.\n");
    let pdf = root.file("two.pdf", PDF);
    let bad = root.file("broken.pdf", "%PDF-1.4 this is not a PDF at all");
    let word = root.file("letter.docx", DOCX);
    let epub = root.file("book.epub", EPUB);
    let chapter = root.file("nocover.epub", CHAPTER);
    let odt = root.file("report.odt", ODT);
    let bin = root.file("data.txt", [0, 1, 2, 3, 0, 255]);
    let image = root.file("image.png", PNG);
    let sub = root.0.join("sub");
    fs::create_dir_all(sub.join("inner")).unwrap();
    root.file("sub/a.bin", [7; 100]);
    let valid = |v: &Preview| picture(v, 96, 128);
    t.ok(8877, thumb(&txt).as_ref().is_ok_and(valid));
    t.ok(8878, thumb(&bin).is_err());
    #[cfg(unix)]
    {
        let fifo = root.0.join("pipe.txt");
        assert!(
            std::process::Command::new("mkfifo")
                .arg("-m")
                .arg("600")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let h = thread::spawn(move || {
            let small = thumb(&fifo);
            let large = open(&fifo);
            tx.send((small.is_err(), large)).ok();
        });
        let result = rx.recv_timeout(Duration::from_secs(20));
        t.ok(8879, result.as_ref().is_ok_and(|v| v.0));
        t.ok(8895, result.is_ok());
        if result.is_ok() {
            h.join().unwrap()
        }
    }
    t.ok(
        8880,
        thumb(&pdf).is_ok_and(|v| valid(&v) && v.image.is_some_and(|a| a.height > a.width)),
    );
    t.ok(8881, thumb(&bad).is_err());
    t.eq(8882, thumb(&word).as_ref().map(valid), Ok(true));
    for (id, file, dims) in [
        (8883, &epub, (60, 90)),
        (8884, &chapter, (30, 60)),
        (8885, &odt, (50, 70)),
    ] {
        // These small sources all fit without downsampling.
        t.eq(
            id,
            thumb(file).map(|v| (valid(&v), v.image.map(|a| (a.width, a.height)))),
            Ok((true, Some(dims))),
        );
    }
    t.ok(8886, thumb(&root.file("short.epub", &EPUB[..40])).is_err());
    let files = super::super::folder::listing(&root.0, &|| false).unwrap();
    let listed = files.iter().find(|e| e.path == txt).unwrap();
    t.ok(
        8887,
        open(&txt).is_ok_and(|v| {
            v.image.is_none() && v.lines.first().is_some_and(|s| s == "Dear diary,")
        }) && listed.bytes == 35
            && listed.mtime > 0,
    );
    t.ok(
        8888,
        open(&root.file("m.hs", "module Main where\nmain = pure ()\n"))
            .is_ok_and(|v| v.runs.first().is_some_and(|r| !r.is_empty())),
    );
    t.ok(8889, open(&bin).is_ok_and(|v| v.card));
    t.ok(
        8890,
        open(&pdf).is_ok_and(|v| picture(&v, 800, 600) && v.pages == 2),
    );
    t.ok(
        8891,
        load(&pdf, false, 1).is_ok_and(|v| v.image.is_some() && v.pages == 2),
    );
    t.ok(8892, open(&bad).is_err_and(|msg| !msg.is_empty()));
    t.ok(
        8893,
        open(&image).is_ok_and(|v| picture(&v, 800, 600) && v.facts.contains("64 × 32")),
    );
    t.ok(
        8894,
        open(&sub).is_ok_and(|v| {
            v.card
                && ["1 folder", "1 file"]
                    .iter()
                    .all(|s| v.lines.iter().any(|l| l.contains(s)))
        }),
    );
    let mode = |p: Preview| {
        if p.image.is_some() && !p.card {
            "picture".into()
        } else {
            p.facts
        }
    };
    t.eq(8896, open(&word).map(mode), Ok("picture".to_owned()));
    t.ok(
        8897,
        open(&odt).is_ok_and(|v| v.lines.iter().any(|s| s.contains("An ODF paragraph."))),
    );
    t.eq(8898, open(&epub).map(mode), Ok("picture".to_owned()));
    let missing = open(&root.0.join("gone.txt")).err();
    t.ok(8899, missing.is_some());
    t.ok(
        8900,
        missing.is_some_and(|s| {
            !s.contains(root.0.to_str().unwrap())
                && !s.contains("openFile")
                && !s.contains("gone.txt")
        }),
    );
    t.eq(
        8901,
        open(&root.0.join("missing/x.bin")).err(),
        Some("the file is no longer there"),
    );
    limits(t, root, &pdf);
}
#[test]
fn document_previews_with_only_the_zip_checksums_repaired() {
    let root = Scratch::new();
    for (name, src, want) in [
        ("book.epub", EPUB, (60, 90)),
        ("nocover.epub", CHAPTER, (30, 60)),
        ("report.odt", ODT, (50, 70)),
    ] {
        let path = root.file(name, checksummed(src));
        let img = thumb(&path).unwrap().image.unwrap();
        assert_eq!((img.width, img.height), want);
        let p = open(&path).unwrap();
        if name == "report.odt" {
            assert_eq!(p.facts, "ODT");
            assert!(
                p.lines
                    .iter()
                    .any(|line| line.contains("An ODF paragraph."))
            );
            assert!(p.image.is_none());
        } else {
            assert!(picture(&p, 800, 600));
        }
    }
    let path = root.file("letter.docx", checksummed(DOCX));
    assert!(picture(&thumb(&path).unwrap(), 96, 128));
    assert!(picture(&open(&path).unwrap(), 800, 600));
}
fn limits(t: &mut Checks, root: &Scratch, ordinary: &Path) {
    // Change both content streams of the same two-page PDF.
    let ops = "0 0 1 1 re f ".repeat(200000);
    let many = std::str::from_utf8(PDF)
        .unwrap()
        .replace("/Length 29", &format!("/Length {}", ops.len()))
        .replace("1 0 0 rg 100 100 300 500 re f", &ops);
    let path = root.file("many.pdf", &many);
    t.ok(8902, thumb(&path).is_err());
    let file = Pdf::open(many.into_bytes()).unwrap();
    t.ok(
        8903,
        file.preview_limited(0, &resolve, &|| false, true, 10)
            .is_err_and(|msg| msg.contains("too complex")),
    );
    let small = options(&Cancellation::default(), true, 0).load_bounded(ordinary, Kind::Pdf, 100);
    t.eq(8904, small.err(), Some("File exceeds preview size limit"));
    t.ok(
        8905,
        open(&path).is_err_and(|msg| msg.contains("too complex")),
    );
    let plain = Pdf::open(PDF.to_vec()).unwrap();
    t.ok(
        8906,
        plain.len() == 2 && plain.preview(0, &resolve, &|| false, false).is_ok(),
    );
}

fn ready(driver: &mut Driver, e: &mut Editor) -> Arc<Preview> {
    let start = Instant::now();
    loop {
        driver.tick(e);
        if let Some((key, v)) = &folder(e).look.as_ref().unwrap().result
            && Some(*key) == Request::current(e)
        {
            return v.clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "Quick Look worker stalled"
        );
        thread::yield_now();
    }
}
fn panel(file: &Path, session: u64) -> Editor {
    let mut e = gfx(40, 120);
    e.folder_ready(
        file.parent().unwrap().into(),
        vec![Entry::new(
            file.into(),
            false,
            file.metadata().unwrap().len(),
            0,
        )],
        Visit::Open,
    );
    get(&mut e).reveal(file);
    get(&mut e).session = session - 1;
    e.update(Key::Char(' '));
    assert_eq!(Request::current(&e).unwrap().session, session);
    e
}
fn session(t: &mut Checks, root: &Scratch) {
    let photo = root.file(
        "photo.png",
        crate::original::encode::png(&solid(40, 20, [200; 4])),
    );
    let mut e = panel(&photo, 1);
    let mut driver = Driver::default();
    let first = ready(&mut driver, &mut e);
    let key = Request::current(&e).unwrap();
    // Drain the completed result channel before asking for the same
    // request again. A Worker can report running until that final poll.
    let start = Instant::now();
    while driver.running() {
        driver.tick(&mut e);
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::yield_now();
    }
    get(&mut e).look.as_mut().unwrap().result = None;
    let hit = driver.tick(&mut e);
    t.ok(
        8862,
        hit && first.image.is_some()
            && driver
                .cache
                .iter()
                .any(|(k, v)| *k == key && Arc::ptr_eq(v, &first))
            && preview::shown(&e).is_some_and(|p| std::ptr::eq(p, &*first)),
    );

    let file = root.file("kept.pdf", PDF);
    let mut e = panel(&file, 7);
    let mut driver = Driver::default();
    let first = ready(&mut driver, &mut e);
    let catalog = first.pdf_source.as_ref().expect("missing test catalog");
    let selected = folder(&e).active().unwrap();
    let first_req = Request::current(&e).unwrap();
    t.ok(
        8907,
        first.pages == 2
            && selected.path == file
            && selected.bytes == PDF.len() as u64
            && first_req.session == 7
            && catalog.upgrade().is_some(),
    );
    // Replace the bytes in place without changing the length. This
    // distinguishes retained document state from a last-page bitmap.
    fs::write(&file, vec![32; PDF.len()]).unwrap();
    get(&mut e).turn_preview(1);
    let second = ready(&mut driver, &mut e);
    t.eq(8908, (second.pages, second.image.is_some()), (2, true));
    e.update(Key::Esc);
    driver.tick(&mut e);
    e.update(Key::Char(' '));
    let after = ready(&mut driver, &mut e);
    t.ok(
        8909,
        Request::current(&e).unwrap().session == 8
            && after.image.is_none()
            && after
                .lines
                .first()
                .is_some_and(|l| l.contains("Cannot preview"))
            && catalog.upgrade().is_none(),
    );

    let mut e = panel(&root.0.join("two.pdf"), 3);
    let mut driver = Driver::default();
    let old = ready(&mut driver, &mut e);
    let old_source = old.pdf_source.as_ref().unwrap();
    e.update(Key::Esc);
    e.update(Key::Char(' '));
    let new = ready(&mut driver, &mut e);
    let active = new.pdf_source.as_ref().unwrap();
    let current = driver.cache.len() == 1
        && driver.cache[0].0.session == 4
        && Arc::ptr_eq(&driver.cache[0].1, &new);
    t.eq(
        8910,
        (
            current,
            old_source.upgrade().is_none(),
            active.upgrade().is_some(),
        ),
        (true, true, true),
    );
    e.update(Key::Esc);
    driver.tick(&mut e);
    t.ok(8911, driver.cache.is_empty() && active.upgrade().is_none());
}
