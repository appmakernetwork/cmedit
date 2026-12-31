use super::{Image, Result, Viewed, raster_area};
pub(crate) const UNVERIFIED: &str = "Unverified PNG — checksums missing";
use crate::formats::inflate::{Segments, crc32_checked, zlib_segments};
#[cfg(target_arch = "x86_64")]
mod filters;
pub(crate) const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
fn u32be(data: &[u8]) -> u32 {
    u32::from_be_bytes(data[..4].try_into().unwrap())
}
fn u16be(data: &[u8]) -> u16 {
    u16::from_be_bytes(data[..2].try_into().unwrap())
}
#[inline]
fn paeth(a: u8, b: u8, c: u8) -> u8 {
    // Paeth chooses the neighbour nearest a+b-c. Compare against
    // the two midpoints in units of thirds to avoid three abs calls.
    let lo = a.min(b);
    let hi = a.max(b);
    let t = 3 * c as i16 - a as i16 - b as i16;
    if t >= hi as i16 {
        lo
    } else if t <= lo as i16 {
        hi
    } else {
        c
    }
}

fn predict<const N: usize, const FILTER: u8>(row: &mut [u8], prev: &[u8]) {
    let (mut left, mut corner) = ([0u8; N], [0u8; N]);
    for (p, up) in row
        .as_chunks_mut::<N>()
        .0
        .iter_mut()
        .zip(prev.as_chunks::<N>().0)
    {
        for c in 0..N {
            let v = match FILTER {
                1 => left[c],
                3 => ((left[c] as u16 + up[c] as u16) >> 1) as u8,
                _ => paeth(left[c], up[c], corner[c]),
            };
            p[c] = p[c].wrapping_add(v);
        }
        corner = *up;
        left = *p;
    }
}
pub(crate) fn unfilter(filter: u8, row: &mut [u8], prev: &[u8], step: usize) -> Result<()> {
    if filter == 0 {
        return Ok(());
    }
    if row.len() != prev.len() || step == 0 || filter > 4 {
        return Err("Unsupported PNG filter");
    }
    if filter == 2 {
        for (a, &b) in row.iter_mut().zip(prev) {
            *a = a.wrapping_add(b);
        }
        return Ok(());
    }
    fn apply<const N: usize>(filter: u8, row: &mut [u8], prev: &[u8]) {
        #[cfg(target_arch = "x86_64")]
        if row.len() >= 64 {
            if filter == 4 && std::is_x86_feature_detected!("sse4.1") {
                // SAFETY: the processor supports SSE4.1.
                return unsafe { filters::paeth::<N>(row, prev) };
            }
            if filter == 1 && std::is_x86_feature_detected!("ssse3") {
                // SAFETY: the processor supports SSSE3.
                return unsafe { filters::sub::<N>(row) };
            }
        }
        match filter {
            1 => predict::<N, 1>(row, prev),
            3 => predict::<N, 3>(row, prev),
            _ => predict::<N, 4>(row, prev),
        }
    }
    // Packed document predictors can have a partial final pixel or
    // component counts that PNG itself never uses.
    match step {
        1 => apply::<1>(filter, row, prev),
        2 if row.len().is_multiple_of(2) => apply::<2>(filter, row, prev),
        3 if row.len().is_multiple_of(3) => apply::<3>(filter, row, prev),
        4 if row.len().is_multiple_of(4) => apply::<4>(filter, row, prev),
        6 if row.len().is_multiple_of(6) => apply::<6>(filter, row, prev),
        8 if row.len().is_multiple_of(8) => apply::<8>(filter, row, prev),
        _ => {
            for i in 0..row.len() {
                let a = if i >= step { row[i - step] } else { 0 };
                let c = if i >= step { prev[i - step] } else { 0 };
                let diff = match filter {
                    1 => a,
                    3 => ((a as u16 + prev[i] as u16) >> 1) as u8,
                    _ => paeth(a, prev[i], c),
                };
                row[i] = row[i].wrapping_add(diff);
            }
        }
    }
    Ok(())
}

