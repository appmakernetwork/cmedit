//! Decode timing harness. Keep input reads, output validation and optional
//! dumps outside the timer, as in the reference ImageDecode.hs.
use cmedit_rs::formats::image;
use std::{env, fs, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dest = env::var_os("IMAGE_RGBA_DIR").map(PathBuf::from);
    for arg in env::args_os().skip(1) {
        let path = PathBuf::from(arg);
        if fs::metadata(&path)?.len() > image::MAX_FILE as u64 {
            return Err("Input exceeds limit".into());
        }
        let bytes = fs::read(&path)?;
        let start = Instant::now();
        let decoded = image::read(&bytes)?;
        let elapsed = start.elapsed();
        let pixels = decoded.pixels.as_flattened();
        let hash = pixels.iter().fold(14695981039346656037u64, |h, &b| {
            (h ^ b as u64).wrapping_mul(1099511628211)
        });
        println!(
            "{}: {:.3} ms, {}x{}, 1 frame(s), RGBA FNV-1a {hash:016x}",
            path.display(),
            elapsed.as_secs_f64() * 1000.,
            decoded.width,
            decoded.height
        );
        if let Some(folder) = &dest {
            let mut name = path.file_name().ok_or("Missing filename")?.to_os_string();
            name.push(".rgba");
            fs::write(folder.join(name), pixels)?;
        }
    }
    Ok(())
}
