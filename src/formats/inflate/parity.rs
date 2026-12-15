//! Differential coverage of the optimized and symbol-at-a-time loops.
//! Haskell's inflateDyn can return partial data on a damaged stream.
//! Compare complete streams with Haskell and zlib. On damaged input
//! require the stricter Rust decoder's acceptance and bytes to agree.
use super::{Bits, inflate, raw};
use std::{fs, path::PathBuf};

#[test]
#[ignore = "make parity-inflate prepares the original DEFLATE corpus"]
fn reference_streams() {
    let dir = PathBuf::from(std::env::var_os("CMEDIT_INFLATE_CASES").unwrap());
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "deflate"))
        .collect();
    files.sort();
    assert!(files.len() >= 38);
    let mut seed = 0xC0ED17u64;
    let mut random = |limit: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % limit
    };
    let mut checks = 0;
    for file in &files {
        let bytes = fs::read(file).unwrap();
        let expected = fs::read(file.with_extension("expected")).unwrap();
        let size = expected.len();
        assert_eq!(raw(&bytes, size).unwrap(), expected, "{}", file.display());
        let mut compare = |src: &[u8], limit: usize| {
            let single = inflate::<false>(&mut Bits::new(src), limit, None, &|| false).ok();
            let fast = raw(src, limit).ok();
            assert!(
                single == fast,
                "{} length {} cap {} test {checks}",
                file.display(),
                src.len(),
                limit
            );
            if let Some(data) = fast {
                assert!(data.len() <= limit);
            }
            checks += 1;
        };
        for limit in [
            0,
            1,
            257,
            258,
            259,
            4095,
            4096,
            32767,
            32768,
            65535,
            65536,
            size.saturating_sub(1),
            size,
            size + 1,
        ] {
            compare(&bytes, limit);
        }
        let mut corrupt = bytes.clone();
        if file.to_string_lossy().contains(".small.") {
            for i in 0..bytes.len() {
                compare(&bytes[..i], size);
                for bit in 0..8 {
                    corrupt[i] ^= 1 << bit;
                    compare(&corrupt, size + 258);
                    corrupt[i] = bytes[i];
                }
            }
        } else {
            let rounds = if size > 100_000 { 32 } else { 128 };
            for _ in 0..rounds {
                let i = random(bytes.len());
                compare(&bytes[..i], size);
                compare(&bytes[i..], size);
                compare(&bytes, random(size + 1));
                corrupt[i] ^= 1 << random(8);
                compare(&corrupt, size + 258);
                corrupt[i] = bytes[i];
            }
        }
    }
    println!(
        "{} complete streams matched Haskell and zlib, {checks} checks against single-symbol decoding",
        files.len()
    );
}