fn opaque_rgb(row: &[u8], pixels: &mut [[u8; 4]]) {
    debug_assert_eq!(row.len(), pixels.len() * 3);
    #[cfg(target_arch = "x86_64")]
    let start = if pixels.len() >= 16 && std::is_x86_feature_detected!("ssse3") {
        // SAFETY: the processor supports SSSE3.
        unsafe { filters::rgb(row, pixels) };
        pixels.len() / 16 * 16
    } else {
        0
    };
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0;
    for (dst, &[r, g, b]) in pixels[start..]
        .iter_mut()
        .zip(row[start * 3..].as_chunks::<3>().0)
    {
        *dst = [r, g, b, 255];
    }
}

// The high bits hold the first sample. Expand complete bytes in
// fixed-size groups, then ignore unused padding in the final byte.
fn unpack<const N: usize>(row: &[u8], pixels: &mut [[u8; 4]], palette: &[[u8; 4]; 256]) {
    let (whole, tail) = pixels.as_chunks_mut::<N>();
    let expand = |byte: u8, i: usize| {
        let k = 8 / N;
        let sample = byte >> (8 - k * (i + 1)) & ((1 << k) - 1);
        palette[sample as usize]
    };
    for (dst, &byte) in whole.iter_mut().zip(row) {
        *dst = std::array::from_fn(|i| expand(byte, i));
    }
    if !tail.is_empty() {
        let last = row[whole.len()];
        for (i, pixel) in tail.iter_mut().enumerate() {
            *pixel = expand(last, i);
        }
    }
}

const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];
/// Overlap the serial DEFLATE walk and prediction without ever holding
/// all inflated scanlines. A dropped receiver stops the producer on the
/// next band, even when a consumer aborts early.
fn process_rows(
    parts: Segments<'_>,
    size: usize,
    stop: &(dyn Fn() -> bool + Sync),
    missing_crcs: bool,
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    use std::{sync::mpsc, thread};
    if size < 512 * 1024 || !thread::available_parallelism().is_ok_and(|v| v.get() > 1) {
        return zlib_segments(parts, size, stop, missing_crcs, consume);
    }
    let source = std::sync::Mutex::new(Some(parts));
    thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(2);
        let parts = || source.lock().unwrap().take().unwrap();
        let Ok(worker) = super::parallel::row_worker().spawn_scoped(scope, move || {
            zlib_segments(parts(), size, stop, missing_crcs, |block| {
                tx.send(block.to_vec()).map_err(|_| "PNG consumer stopped")
            })
        }) else {
            return zlib_segments(parts(), size, stop, missing_crcs, consume);
        };
        for part in rx {
            consume(&part)?;
        }
        worker.join().map_err(|_| "PNG decoder stopped")?
    })
}

