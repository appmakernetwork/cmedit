//! ThumbSpec. Exercise the loader before the 96px tile is padded to a
//! square. Use the display's integer box average as the independent
//! full-resolution reference, just like the original scaleRGBA.
use super::{Cancellation, Entry, Image, Kind, Options, Preview, Result, Worker, eligible, image};
use crate::{
    dialog::Rect,
    formats::inflate::crc32,
    original::{Checks, Scratch},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../fixtures/thumb/", $name)).as_slice()
    };
}
const PROG: &[u8] = fixture!("prog420.jpg");
const ADAM: &[u8] = fixture!("adam7.png");
const GIF: &[u8] = fixture!("a.gif");
const WEBP: &[u8] = fixture!("a.webp");
const JXL: &[u8] = include_bytes!("../fixtures/images/JxlLossy.jxl");
const SVG: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'>\
<rect width='100' height='100' fill='#ff0000'/><rect x='100' width='100' height='100' fill='#0000ff'/></svg>";

fn options(size: usize, stop: &Cancellation) -> Options<'_> {
    Options {
        pixels: (size, size),
        cells: (80, 20),
        page: 0,
        thumb: true,
        stop,
    }
}
struct Thumb {
    img: Arc<Image>,
    full: (usize, usize),
    kind: String,
}
impl Thumb {
    fn new(p: Preview) -> Result<Self> {
        let img = p.image.ok_or("missing thumbnail")?;
        let (kind, source) = p.facts.split_once(" · ").ok_or("missing size")?;
        let (w, h) = source.split_once(" × ").ok_or("missing dimensions")?;
        Ok(Self {
            img,
            full: (
                w.parse().map_err(|_| "width")?,
                h.parse().map_err(|_| "height")?,
            ),
            kind: kind.into(),
        })
    }
    fn size(&self) -> (usize, usize) {
        (self.img.width, self.img.height)
    }
    fn fits(&self, n: usize) -> bool {
        let (w, h) = self.size();
        (1..=n).contains(&w) && (1..=n).contains(&h) && self.img.pixels.len() == w * h
    }
    fn aspect(&self) -> bool {
        let (w, h) = self.size();
        let (x, y) = self.full;
        x > 0 && y > 0 && (w * y).abs_diff(h * x) <= x.max(y)
    }
    fn pixel(&self, x: usize, y: usize) -> [i32; 4] {
        self.img.pixels[y * self.img.width + x].map(i32::from)
    }
    fn green(&self) -> bool {
        self.img
            .pixels
            .iter()
            .all(|&[r, g, b, _]| g > 150 && r < 80 && b < 90)
    }
    fn red_blue(&self, d: usize) -> bool {
        let (w, h) = self.size();
        let [rt, _, bt, _] = self.pixel(w / 2, d);
        let [rb, _, bb, _] = self.pixel(w / 2, h - 1 - d);
        rt > bt + 100 && bb > rb + 100
    }
    fn diff(&self, bytes: &[u8]) -> f64 {
        let src = image::read(bytes).unwrap();
        let rect = Rect {
            x: 0,
            y: 0,
            w: src.width,
            h: src.height,
        };
        let (w, h) = self.size();
        let mut sum = 0usize;
        for (i, p) in self.img.pixels.iter().enumerate() {
            let want = src.sample_box(rect, i % w, i / w, w, h);
            sum += p
                .iter()
                .zip(want)
                .map(|(&a, b)| a.abs_diff(b) as usize)
                .sum::<usize>();
        }
        sum as f64 / (4 * w * h) as f64
    }
}
fn bytes(n: usize, path: &str, data: &[u8]) -> Result<Thumb> {
    options(n, &Cancellation::default())
        .picture(Path::new(path), data)
        .and_then(Thumb::new)
}
fn load(n: usize, path: &Path) -> Result<Preview> {
    options(n, &Cancellation::default()).load(path, Kind::of(path, false))
}
fn same(a: &Image, b: &Image) -> bool {
    (a.width, a.height, &a.pixels) == (b.width, b.height, &b.pixels)
}
fn fit(t: &mut Checks) {
    for (id, n, source, want) in [
        (8627, 128, (6000, 4000), (128, 85)),
        (8628, 128, (4000, 6000), (85, 128)),
        (8629, 128, (40, 30), (40, 30)),
        (8630, 64, (10000, 1), (64, 1)),
        (8631, 0, (100, 100), (1, 1)),
        (8632, 100000, (5000, 5000), (4096, 4096)),
    ] {
        t.eq(
            id,
            options(n, &Cancellation::default()).raster_fit(source),
            want,
        )
    }
    let picture = |s: &str| {
        let e = Entry::new(s.into(), false, 1, 0);
        e.kind == Kind::Image && eligible(&e)
    };
    t.ok(
        8633,
        [
            "a.png", "B.JPG", "c.jpeg", "d.gif", "e.bmp", "f.webp", "g.jxl", "h.ppm", "i.pgm",
            "j.pbm", "k.pnm", "l.svg", "m.SVGZ",
        ]
        .into_iter()
        .all(picture),
    );
    t.ok(
        8634,
        !["a.txt", "b.pdf", "c", "d.png.txt", "Makefile"]
            .into_iter()
            .any(picture),
    );
}
fn after_soi(jpeg: &[u8], seg: &[u8]) -> Vec<u8> {
    [&jpeg[..2], seg, &jpeg[2..]].concat()
}
fn oriented(jpeg: &[u8], o: u8) -> Vec<u8> {
    let mut seg = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    seg.extend([o, 0, 0, 0, 0, 0, 0, 0]);
    after_soi(jpeg, &seg)
}
fn jpeg(t: &mut Checks) {
    let big = fixture!("smooth-256x192.jpg");
    let a = bytes(32, "x.jpg", big).unwrap();
    t.ok(8635, a.fits(32) && a.size() == (32, 24) && a.aspect());
    t.eq(8636, (a.full, a.kind.as_str()), ((256, 192), "JPEG"));
    t.ok(8637, a.diff(big) < 3.);
    let b = bytes(100, "x.jpg", big).unwrap();
    t.ok(
        8638,
        b.fits(100) && b.size() == (100, 75) && b.diff(big) < 3.,
    );
    t.eq(
        8639,
        bytes(128, "x.jpg", fixture!("smooth-20x10.jpg")).map(|v| v.size()),
        Ok((20, 10)),
    );
    let r = bytes(32, "r.jpg", &oriented(fixture!("split.jpg"), 6)).unwrap();
    t.eq(8640, (r.size(), r.full), ((16, 32), (32, 64)));
    t.ok(8641, r.red_blue(2));
    for (start, src) in [(8642, PROG), (8646, fixture!("prog444.jpg"))] {
        for (i, d) in [1, 2, 4, 8].into_iter().enumerate() {
            let got = bytes(64 / d, "p.jpg", src);
            let want = image::jpeg_scaled(src, d, &|| false);
            t.ok(
                start + i,
                matches!((got,want),(Ok(a),Ok(b)) if same(&a.img,&b)),
            );
        }
    }
    let p = bytes(8, "p.jpg", PROG).unwrap();
    t.ok(8650, p.fits(8) && p.diff(PROG) < 6.);
}
pub(crate) fn run(t: &mut Checks) {
    fit(t);
    jpeg(t);
    exif(t);
    bands(t);
    raster(t);
    hostile(t);
    files(t);
    padding(t);
}

