//! Decode timing harness. Keep input reads, output validation and optional
//! dumps outside the timer, as in the reference ImageDecode.hs.
use cmedit_rs::formats::image;
use std::{env, fs, path::PathBuf, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let frames = env::var("FRAMES").as_deref() == Ok("1");
    let raw = env::var("IMAGE_RAW").as_deref() == Ok("1");
    let scale = env::var("IMAGE_SCALE")
        .ok()
        .map(|s| s.parse::<usize>())
        .transpose()?;
    let dest = env::var_os("IMAGE_RGBA_DIR").map(PathBuf::from);
    for arg in env::args_os().skip(1) {
        let path = PathBuf::from(arg);
        if fs::metadata(&path)?.len() > image::MAX_FILE as u64 {
            return Err("Input exceeds limit".into());
        }
        let bytes = fs::read(&path)?;
        let start = Instant::now();
        let decoded = if raw {
            let (width, height, channels, data) = image::jpeg_samples(&bytes, None)?;
            let pixels = data
                .chunks_exact(channels)
                .map(|src| {
                    let mut p = [0u8; 4];
                    p[..channels].copy_from_slice(src);
                    p
                })
                .collect();
            vec![(
                image::Image {
                    width,
                    height,
                    pixels,
                    kind: "Samples",
                    mode: image::Mode::Auto,
                    x: 0,
                    y: 0,
                    zoom: 0,
                },
                0,
            )]
        } else if let Some(den) = scale {
            vec![(image::jpeg_scaled(&bytes, den, &|| false)?, 0)]
        } else if frames {
            image::read_frames_with(&bytes, &|| false)?
        } else {
            vec![(image::read(&bytes)?, 0)]
        };
        let elapsed = start.elapsed();
        let hash = decoded
            .iter()
            .flat_map(|(im, _)| im.pixels.as_flattened())
            .fold(14695981039346656037u64, |h, &b| {
                (h ^ b as u64).wrapping_mul(1099511628211)
            });
        println!(
            "{}: {:.3} ms, {}x{}, {} frame(s), RGBA FNV-1a {hash:016x}",
            path.display(),
            elapsed.as_secs_f64() * 1000.,
            decoded[0].0.width,
            decoded[0].0.height,
            decoded.len()
        );
        if let Some(folder) = &dest {
            let mut name = path.file_name().ok_or("Missing filename")?.to_os_string();
            name.push(".rgba");
            use std::io::Write;
            let mut f = fs::File::create(folder.join(name))?;
            for (im, _) in decoded {
                f.write_all(im.pixels.as_flattened())?;
            }
        }
    }
    Ok(())
}
