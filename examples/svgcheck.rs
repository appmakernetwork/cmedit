//! Job protocol used by CMeDit's docs/plans/bench/svgcheck.sh.
//! Append "viewport" for a fitted 8x16 terminal view. In that mode
//! the two dimensions are the available columns and rows of the canvas.
//! Append "pixels" to fit the full source to an explicit pixel rectangle.
//! Unqualified jobs retain the Haskell driver's uniform width scaling.
use cmedit::{
    formats::svg,
    vector::{self, Matrix},
};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    time::Instant,
};
enum Fit {
    Reference,
    Viewport,
    Pixels,
}
fn run(
    path: &str,
    w: &str,
    h: &str,
    out: &str,
    fit: Fit,
) -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (w.parse::<usize>()?, h.parse::<usize>()?);
    let mut data = vec![];
    fs::File::open(path)?
        .take(svg::LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    let start = Instant::now();
    let scene = svg::parse_with_fonts(
        &svg::decode(&data)?,
        &|_| None,
        &cmedit::platform::fonts::resolve,
        &|| false,
    )?;
    let parsed = start.elapsed().as_secs_f64() * 1000.;
    let (w, h, transform) = if matches!(fit, Fit::Viewport) {
        if w == 0 || h == 0 || w > 512 || h > 256 || w * h > 1_200_000 / (8 * 16) {
            return Err("viewport exceeds the unsampled Kitty budget".into());
        }
        let mut view = vector::view::View::svg(false);
        view.scene = Some(scene.clone().into());
        let grid = vector::view::Grid {
            w,
            h,
            cw: 8,
            ch: 16,
        };
        let target = view.geometry(grid).ok_or("invalid viewport")?.target(true);
        (target.width, target.height, target.transform)
    } else if matches!(fit, Fit::Pixels) {
        (
            w,
            h,
            Matrix::scale(w as f32 / scene.width, h as f32 / scene.height),
        )
    } else {
        let scale = w as f32 / scene.width.round().max(1.);
        (w, h, Matrix::scale(scale, scale))
    };
    let start = Instant::now();
    let result = vector::render(&scene, w, h, transform, [0; 4], &|| false)?;
    let elapsed = start.elapsed().as_secs_f64() * 1000.;
    let mut file = fs::File::create(out)?;
    writeln!(
        file,
        "P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR"
    )?;
    file.write_all(result.image.pixels.as_flattened())?;
    let mut notes = scene.warnings;
    if result.exhausted {
        notes.push("work limit".into())
    }
    if result.skipped > 0 {
        notes.push(format!("{} skipped", result.skipped))
    }
    if notes.is_empty() {
        notes.push("-".into())
    }
    println!("OK {path} {parsed:.3} {elapsed:.3} {}", notes.join(", "));
    Ok(())
}
fn main() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        let job = line.split_whitespace().collect::<Vec<_>>();
        let (p, w, h, dest, fit) = match job.as_slice() {
            [p, w, h, dest] => (p, w, h, dest, Fit::Reference),
            [p, w, h, dest, "viewport"] => (p, w, h, dest, Fit::Viewport),
            [p, w, h, dest, "pixels"] => (p, w, h, dest, Fit::Pixels),
            _ => continue,
        };
        if let Err(e) = run(p, w, h, dest, fit) {
            println!("LEFT {p} {e}")
        }
    }
    Ok(())
}