const MAIN: &[u8] = fixture!("smooth-160x120.jpg");
const EMBED: &[u8] = fixture!("green.jpg");
fn app1(orientation: u8, embedded: &[u8], patch: Option<(usize, &[u8])>) -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0\x01\0".to_vec();
    fn tag(tiff: &mut Vec<u8>, id: u16, ty: u16, value: u32) {
        tiff.extend(id.to_le_bytes());
        tiff.extend(ty.to_le_bytes());
        tiff.extend(1u32.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tag(&mut tiff, 0x112, 3, orientation.into());
    tiff.extend(26u32.to_le_bytes());
    tiff.extend(3u16.to_le_bytes());
    tag(&mut tiff, 0x103, 3, 6);
    tag(&mut tiff, 0x201, 4, 68);
    tag(&mut tiff, 0x202, 4, embedded.len() as u32);
    tiff.extend([0; 4]);
    assert_eq!(tiff.len(), 68);
    if let Some((i, p)) = patch {
        tiff[i..i + p.len()].copy_from_slice(p);
    }
    let mut out = vec![255, 225];
    out.extend(((8 + tiff.len() + embedded.len()) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend(embedded);
    out
}
fn photo(main: &[u8], o: u8, embed: &[u8]) -> Vec<u8> {
    after_soi(main, &app1(o, embed, None))
}
fn settled<T>(f: impl FnOnce() -> T) -> Option<T> {
    let start = Instant::now();
    catch_unwind(AssertUnwindSafe(f))
        .ok()
        .filter(|_| start.elapsed() < Duration::from_secs(10))
}
fn selected(full: &[u8]) -> (Option<Result<Thumb>>, Vec<Vec<u8>>) {
    use image::original_bands::DECODED;
    DECODED.set(Some(Vec::new()));
    let got = settled(|| bytes(40, "c.jpg", full));
    (got, DECODED.take().unwrap())
}
fn exif(t: &mut Checks) {
    let camera = photo(MAIN, 1, EMBED);
    let (r, seen) = selected(&camera);
    t.ok(8651, seen.iter().any(|s| s == EMBED));
    let a = r.unwrap().unwrap();
    t.eq(
        8652,
        (a.size(), a.full, a.green()),
        ((40, 30), (160, 120), true),
    );
    let b = bytes(50, "c.jpg", &camera).unwrap();
    t.eq(8653, (b.size(), b.green()), ((50, 38), true));
    let c = bytes(64, "c.jpg", &camera).unwrap();
    t.ok(
        8654,
        c.size() == (64, 48) && !c.green() && c.diff(MAIN) < 3.,
    );
    let wide = fixture!("smooth-180x120.jpg");
    for (id, im, want) in [
        (8655, EMBED, false),
        (8656, fixture!("boxed.jpg"), true),
        (8657, fixture!("lopsided.jpg"), false),
    ] {
        let w = bytes(40, "w.jpg", &photo(wide, 1, im)).unwrap();
        if id == 8657 {
            t.ok(id, !w.green())
        } else {
            t.eq(id, (w.size(), w.green()), ((40, 27), want))
        }
    }
    let r = bytes(40, "r.jpg", &photo(MAIN, 6, fixture!("halves.jpg"))).unwrap();
    t.eq(
        8658,
        (r.size(), r.full, r.red_blue(3)),
        ((30, 40), (120, 160), true),
    );
    let patches: [(usize, &[u8]); 10] = [
        (48, &60000u32.to_le_bytes()),
        (60, &60000u32.to_le_bytes()),
        (22, &9999u32.to_le_bytes()),
        (22, &8u32.to_le_bytes()),
        (26, &[255, 255]),
        (48, &[0; 4]),
        (36, &1u32.to_le_bytes()),
        (52, &0x201u16.to_le_bytes()),
        (0, b"IM"),
        (2, &[43, 0]),
    ];
    for (i, patch) in patches.into_iter().enumerate() {
        let full = after_soi(MAIN, &app1(1, EMBED, Some(patch)));
        let (r, seen) = selected(&full);
        t.ok(
            8659 + i,
            seen.iter().all(|s| s == &full) && matches!(r,Some(Ok(v)) if !v.green()),
        );
    }
    let bogus = photo(MAIN, 1, &[7; 200]);
    let (r, seen) = selected(&bogus);
    t.ok(8669, r.is_some() && seen.iter().all(|s| s == &bogus));
    let huge = after_soi(
        EMBED,
        &[255, 192, 0, 11, 8, 0x4e, 0x20, 0x4e, 0x20, 1, 1, 0x11, 0],
    );
    let start = Instant::now();
    t.ok(
        8670,
        bytes(40, "x.jpg", &photo(MAIN, 1, &huge)).is_ok_and(|v| !v.green())
            && start.elapsed() < Duration::from_secs(2),
    );
    t.ok(
        8671,
        settled(|| bytes(40, "x.jpg", &photo(MAIN, 1, &EMBED[..300]))).is_some(),
    );
}

fn bands(t: &mut Checks) {
    use image::original_bands::{STREAMED, with_cores};
    const DRI: &[u8] = fixture!("dri420.jpg");
    const TWO: &[u8] = fixture!("dri444.jpg");
    let decode = |s: &[u8]| {
        STREAMED.set(false);
        let r = with_cores(4, || image::jpeg_scaled(s, 8, &|| false));
        (STREAMED.get(), r)
    };
    for (id, jpeg) in [
        (8672, DRI),
        (8681, TWO),
        (8685, fixture!("driGray.jpg")),
        (8689, fixture!("driBlocks.jpg")),
    ] {
        t.ok(id, decode(jpeg).0);
        let orientations: &[u8] = if id == 8672 {
            &[1, 2, 3, 4, 5, 6, 7, 8]
        } else {
            &[1, 6, 8]
        };
        for (i, &o) in orientations.iter().enumerate() {
            let s = if o == 1 {
                jpeg.to_vec()
            } else {
                oriented(jpeg, o)
            };
            let (split, got) = decode(&s);
            let want = with_cores(1, || image::jpeg_scaled(&s, 8, &|| false));
            let equal = matches!((got,want),(Ok(a),Ok(b)) if same(&a,&b));
            t.eq(id + 1 + i, (split, equal), (true, true));
        }
    }
    t.ok(8693, !decode(fixture!("smooth-96x80.jpg")).0);
    t.ok(8694, !decode(PROG).0);
    STREAMED.set(false);
    let _ = image::jpeg_scaled(DRI, 8, &|| false);
    t.ok(8695, !STREAMED.get());
    let mut safe = true;
    for i in (0..DRI.len()).step_by((DRI.len() / 60).max(1)) {
        safe &= settled(|| decode(&DRI[..i])).is_some();
        let mut corrupt = DRI.to_vec();
        corrupt[i] ^= 16;
        safe &= settled(|| decode(&corrupt)).is_some();
    }
    t.ok(8696, safe);
    // Register every thread reaching the cancellation probes. The guard
    // stays alive through the end of its thread, even after the last poll.
    thread_local! {static GUARD:std::cell::OnceCell<Arc<()>>=const{std::cell::OnceCell::new()};}
    let live = Arc::new(());
    for (i, us) in [0, 100, 300, 1000, 3000].into_iter().enumerate() {
        let shared = decode(TWO).1;
        let mut worker = Worker::<()>::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let counter = live.clone();
        worker.start(move |stop, _| {
            let check = || {
                GUARD.with(|slot| {
                    slot.get_or_init(|| counter.clone());
                });
                stop.stopped()
            };
            with_cores(4, || {
                check();
                tx.send(()).unwrap();
                for _ in 0..200 {
                    if image::jpeg_scaled(DRI, 8, &check).is_err() {
                        break;
                    }
                }
                if !check() {
                    let _ = image::jpeg_scaled(TWO, 8, &check);
                }
            })
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        thread::sleep(Duration::from_micros(us));
        worker.request_stop();
        drop(worker);
        let again = with_cores(1, || image::jpeg_scaled(TWO, 8, &|| false));
        t.ok(
            8697 + i,
            matches!((shared,again),(Ok(a),Ok(b)) if same(&a,&b)),
        );
    }
    t.eq(8702, Arc::strong_count(&live), 1);
}

#[path = "thumb_raster.rs"]
mod raster_data;
use raster_data::{bmp, bmp_gradient, pnm, split_pbm};

fn svgz() -> Vec<u8> {
    let n = SVG.len() as u16;
    let mut data = vec![31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 1];
    data.extend(n.to_le_bytes());
    data.extend((!n).to_le_bytes());
    data.extend(SVG);
    data.extend(crc32(SVG).to_le_bytes());
    data.extend(u32::from(n).to_le_bytes());
    data
}
fn raster(t: &mut Checks) {
    let png = fixture!("smooth-120.png");
    let a = bytes(30, "a.png", png).unwrap();
    t.ok(
        8703,
        a.fits(30) && a.size() == (30, 20) && a.aspect() && a.diff(png) < 2.,
    );
    let i = bytes(8, "i.png", ADAM).unwrap();
    t.ok(8704, i.fits(8) && i.size() == (8, 6) && i.full == (64, 48));
    let full = image::read(ADAM).unwrap();
    let samples: Vec<_> = full
        .pixels
        .as_chunks::<64>()
        .0
        .iter()
        .step_by(8)
        .flat_map(|row| row.iter().step_by(8).copied())
        .collect();
    t.ok(8705, i.img.pixels == samples);
    let j = bytes(32, "i.png", ADAM).unwrap();
    t.ok(
        8706,
        j.fits(32) && j.size() == (32, 24) && j.diff(ADAM) < 1.,
    );
    let (w, h) = (150, 100);
    let cases = [
        (bmp(24, false, w, h), "BMP", 2.5),
        (bmp(24, true, w, h), "BMP", 2.5),
        (bmp(8, false, w, h), "BMP", 2.5),
        (bmp(1, false, w, h), "BMP", 2.),
        (pnm(6, w, h, 255), "PNM", 2.5),
        (pnm(6, w, h, 65535), "PNM", 2.5),
        (pnm(5, w, h, 100), "PNM", 3.5),
        (split_pbm(w, h), "PNM", 2.),
        (pnm(3, w, h, 255), "PNM", 1.),
    ];
    for (i, (s, kind, tol)) in cases.iter().enumerate() {
        let a = bytes(30, "x", s);
        t.ok(
            8707 + 2 * i,
            a.as_ref()
                .is_ok_and(|v| v.fits(30) && v.size() == (30, 20) && v.aspect() && v.kind == *kind),
        );
        t.ok(8708 + 2 * i, a.is_ok_and(|v| v.diff(s) < *tol));
    }
    let small = bmp_gradient(24, false, 12, 7, (w, h));
    t.ok(
        8725,
        bytes(64, "x.bmp", &small).is_ok_and(|v| v.diff(&small) == 0.),
    );
    for (id, i) in [(8726, 0), (8727, 4)] {
        t.ok(id, bytes(30, "x", &cases[i].0[..3000]).is_err());
    }
    for (id, kind, s) in [
        (8728, "GIF", GIF),
        (8729, "WebP", WEBP),
        (8730, "JPEG XL", JXL),
    ] {
        t.eq(
            id,
            bytes(8, "x", s).map(|v| (v.fits(8), v.aspect(), v.kind == kind, v.diff(s) < 1.)),
            Ok((true, true, true, true)),
        );
    }
    let a = bytes(64, "pic.svg", SVG).unwrap();
    t.ok(
        8731,
        a.fits(64) && a.size() == (64, 32) && a.full == (200, 100) && a.kind == "SVG",
    );
    let [r1, _, b1, a1] = a.pixel(8, 16);
    let [r2, _, b2, a2] = a.pixel(56, 16);
    t.ok(
        8732,
        r1 > 200 && b1 < 50 && b2 > 200 && r2 < 50 && a1 == 255 && a2 == 255,
    );
    t.eq(
        8733,
        bytes(400, "p.svg", SVG).map(|v| v.size()),
        Ok((400, 200)),
    );
    t.ok(8734, bytes(64, "noext", SVG).is_ok());
    t.ok(
        8735,
        bytes(64, "pic.svgz", &svgz()).is_ok_and(|v| v.img.pixels == a.img.pixels),
    );
    t.ok(8736, bytes(64, "a.txt", b"hello world\n").is_err());
}

fn hostile(t: &mut Checks) {
    let samples: [(&str, &[u8]); 13] = [
        ("x.jpg", fixture!("smooth-40x24.jpg")),
        ("p.jpg", PROG),
        ("x.png", fixture!("smooth-20.png")),
        ("i.png", ADAM),
        ("g.gif", GIF),
        ("w.webp", WEBP),
        ("j.jxl", JXL),
        ("b.bmp", &bmp(24, false, 20, 12)),
        ("b.bmp", &bmp(8, true, 20, 12)),
        ("p.ppm", &pnm(6, 20, 12, 255)),
        ("p.pbm", &pnm(4, 20, 12, 1)),
        ("s.svg", SVG),
        ("s.svgz", &svgz()),
    ];
    for (i, (path, data)) in samples.into_iter().enumerate() {
        let n = data.len();
        let (head, spread, flips) = if (4..=6).contains(&i) {
            (24, 6, 8)
        } else {
            (80, 48, 40)
        };
        let decode = |s: &[u8]| settled(|| bytes(16, path, s));
        let mut safe = true;
        for k in (0..head.min(n)).chain((head..n).step_by((n / spread).max(1))) {
            safe &= decode(&data[..k]).is_some();
        }
        let mut changed = data.to_owned();
        for j in (0..n).step_by((n / flips).max(1)) {
            for mask in [1, 255] {
                changed[j] ^= mask;
                safe &= decode(&changed).is_some();
                changed[j] ^= mask;
            }
        }
        t.ok(8737 + 2 * i, safe);
        t.ok(
            8738 + 2 * i,
            (0..=3.min(n)).all(|k| matches!(decode(&data[..k]), Some(Err(_)))),
        );
    }
    t.ok(8763, bytes(16, "x.png", &[0x5a; 5000]).is_err());
    let mut huge = b"BM".to_vec();
    for n in [0u32, 0, 54, 40, 100000, 100000] {
        huge.extend(n.to_le_bytes())
    }
    huge.extend([1, 0, 24, 0]);
    huge.extend([0; 24]);
    t.ok(8764, bytes(16, "x.bmp", &huge).is_err());
    t.ok(
        8765,
        bytes(16, "x.ppm", b"P6\n100000 100000\n255\n").is_err(),
    );
}
fn files(t: &mut Checks) {
    let root = Scratch::new();
    let bmp = bmp(24, false, 96, 64);
    let png = fixture!("smooth-96.png");
    let cases: [(&str, &[u8]); 13] = [
        ("a.jpg", fixture!("smooth-96x64.jpg")),
        ("p.jpg", PROG),
        ("a.png", png),
        ("i.png", ADAM),
        ("a.bmp", &bmp),
        ("a.ppm", &pnm(6, 96, 64, 255)),
        ("a.pgm", &pnm(5, 96, 64, 65535)),
        ("a.pbm", &pnm(4, 96, 64, 1)),
        ("a.gif", GIF),
        ("a.webp", WEBP),
        ("a.jxl", JXL),
        ("a.svg", SVG),
        ("a.svgz", &svgz()),
    ];
    for (i, (path, data)) in cases.into_iter().enumerate() {
        let got = load(24, &root.file(path, data)).and_then(Thumb::new);
        let want = bytes(24, path, data);
        t.ok(8766+i,matches!((got,want),(Ok(a),Ok(b)) if a.full==b.full&&a.kind==b.kind&&same(&a.img,&b.img)));
    }
    let header = app1(1, EMBED, None);
    let mut damaged = after_soi(MAIN, &header);
    damaged.truncate(damaged.len() - 2000);
    damaged.extend(vec![0x5a; 300000]);
    let mut comment = vec![255, 254, 0xea, 0x60];
    comment.extend(vec![32; 0xea5e]);
    let cut = 2 + header.len();
    let late = [&damaged[..cut], &comment, &comment, &damaged[cut..]].concat();
    for (id, path, s) in [(8779, "camera.jpg", damaged), (8780, "late.jpg", late)] {
        let a = load(40, &root.file(path, s)).and_then(Thumb::new);
        t.eq(
            id,
            a.map(|v| (v.size(), v.full.0, v.green())),
            Ok(((40, 30), 160, true)),
        );
    }
    t.ok(
        8781,
        load(24, &root.file("short.bmp", &bmp[..2000])).is_err(),
    );
    t.ok(
        8782,
        settled(|| load(24, &root.file("cut.png", &png[..300]))).is_some(),
    );
    t.ok(8783, load(24, &root.0).is_err());
    t.ok(8784, load(24, &root.0.join("missing.png")).is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = root.0.join("link.png");
        symlink(root.0.join("a.png"), &link).unwrap();
        t.ok(8785, load(24, &link).is_ok());
        let dirlink = root.0.join("dirlink");
        symlink(&root.0, &dirlink).unwrap();
        t.ok(8786, load(24, &dirlink).is_err());
        let fifo = root.0.join("fifo.png");
        assert!(
            std::process::Command::new("mkfifo")
                .arg("-m")
                .arg("600")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        for (id, path) in [(8787, fifo), (8788, "/dev/zero".into())] {
            let (tx, rx) = std::sync::mpsc::channel();
            let handle = thread::spawn(move || tx.send(load(24, &path).is_err()));
            let res = rx.recv_timeout(Duration::from_secs(3));
            t.eq(id, res, Ok(true));
            if res.is_ok() {
                handle.join().unwrap().unwrap();
            }
        }
    }
    t.ok(
        8789,
        load(24, &root.file("text.png", "not a picture at all")).is_err(),
    );
}

fn padding(t: &mut Checks) {
    use super::center_tile;
    use crate::original::encode::solid;
    let a = center_tile(&solid(2, 2, [255; 4]), 4, 4);
    let alpha = |x: usize, y: usize| a.pixels[4 * y + x][3];
    t.eq(
        9023,
        (
            a.pixels.len(),
            alpha(1, 1),
            alpha(2, 2),
            alpha(0, 0),
            alpha(3, 3),
        ),
        (16, 255, 255, 0, 0),
    );
    t.eq(
        9024,
        center_tile(&solid(4, 4, [7; 4]), 4, 4).pixels,
        [[7; 4]; 16],
    );
    t.eq(
        9025,
        center_tile(&solid(6, 6, [9; 4]), 4, 4).pixels.len(),
        16,
    );
}
