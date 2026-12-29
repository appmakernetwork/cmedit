//! Reproduce the reference ImageFuzz.hs mutation sequence. This test driver
//! reads local fixtures, never writes a mutant, and reports the first panic
//! or excessively slow case with the path and seed needed to reproduce it.
use cmedit_rs::formats::image;
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

fn mutate(data: &[u8], seed: u64) -> Vec<u8> {
    let mut bytes = data.to_vec();
    if data.is_empty() {
        return bytes;
    }
    let mut state = seed.wrapping_mul(2654435761).wrapping_add(1);
    let n = data.len() as u64;
    let kind = seed % 3;
    let changes = if kind == 1 { 0 } else { seed % 8 + 1 };
    for i in 0..10 {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        if i < changes {
            bytes[((state >> 16) % n) as usize] = (state >> 40) as u8
        }
    }
    if kind != 0 {
        bytes.truncate(((state >> 20) % n) as usize);
    }
    bytes
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let count = args
        .next()
        .ok_or("Missing count")?
        .to_string_lossy()
        .parse::<u64>()?;
    let mut total = 0;
    let mut errors = 0;
    let mut longest = Duration::ZERO;
    let (mut retried, mut recovered) = (0u64, 0u64);
    for path in args.map(PathBuf::from) {
        let source = fs::read(&path)?;
        let mut refused = 0;
        for seed in 1..=count {
            let mutant = mutate(&source, seed);
            let start = Instant::now();
            match std::panic::catch_unwind(|| image::read(&mutant)) {
                Ok(Ok(img)) => {
                    assert_eq!(img.pixels.len(), img.width * img.height);
                    std::hint::black_box(&img);
                }
                Ok(Err(_)) => {
                    refused += 1;
                    // Document readers stop here. The standalone viewer
                    // can recover some JPEGs and PNGs, but every such
                    // success must carry the warning used by Save As.
                    if mutant.starts_with(&[0xff, 0xd8, 0xff])
                        || mutant.starts_with(b"\x89PNG\r\n\x1a\n")
                    {
                        retried += 1;
                        match std::panic::catch_unwind(|| image::read_for_view(&mutant, &|| false))
                        {
                            Ok(Ok(view)) => {
                                assert!(
                                    view.warning.is_some(),
                                    "Unmarked recovery on {} seed {seed}",
                                    path.display()
                                );
                                let img = view.image;
                                assert_eq!(img.pixels.len(), img.width * img.height);
                                recovered += 1;
                            }
                            Ok(Err(_)) => {}
                            Err(_) => panic!("Viewer panicked on {} seed {seed}", path.display()),
                        }
                    }
                }
                Err(_) => panic!("Decoder panicked on {} seed {seed}", path.display()),
            }
            let elapsed = start.elapsed();
            longest = longest.max(elapsed);
            assert!(
                elapsed < Duration::from_secs(10),
                "Slow decode {} seed {seed}",
                path.display()
            );
        }
        total += count;
        errors += refused;
        println!("{} {refused}/{count} refused", path.display());
    }
    assert!(total > 0);
    println!("{total} mutations, {errors} refused, slowest {longest:.2?}");
    println!("{retried} standalone retries, {recovered} marked recoveries");
    Ok(())
}