pub(crate) enum Chunk {
    Header,
    Palette,
    Alpha,
    Data,
    End,
    Skip,
}
/// Shared structural limits for borrowed images and the streaming file reader.
pub(crate) fn chunk(i: usize, kind: &[u8; 4], len: usize, started: bool) -> Result<Chunk> {
    if i >= 100_000 {
        return Err("Too many PNG chunks");
    }
    if i == 0 && kind != b"IHDR" {
        return Err("Missing PNG header");
    }
    match kind {
        b"IHDR" if i == 0 && len == 13 => Ok(Chunk::Header),
        b"PLTE" if !started && len <= 768 && len.is_multiple_of(3) => Ok(Chunk::Palette),
        b"tRNS" if !started && len <= 256 => Ok(Chunk::Alpha),
        b"IDAT" => Ok(Chunk::Data),
        b"IEND" if len == 0 && started => Ok(Chunk::End),
        b"tRNS" => Err("Malformed PNG transparency"),
        _ if kind[0] & 32 != 0 => Ok(Chunk::Skip),
        _ => Err("Unsupported or malformed PNG chunk"),
    }
}
pub fn read(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
    read_passes(bytes, stop, false, false).map(|v| v.image)
}
pub(crate) fn view(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Viewed> {
    read_passes(bytes, stop, false, true)
}
pub(crate) fn interlaced_size(bytes: &[u8]) -> Option<(usize, usize)> {
    let head = bytes
        .strip_prefix(MAGIC)?
        .strip_prefix(b"\0\0\0\rIHDR")?
        .get(..13)?;
    (head[12] == 1).then(|| (u32be(head) as usize, u32be(&head[4..]) as usize))
}
/// Materialize just the coarsest Adam7 lattice. Continue checking chunk
/// checksums, row lengths and the complete compressed stream.
pub(crate) fn first_pass(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
    interlaced_size(bytes).ok_or("Expected an interlaced PNG")?;
    read_passes(bytes, stop, true, false).map(|v| v.image)
}
fn read_passes(
    bytes: &[u8],
    stop: &(dyn Fn() -> bool + Sync),
    coarse: bool,
    viewing: bool,
) -> Result<Viewed> {
    let mut chunks = &bytes[8..];
    let mut header = None;
    let mut palette = &[][..];
    let mut alpha = &[][..];
    let mut compressed = vec![];
    // The IDAT bodies are independent checksums. For large images validate
    // them alongside decompression, joining before any pixels are published.
    let mut deferred = Vec::new();
    let overlap = bytes.len() >= 1024 * 1024
        && !crate::formats::inflate::fast_crc()
        && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 3);
    let mut ended = false;
    let mut missing_crcs = false;
    for i in 0..100_000 {
        if stop() {
            return Err("Image decoding cancelled");
        }
        if chunks.len() < 12 {
            return Err("Truncated PNG");
        }
        let len = u32be(chunks) as usize;
        if len > chunks.len() - 12 {
            return Err("Truncated PNG chunk");
        }
        let kind = chunks[4..8].try_into().unwrap();
        let body = &chunks[8..8 + len];
        let packet = &chunks[4..12 + len];
        if i == 0 && viewing && packet.ends_with(&[0; 4]) {
            missing_crcs = true;
        }
        if missing_crcs {
            if !packet.ends_with(&[0; 4]) {
                return Err("Bad PNG checksum");
            }
        } else if overlap && kind == b"IDAT" && len >= 4096 {
            deferred.push(packet);
        } else {
            validate(packet, stop)?;
        }
        chunks = &chunks[len + 12..];
        // Only the whole-file display path can resolve a late indexed
        // palette. Check its shape and checksum just like an early one.
        let late = viewing
            && kind == b"PLTE"
            && palette.is_empty()
            && header.is_some_and(|h: &[u8]| h[9] == 3);
        match chunk(i, kind, len, !compressed.is_empty() && !late)? {
            Chunk::Header => header = Some(body),
            Chunk::Palette => palette = body,
            Chunk::Alpha => alpha = body,
            Chunk::Data => compressed.push(body),
            Chunk::End => {
                ended = true;
                break;
            }
            Chunk::Skip => (),
        }
    }
    if !ended {
        return Err("Missing PNG end");
    }
    let header = header.ok_or("Missing PNG header")?;
    let render = |cancel: &(dyn Fn() -> bool + Sync)| {
        decode_passes(
            header,
            palette,
            alpha,
            Segments::Slices(&compressed),
            cancel,
            coarse,
            missing_crcs,
        )
        .map(|image| Viewed {
            image,
            warning: missing_crcs.then_some(UNVERIFIED),
        })
    };
    if deferred.is_empty() {
        return render(stop);
    }
    use std::sync::atomic::{AtomicBool, Ordering};
    let verify = || {
        deferred
            .iter()
            .try_for_each(|packet| validate(packet, stop))
    };
    let failed = AtomicBool::new(false);
    std::thread::scope(|inner| {
        let Ok(check) = super::parallel::row_worker().spawn_scoped(inner, || {
            let result = verify();
            failed.store(result.is_err(), Ordering::Relaxed);
            result
        }) else {
            verify()?;
            return render(stop);
        };
        let image = render(&|| failed.load(Ordering::Relaxed) || stop());
        check.join().map_err(|_| "PNG checksum worker failed")??;
        image
    })
}
fn validate(packet: &[u8], stop: &dyn Fn() -> bool) -> Result<()> {
    let (chunk, crc) = packet.split_at(packet.len() - 4);
    if crc32_checked(chunk, stop)? != u32be(crc) {
        return Err("Bad PNG checksum");
    }
    Ok(())
}
pub(crate) fn decode(
    header: &[u8],
    palette: &[u8],
    alpha: &[u8],
    compressed: Segments<'_>,
    stop: &(dyn Fn() -> bool + Sync),
    missing_crcs: bool,
) -> Result<Image> {
    decode_passes(
        header,
        palette,
        alpha,
        compressed,
        stop,
        false,
        missing_crcs,
    )
}
fn decode_passes(
    header: &[u8],
    palette: &[u8],
    alpha: &[u8],
    compressed: Segments<'_>,
    stop: &(dyn Fn() -> bool + Sync),
    coarse: bool,
    missing_crcs: bool,
) -> Result<Image> {
    if header.len() != 13 || palette.len() > 768 || alpha.len() > 256 {
        return Err("Invalid PNG header");
    }
    let (w, h) = (u32be(header) as usize, u32be(&header[4..]) as usize);
    raster_area(w, h)?;
    let depth = header[8] as usize;
    let mode = header[9];
    let channels = match (mode, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return Err("Invalid PNG depth or colour type"),
    };
    if header[10..12] != [0, 0] || header[12] > 1 {
        return Err("Unsupported PNG encoding");
    }
    // CMeDit fills unused palette slots with black. The alpha table
    // indexes the entire range independently, even on a short palette.
    let mut indexed = [[0, 0, 0, 255u8]; 256];
    if mode == 3 {
        if palette.is_empty() {
            return Err("PNG palette image without PLTE");
        }
        for (pixel, rgb) in indexed.iter_mut().zip(palette.as_chunks::<3>().0) {
            pixel[..3].copy_from_slice(rgb);
        }
        for (pixel, &a) in indexed.iter_mut().zip(alpha) {
            pixel[3] = a;
        }
    }
    if mode == 0 && depth < 8 {
        // Packed grayscale maps exactly to 0..255 at depths 1, 2 and 4.
        let n = 1 << depth;
        for (i, pixel) in indexed[..n].iter_mut().enumerate() {
            let g = (i * 255 / (n - 1)) as u8;
            let a = if alpha.len() == 2 && i == u16be(alpha) as usize {
                0
            } else {
                255
            };
            *pixel = [g, g, g, a];
        }
    }
    let passes: &[_] = if header[12] == 1 {
        &ADAM7
    } else {
        &[(0, 0, 1, 1)]
    };
    let stride = |n: usize| (n * channels * depth).div_ceil(8);
    let mut size = 0;
    for &(x, y, dx, dy) in passes {
        if x < w && y < h {
            size += (1 + stride((w - x).div_ceil(dx))) * (h - y).div_ceil(dy);
        }
    }
    if size > 320_200_000 {
        return Err("PNG exceeds decoded byte limit");
    }
    // One row being assembled, one reconstructed predecessor and the
    // inflater's sliding history. No concatenated IDAT or decoded file.
    let coarse = coarse && header[12] == 1;
    let mut img = if coarse {
        Image::new(w.div_ceil(8), h.div_ceil(8), "PNG")?
    } else {
        Image::new(w, h, "PNG")?
    };
    let mut rows = passes
        .iter()
        .filter(|&&(x, y, _, _)| x < w && y < h)
        .flat_map(|&(x, y, dx, dy)| {
            let n = (w - x).div_ceil(dx);
            (y..h)
                .step_by(dy)
                .map(move |line| (x, line, dx, n, line == y))
        })
        .peekable();
    let mut previous = Vec::new();
    let mut current = Vec::new();
    process_rows(compressed, size, stop, missing_crcs, |mut block| {
        while !block.is_empty() {
            let &(x0, y, dx, n, first) = rows.peek().ok_or("Excess PNG data")?;
            let len = stride(n) + 1;
            let take = (len - current.len()).min(block.len());
            current.extend_from_slice(&block[..take]);
            block = &block[take..];
            if current.len() < len {
                break;
            }
            if coarse && (dx != 8 || x0 != 0 || y % 8 != 0) {
                current.clear();
                rows.next();
                continue;
            }
            if first {
                previous.clear();
                previous.resize(len, 0);
            }
            let filter = current[0];
            let row = &mut current[1..];
            // A standalone PNG treats unknown filters as None, matching
            // unfilterPngRange. PDF predictors still use strict unfilter.
            if filter <= 4 {
                unfilter(filter, row, &previous[1..], stride(1))?;
            }
            let sample = |i: usize| -> u16 {
                match depth {
                    16 => u16be(&row[2 * i..]),
                    8 => row[i] as u16,
                    _ => {
                        ((row[i * depth / 8] >> (8 - depth - (i * depth % 8))) & ((1 << depth) - 1))
                            as u16
                    }
                }
            };
            let byte = |v: u16| -> u8 {
                match depth {
                    16 => (v / 257) as u8,
                    8 => v as u8,
                    _ => (v * 255 / ((1 << depth) - 1)) as u8,
                }
            };
            let (y, dx) = if coarse { (y / 8, 1) } else { (y, dx) };
            let pixels = &mut img.pixels[y * img.width + x0..(y + 1) * img.width];
            if mode == 6 && depth == 8 && dx == 1 {
                pixels.as_flattened_mut().copy_from_slice(row);
            } else if dx == 1 && depth < 8 {
                match depth {
                    1 => unpack::<8>(row, pixels, &indexed),
                    2 => unpack::<4>(row, pixels, &indexed),
                    _ => unpack::<2>(row, pixels, &indexed),
                }
            } else if dx == 1 && mode == 4 && depth == 8 {
                for (dst, &[g, a]) in pixels.iter_mut().zip(row.as_chunks::<2>().0) {
                    *dst = [g, g, g, a]
                }
            } else if dx == 1 && mode == 0 && depth == 8 && alpha.is_empty() {
                for (dst, &v) in pixels.iter_mut().zip(row.iter()) {
                    *dst = [v, v, v, 255];
                }
            } else if dx == 1 && mode == 3 && depth == 8 {
                for (dst, &v) in pixels.iter_mut().zip(row.iter()) {
                    *dst = indexed[v as usize];
                }
            } else if dx == 1 && mode == 0 && depth == 16 && alpha.is_empty() {
                for (dst, &v) in pixels.iter_mut().zip(row.as_chunks::<2>().0) {
                    let l = (u16::from_be_bytes(v) / 257) as u8;
                    *dst = [l, l, l, 255];
                }
            } else if mode == 2 && depth == 8 && alpha.is_empty() {
                if dx == 1 {
                    opaque_rgb(row, pixels);
                } else {
                    for (dst, &[r, g, b]) in
                        pixels.iter_mut().step_by(dx).zip(row.as_chunks::<3>().0)
                    {
                        *dst = [r, g, b, 255];
                    }
                }
            } else if mode == 0 && depth == 16 && alpha.is_empty() {
                for (dst, &v) in pixels.iter_mut().step_by(dx).zip(row.as_chunks::<2>().0) {
                    let l = (u16::from_be_bytes(v) / 257) as u8;
                    *dst = [l, l, l, 255];
                }
            } else {
                for i in 0..n {
                    let j = i * channels;
                    let r = sample(j);
                    let p = match mode {
                        0 | 4 => {
                            let v = byte(r);
                            let a = if mode == 4 {
                                byte(sample(j + 1))
                            } else if alpha.len() == 2 && r == u16be(alpha) {
                                0
                            } else {
                                255
                            };
                            [v, v, v, a]
                        }
                        3 => indexed[r as usize],
                        _ => {
                            let g = sample(j + 1);
                            let b = sample(j + 2);
                            let a = if mode == 6 {
                                byte(sample(j + 3))
                            } else if alpha.len() == 6
                                && [r, g, b]
                                    == [u16be(alpha), u16be(&alpha[2..]), u16be(&alpha[4..])]
                            {
                                0
                            } else {
                                255
                            };
                            [byte(r), byte(g), byte(b), a]
                        }
                    };
                    pixels[i * dx] = p;
                }
            }
            std::mem::swap(&mut current, &mut previous);
            current.clear();
            rows.next();
        }
        Ok(())
    })?;
    if rows.next().is_some() || !current.is_empty() {
        return Err("Incomplete PNG raster");
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_rgb_preserves_order_on_every_alignment_and_tail() {
        let bytes: Vec<_> = (0..512).map(|i| (i * 79 + 257) as u8).collect();
        for n in 1..=97 {
            for start in 0..16 {
                let src = &bytes[start..start + n * 3];
                let mut dst = vec![[0; 4]; n + 2];
                opaque_rgb(src, &mut dst[1..n + 1]);
                assert_eq!(dst[0], [0; 4]);
                assert_eq!(dst[n + 1], [0; 4]);
                for (i, p) in src.as_chunks::<3>().0.iter().enumerate() {
                    assert_eq!(dst[i + 1], [p[0], p[1], p[2], 255]);
                }
            }
        }
    }
    #[test]
    fn filters_match_byte_predictions_across_vector_and_partial_pixel_boundaries() {
        let mut state = 0x381ad02u32;
        let mut bytes = |len: usize| {
            (0..len)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 24) as u8
                })
                .collect::<Vec<_>>()
        };
        for step in [1, 2, 3, 4, 5, 6, 7, 8, 12] {
            for n in (0..=150).chain([251, 256, 257, 511, 512, 1023, 1024, 1280, 4097]) {
                let prev = bytes(n);
                let residuals = bytes(n);
                for filter in 1..=4 {
                    let mut decoded = residuals.clone();
                    unfilter(filter, &mut decoded, &prev, step).unwrap();
                    let mut scalar = residuals.clone();
                    for i in 0..n {
                        let left = if i >= step { scalar[i - step] } else { 0 };
                        let top = prev[i];
                        let corner = if i >= step { prev[i - step] } else { 0 };
                        let value = match filter {
                            1 => left,
                            2 => top,
                            3 => ((u16::from(left) + u16::from(top)) / 2) as u8,
                            _ => paeth(left, top, corner),
                        };
                        scalar[i] = scalar[i].wrapping_add(value);
                    }
                    assert_eq!(decoded, scalar, "filter {filter}, step {step}, {n} bytes");
                }
            }
        }
    }
    #[test]
    fn midpoint_paeth_has_the_same_tie_rule_as_the_distance_definition() {
        for a in 0..=255u8 {
            for b in (0..=255u8).step_by(5) {
                for c in (0..=255u8).step_by(3) {
                    let p = a as i16 + b as i16 - c as i16;
                    let distance = |v: u8| (p - v as i16).abs();
                    let nearest = if distance(a) <= distance(b) && distance(a) <= distance(c) {
                        a
                    } else if distance(b) <= distance(c) {
                        b
                    } else {
                        c
                    };
                    assert_eq!(paeth(a, b, c), nearest);
                }
            }
        }
    }

    #[test]
    fn png_compatibility_is_local_to_standalone_rows() {
        use crate::formats::deflate::Zlib;
        let header = [0, 0, 0, 3, 0, 0, 0, 1, 8, 3, 0, 0, 0];
        let mut encoder = Zlib::default();
        let mut bytes = encoder.feed(&[9, 0, 1, 255]);
        bytes.extend(encoder.finish());
        let read = |palette: &[u8]| {
            decode(
                &header,
                palette,
                &[44, 15],
                Segments::Slices(&[&bytes]),
                &|| false,
                false,
            )
        };
        assert!(read(&[]).is_err());
        assert_eq!(
            read(&[5, 6, 7]).unwrap().pixels,
            [[5, 6, 7, 44], [0, 0, 0, 15], [0, 0, 0, 255]]
        );
        assert!(unfilter(9, &mut [0], &[0], 1).is_err());
    }

    #[test]
    fn packed_samples_ignore_row_padding_and_keep_transparency() {
        use crate::formats::deflate::Zlib;
        for depth in [1usize, 2, 4] {
            let mask = (1u8 << depth) - 1;
            for w in 1usize..=29 {
                let mut raw = vec![0];
                raw.extend((0..(w * depth).div_ceil(8)).map(|i| (i * 183 + 237) as u8));
                let mut encoder = Zlib::default();
                let mut bytes = encoder.feed(&raw);
                bytes.extend(encoder.finish());
                for kind in [0, 3] {
                    let header = [0, 0, 0, w as u8, 0, 0, 0, 1, depth as u8, kind, 0, 0, 0];
                    let image = decode(
                        &header,
                        &[9, 8, 7, 6, 5, 4],
                        &[0, 1],
                        Segments::Slices(&[&bytes]),
                        &|| false,
                        false,
                    )
                    .unwrap();
                    for (i, p) in image.pixels.iter().enumerate() {
                        let bit = i * depth;
                        let sample = (raw[1 + bit / 8] >> (8 - depth - bit % 8)) & mask;
                        let expected = if kind == 0 {
                            let g = sample * (255 / mask);
                            [g, g, g, if sample == 1 { 0 } else { 255 }]
                        } else {
                            match sample {
                                0 => [9, 8, 7, 0],
                                1 => [6, 5, 4, 1],
                                _ => [0, 0, 0, 255],
                            }
                        };
                        assert_eq!(*p, expected, "kind {kind}, depth {depth}, width {w}");
                    }
                }
            }
        }
    }

    #[test]
    fn grayscale_alpha_preserves_hidden_color() {
        use crate::formats::deflate::Zlib;
        let header = [0, 0, 0, 3, 0, 0, 0, 1, 8, 4, 0, 0, 0];
        let mut codec = Zlib::default();
        let mut z = codec.feed(&[0, 219, 0, 0, 61, 89, 255]);
        z.extend(codec.finish());
        let img = decode(&header, &[], &[], Segments::Slices(&[&z]), &|| false, false).unwrap();
        assert_eq!(
            img.pixels,
            [[219, 219, 219, 0], [0, 0, 0, 61], [89, 89, 89, 255]]
        );
    }
    #[test]
    fn early_error_stops_a_pipelined_producer() {
        use crate::formats::deflate::Zlib;
        let mut raw = vec![0; 2_000_000];
        raw[0] = 7;
        let mut encoder = Zlib::default();
        let mut bytes = encoder.feed(&raw);
        bytes.extend(encoder.finish());
        let result = process_rows(
            Segments::Slices(&[&bytes]),
            raw.len(),
            &|| false,
            false,
            |_| Err("bad row"),
        );
        assert_eq!(result, Err("bad row"));
    }
    #[test]
    fn predictors() {
        for filter in 0..5 {
            let mut data = [10, 20, 30];
            unfilter(filter, &mut data, &[1, 2, 3], 1).unwrap();
            assert_eq!(
                data,
                [
                    [10, 20, 30],
                    [10, 30, 60],
                    [11, 22, 33],
                    [10, 26, 44],
                    [11, 31, 61]
                ][filter as usize]
            );
        }
    }
}
