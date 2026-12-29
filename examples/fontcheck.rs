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
    widths: usize,
    width_errors: usize,
    afm: usize,
    afm_errors: usize,
    simple: usize,
    composite: usize,
    off: usize,
}
impl Counts {
    fn afm(&mut self, path: &Path, f: &Face) {
        let Some(stem) = path.file_name() else { return };
        let candidates = [
            path.with_extension("afm"),
            Path::new("/usr/share/fonts/type1/urw-base35")
                .join(stem)
                .with_extension("afm"),
        ];
        let Some(text) = candidates
            .into_iter()
            .find_map(|p| fs::read_to_string(p).ok())
        else {
            return;
        };
        for line in text.lines().filter(|s| s.starts_with("C ")) {
            let Some(width) = line
                .split_once("WX ")
                .and_then(|p| p.1.split_whitespace().next())
                .and_then(|w| w.parse::<f32>().ok())
            else {
                continue;
            };
            let Some(name) = line
                .split_once(" N ")
                .and_then(|p| p.1.split_whitespace().next())
            else {
                continue;
            };
            self.afm += 1;
            if f.named(name)
                .is_none_or(|gid| (1000. * f.advance(gid) - width).abs() > 0.51)
            {
                self.afm_errors += 1
            }
        }
    }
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
                println!("Skipped {} face {i}", path.display());
                continue;
            };
            self.faces += 1;
            self.afm(path, &f);
            let before = self.width_errors;
            let mut failures = 0;
            for g in 0..f.count {
                let p = f.path(g);
                self.glyphs += 1;
                if !f.advance(g).is_finite() || (!p.0.is_empty() && p.bounds().is_none()) {
                    self.invalid += 1
                }
                if !f.table(b"CFF ").is_empty()
                    && let Some(advance) = f.program_width(g)
                {
                    self.widths += 1;
                    if (advance - f.advance(g)).abs() * f.units > 0.51 {
                        self.width_errors += 1
                    }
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
            if before != self.width_errors {
                println!(
                    "{} #{i}: {} width discrepancies",
                    path.display(),
                    self.width_errors - before
                )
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
    println!(
        "{} CFF advances, {} mismatches against hmtx. {} AFM widths, {} mismatches",
        stats.widths, stats.width_errors, stats.afm, stats.afm_errors
    );
    // Font binaries can have stale control boxes. Report them independently,
    // matching FontCheck.hs, and fail on invalid outlines.
    assert!(stats.faces > 0 && stats.invalid == 0);
}
