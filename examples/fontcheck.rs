//! Exercise every glyph in a directory tree. Compare decoded control
//! points to each glyf header, with the original fontcheck tolerances.
use cmedit_rs::vector::font::{self, Face};
use std::{fs, path::Path, sync::Arc};
#[derive(Default)]
struct Counts {
    files: usize,
    skipped: usize,
    faces: usize,
    glyphs: usize,
    invalid: usize,
    simple: usize,
    composite: usize,
    off: usize,
}
impl Counts {
    fn walk(&mut self, path: &Path) {
        if path.is_symlink() {
            return;
        }
        if path.is_dir() {
            if let Ok(dir) = fs::read_dir(path) {
                for f in dir.flatten() {
                    self.walk(&f.path())
                }
            }
            return;
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "ttc" | "ttf" | "otf" | "pfb" | "t1" | "pfa" | "cff"
        ) {
            return;
        }
        self.files += 1;
        let Ok(data) = fs::read(path) else { return };
        let bytes: Arc<[u8]> = data.into();
        for i in 0..font::face_count(&bytes) {
            let Some(f) = Face::parse(bytes.clone(), i) else {
                self.skipped += 1;
                continue;
            };
            self.faces += 1;
            let mut failures = 0;
            for g in 0..f.count {
                let p = f.path(g);
                self.glyphs += 1;
                if !f.advance(g).is_finite() || (!p.0.is_empty() && p.bounds().is_none()) {
                    self.invalid += 1
                }
                if let Some((simple, header, actual)) = f.outline_bounds(g) {
                    if simple {
                        self.simple += 1
                    } else {
                        self.composite += 1
                    };
                    let diff = header
                        .corners()
                        .into_iter()
                        .zip(actual.corners())
                        .map(|(a, b)| (a.x - b.x).abs().max((a.y - b.y).abs()))
                        .fold(0., f32::max);
                    if diff > if simple { 1. } else { 2. } {
                        if failures < 5 {
                            println!(
                                "glyph {g}, simple {simple}, header {header:?}, got {actual:?}"
                            );
                        }
                        failures += 1;
                        self.off += 1
                    }
                }
            }
            if failures > 0 {
                println!("{}: {failures} mismatches", path.display())
            }
        }
    }
}
fn main() {
    let mut stats = Counts::default();
    for name in std::env::args_os().skip(1) {
        stats.walk(Path::new(&name))
    }
    println!(
        "{} files, {} faces, {} skipped, {} glyphs, {} invalid, {} simple and {} composite boxes, {} outside tolerance",
        stats.files,
        stats.faces,
        stats.skipped,
        stats.glyphs,
        stats.invalid,
        stats.simple,
        stats.composite,
        stats.off
    );
    // Font binaries can have stale control boxes. Report them independently,
    // matching FontCheck.hs, and fail on invalid outlines.
    assert!(stats.faces > 0 && stats.invalid == 0);
}
