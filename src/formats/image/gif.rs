//! GIF87a/89a. Read LZW codes directly across sub-blocks and paint into
//! the destination canvas. Disposal refers to an already stored frame, so
//! restore-previous does not require another full-size snapshot.
use super::{Image, MEMORY, Pixel, Result, area};
use std::io::{self, Read, Seek};

const FRAME_BYTES: usize = 256 * 1024 * 1024;
const FRAME_LIMIT: usize = 4096;
const WORK_LIMIT: usize = 128 * 1024 * 1024;
const CANCELLED: &str = "Image decoding cancelled";

const IO_ERROR: &str = "Cannot read GIF";

fn fill(data: &mut impl Read, dst: &mut [u8]) -> Result<()> {
    data.read_exact(dst).map_err(|err| match err.kind() {
        io::ErrorKind::UnexpectedEof => "Incomplete GIF",
        _ => IO_ERROR,
    })
}
fn take<const N: usize>(data: &mut impl Read) -> Result<[u8; N]> {
    let mut buf = [0; N];
    fill(data, &mut buf)?;
    Ok(buf)
}
fn u16le(data: &[u8]) -> usize {
    u16::from_le_bytes([data[0], data[1]]) as usize
}

struct Palette {
    colours: [Pixel; 256],
    len: usize,
}

fn palette(data: &mut impl Read, flag: u8) -> Result<Option<Palette>> {
    if flag & 128 == 0 {
        return Ok(None);
    }
    let len = 2 << (flag & 7);
    let mut colours = [[0; 4]; 256];
    let mut raw = [0u8; 3 * 256];
    let entries = &mut raw[..3 * len];
    fill(data, entries)?;
    for (pixel, rgb) in colours.iter_mut().zip(entries.as_chunks::<3>().0) {
        *pixel = [rgb[0], rgb[1], rgb[2], 255];
    }
    Ok(Some(Palette { colours, len }))
}

fn block<'a>(data: &mut impl Read, buf: &'a mut [u8; 255]) -> Result<&'a [u8]> {
    let n = take::<1>(data)?[0] as usize;
    fill(data, &mut buf[..n])?;
    Ok(&buf[..n])
}

fn skip(data: &mut impl Read, stop: &dyn Fn() -> bool) -> Result<()> {
    let mut buf = [0; 255];
    let mut budget = 0;
    while !block(data, &mut buf)?.is_empty() {
        budget += 1;
        if budget % 256 == 0 && stop() {
            return Err(CANCELLED);
        }
    }
    Ok(())
}

// Dictionary entries point only to earlier entries. Knowing the length
// lets us expand backwards into a batch, then paint whole runs of indices.
// Leave room for a full 4096-byte expansion, including the next-code case.
#[derive(Clone, Copy, Default)]
struct Entry(u32);
impl Entry {
    // Both the code and its expansion length fit in twelve bits.
    fn new(prefix: usize, length: usize, suffix: u8) -> Self {
        debug_assert!(prefix < 4096 && (2..4096).contains(&length));
        Self(((prefix as u32) << 20) | ((length as u32) << 8) | u32::from(suffix))
    }
    fn prefix(self) -> usize {
        (self.0 >> 20) as usize
    }
    fn suffix(self) -> u8 {
        self.0 as u8
    }
    fn len(self) -> usize {
        ((self.0 >> 8) & 0xfff) as usize
    }
}

fn decode(
    data: &mut impl Read,
    count: usize,
    recover: bool,
    stop: &dyn Fn() -> bool,
    mut put: impl FnMut(&[u8]),
) -> Result<()> {
    let bits = take::<1>(data)?[0];
    if !(2..=8).contains(&bits) {
        return Err("Invalid GIF code size");
    }
    let clear = 1usize << bits;
    let mut width = bits + 1;
    let mut next = clear + 2;
    let mut dictionary = [Entry::default(); 4096];
    let mut batch = [0u8; 8192];
    let mut used = 0;
    let mut remaining = count;
    let mut previous: Option<(usize, usize)> = None;
    let mut first = 0;
    let mut sub_block = [0; 255];
    let mut chunk = &[][..];
    let (mut buffer, mut have) = (0u64, 0);
    let mut work = 0;
    loop {
        while have < width {
            if chunk.is_empty() {
                chunk = block(data, &mut sub_block)?;
                if chunk.is_empty() {
                    return Err("Missing GIF end code");
                }
            }
            if let Some(bytes) = chunk.first_chunk::<4>() {
                buffer |= u64::from(u32::from_le_bytes(*bytes)) << have;
                chunk = &chunk[4..];
                have += 32;
            } else {
                buffer |= u64::from(chunk[0]) << have;
                chunk = &chunk[1..];
                have += 8;
            }
        }
        let code = buffer as usize & ((1 << width) - 1);
        buffer >>= width;
        have -= width;
        work += 1;
        if work >= 65536 {
            if stop() {
                return Err(CANCELLED);
            }
            work = 0;
        }
        if code == clear {
            next = clear + 2;
            width = bits + 1;
            previous = None;
            continue;
        }
        if code == clear + 1 {
            return if remaining == 0 {
                put(&batch[..used]);
                skip(data, stop)
            } else {
                Err("Incomplete GIF raster")
            };
        }
        if code > next {
            if !recover || previous.is_none() {
                return Err("Invalid GIF code");
            }
            // An undefined prefix can introduce a cycle. Keep the decoded
            // prefix and use palette index 0 for the tail, as in CMeDit.
            // Still require a complete sub-block chain, including its end.
            skip(data, stop)?;
            put(&batch[..used]);
            batch.fill(0);
            while remaining != 0 {
                if stop() {
                    return Err(CANCELLED);
                }
                let n = remaining.min(batch.len());
                put(&batch[..n]);
                remaining -= n;
            }
            return Ok(());
        }
        let (mut cur, n) = if code < clear {
            (code, 1)
        } else if code == next {
            let (prev, len) = previous.ok_or("Missing GIF prefix")?;
            (prev, len + 1)
        } else {
            (code, dictionary[code].len())
        };
        if n > remaining {
            return Err("GIF exceeds frame size");
        }
        remaining -= n;
        work += n - 1;
        let seq = &mut batch[used..used + n];
        if n > 1 {
            let end = if code == next {
                seq[n - 1] = first;
                n - 1
            } else {
                n
            };
            for byte in seq[1..end].iter_mut().rev() {
                let e = dictionary[cur];
                *byte = e.suffix();
                cur = e.prefix();
            }
        }
        first = cur as u8;
        seq[0] = first;
        used += n;
        if used >= 4096 {
            put(&batch[..used]);
            used = 0;
        }
        if let Some((prev, len)) = previous
            && next < 4096
        {
            dictionary[next] = Entry::new(prev, len + 1, first);
            next += 1;
            // Some encoders emit a clear at the old width when the
            // dictionary just filled. Try late growth only on a retry.
            if width < 12 && next == (1 << width) + usize::from(recover) {
                width += 1
            }
        }
        previous = Some((code, n));
    }
}

#[derive(Default)]
struct Control {
    transparent: Option<u8>,
    disposal: u8,
    delay: u32,
}
#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

struct Canvas<'a> {
    width: usize,
    height: usize,
    global: Option<Palette>,
    control: Control,
    base: Option<usize>,
    clear: Option<Rect>,
    frames: Vec<(Image, u32)>,
    work: usize,
    stop: &'a dyn Fn() -> bool,
}

impl Canvas<'_> {
    fn extension(&mut self, data: &mut impl Read) -> Result<()> {
        if take::<1>(data)?[0] != 0xf9 {
            return skip(data, self.stop);
        }
        let ext = take::<6>(data)?;
        if ext[0] != 4 || ext[5] != 0 {
            return Err("Malformed GIF control extension");
        }
        self.control = Control {
            transparent: (ext[1] & 1 != 0).then_some(ext[4]),
            disposal: (ext[1] >> 2) & 7,
            delay: u16le(&ext[2..]) as u32 * 10,
        };
        Ok(())
    }
    fn frame<R: Read + Seek>(
        &mut self,
        data: &mut io::Take<R>,
        preserve_hidden: bool,
    ) -> Result<()> {
        let (w, h) = (self.width, self.height);
        let desc = take::<9>(data)?;
        let (x, y) = (u16le(&desc), u16le(&desc[2..]));
        let (fw, fh) = (u16le(&desc[4..]), u16le(&desc[6..]));
        let count = area(fw, fh)?;
        if count > 16 * w * h + 65536 || count > self.work {
            return Err("GIF frame is larger than its canvas");
        }
        self.work -= count;
        let local = palette(data, desc[8])?;
        let pal = local
            .as_ref()
            .or(self.global.as_ref())
            .ok_or("Missing GIF colour table")?;
        let Control {
            transparent,
            disposal,
            delay,
        } = std::mem::take(&mut self.control);
        let replace = transparent.is_none() && x == 0 && y == 0 && fw >= w && fh >= h;
        let raster = |data: &mut io::Take<R>, recover: bool| -> Result<Image> {
            let mut image = Image::new(w, h, "GIF")?;
            if let Some(i) = self.base
                && !replace
            {
                image.pixels.copy_from_slice(&self.frames[i].0.pixels);
                if let Some(r) = self.clear {
                    for row in r.y..(r.y + r.h).min(h) {
                        image.pixels[row * w + r.x.min(w)..row * w + (r.x + r.w).min(w)]
                            .fill([0; 4]);
                    }
                }
            }
            let interlace = desc[8] & 64 != 0;
            let mut row = 0;
            let mut col = 0;
            let mut pass = 0;
            let mut bad = false;
            decode(data, count, recover, self.stop, |mut indices| {
                if pal.len < 256 {
                    bad |= indices
                        .iter()
                        .any(|&v| v as usize >= pal.len && transparent != Some(v));
                }
                while !indices.is_empty() {
                    let n = (fw - col).min(indices.len());
                    let (span, rest) = indices.split_at(n);
                    indices = rest;
                    if y + row < h && x + col < w {
                        let start = (y + row) * w + x + col;
                        let dst = &mut image.pixels[start..start + n.min(w - x - col)];
                        if let Some(key) = transparent {
                            for (p, &index) in dst.iter_mut().zip(span) {
                                if index != key {
                                    *p = pal.colours[index as usize];
                                } else if preserve_hidden {
                                    // Still callers retain the palette's hidden RGB.
                                    *p = pal.colours[index as usize];
                                    p[3] = 0;
                                }
                            }
                        } else {
                            for (p, &index) in dst.iter_mut().zip(span) {
                                *p = pal.colours[index as usize];
                            }
                        }
                    }
                    col += n;
                    if col == fw {
                        col = 0;
                        if interlace {
                            row += [8, 8, 4, 2][pass];
                            while row >= fh && pass < 3 {
                                pass += 1;
                                row = [0, 4, 2, 1][pass];
                            }
                        } else {
                            row += 1;
                        }
                    }
                }
            })?;
            if bad {
                return Err("Bad GIF palette index");
            }
            Ok(image)
        };
        // Retry from the clean canvas. A failed pass may already have
        // drawn opaque pixels under transparent ones on the next pass.
        let original = data.limit();
        let image = match raster(data, false) {
            Ok(image) => image,
            Err(
                err @ (CANCELLED | MEMORY | IO_ERROR | "Incomplete GIF" | "Invalid GIF code size"),
            ) => {
                return Err(err);
            }
            Err(err) if count > self.work => return Err(err),
            Err(_) => {
                if (self.stop)() {
                    return Err(CANCELLED);
                }
                self.work -= count;
                // Only the late-growth recovery pass needs a seek. The
                // input limit doubles as a byte counter on either source.
                let consumed = original - data.limit();
                data.get_mut()
                    .seek_relative(-(consumed as i64))
                    .map_err(|_| IO_ERROR)?;
                data.set_limit(original);
                raster(data, true)?
            }
        };
        if disposal != 3 {
            self.base = Some(self.frames.len());
            self.clear = (disposal == 2).then_some(Rect { x, y, w: fw, h: fh });
        }
        self.frames
            .push((image, if delay < 20 { 100 } else { delay }));
        Ok(())
    }
}

pub(super) fn read(data: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
    Ok(frames(data, 1, stop)?.remove(0).0)
}

/// Refuse a broken first frame, but keep the complete prefix if a download
/// stops mid-animation. Cancellation always wins, even after a good frame.
pub(crate) fn frames(
    bytes: &[u8],
    limit: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<(Image, u32)>> {
    stream(io::Cursor::new(bytes), limit, stop)
}

/// Decode in file order. A file-backed view can keep one buffered reader
/// alongside the canvases, even when hundreds of frames are compressed.
pub(crate) fn stream(
    source: impl Read + Seek,
    limit: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<(Image, u32)>> {
    let mut data = source.take(super::MAX_FILE as u64);
    if !super::gif_signature(&take::<6>(&mut data)?) {
        return Err("Invalid GIF signature");
    }
    let head = take::<7>(&mut data)?;
    let (width, height) = (u16le(&head), u16le(&head[2..]));
    let pixels = area(width, height)?;
    let cap = limit.min(FRAME_LIMIT).min(FRAME_BYTES / (4 * pixels));
    let mut canvas = Canvas {
        width,
        height,
        global: palette(&mut data, head[4])?,
        control: Control::default(),
        base: None,
        clear: None,
        frames: Vec::new(),
        work: WORK_LIMIT,
        stop,
    };
    for _ in 0..100_000 {
        if stop() {
            return Err(CANCELLED);
        }
        let result = match take::<1>(&mut data).map(|s| s[0]) {
            Ok(0x21) => canvas.extension(&mut data),
            Ok(0x2c) => canvas.frame(&mut data, limit == 1),
            Err(IO_ERROR) => Err(IO_ERROR),
            _ => Err("Missing GIF frame"),
        };
        if let Err(err) = result {
            if err == IO_ERROR && stop() {
                return Err(CANCELLED);
            }
            if canvas.frames.is_empty() || matches!(err, CANCELLED | MEMORY | IO_ERROR) {
                return Err(err);
            }
            break;
        }
        if canvas.frames.len() >= cap {
            break;
        }
    }
    if canvas.frames.is_empty() {
        return Err("Too many GIF extensions");
    }
    Ok(canvas.frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    const RED: Pixel = [255, 0, 0, 255];
    const GREEN: Pixel = [0, 255, 0, 255];
    const BLUE: Pixel = [0, 0, 255, 255];
    const YELLOW: Pixel = [255, 255, 0, 255];
    // The hand-built reference animation from test/Spec.hs. Put every
    // compressed byte in its own block to also exercise straddling codes.
    fn header() -> Vec<u8> {
        let mut v = b"GIF89a\x02\0\x02\0\x91\0\0".to_vec();
        for c in [RED, GREEN, BLUE, YELLOW] {
            v.extend(&c[..3]);
        }
        v
    }
    fn frame(s: &mut Vec<u8>, ctrl: u8, cs: u8, rect: [u8; 4], idx: &[u8]) {
        s.extend([0x21, 0xf9, 4, ctrl, cs, 0, 0, 0, 0x2c]);
        for n in rect {
            s.extend([n, 0]);
        }
        s.extend([0, 2]);
        let mut n = 0;
        let mut bits = 0u32;
        for c in idx.iter().flat_map(|&i| [4, i]).chain([5]) {
            bits |= (c as u32) << n;
            n += 3;
            if n >= 8 {
                s.extend([1, bits as u8]);
                bits >>= 8;
                n -= 8;
            }
        }
        if n != 0 {
            s.extend([1, bits as u8]);
        }
        s.push(0)
    }
    fn animation() -> Vec<u8> {
        let mut s = header();
        frame(&mut s, 4, 50, [0, 0, 2, 2], &[0, 1, 2, 3]);
        frame(&mut s, 9, 0, [0, 0, 2, 1], &[3, 0]);
        frame(&mut s, 1, 30, [0, 0, 1, 1], &[0]);
        s.push(0x3b);
        s
    }
    #[test]
    fn next_code_expansions_cross_batches_and_fill_the_dictionary() {
        // One literal, then the special next-code case at every length
        // through the largest 12-bit code. All prefixes end in index 2.
        let mut packed = Vec::new();
        let (mut bits, mut have) = (0u32, 0);
        let mut write = |code, width| {
            bits |= code << have;
            have += width;
            while have >= 8 {
                packed.push(bits as u8);
                bits >>= 8;
                have -= 8;
            }
        };
        write(4u32, 3);
        write(2, 3);
        for code in 6u32..4096 {
            write(code, code.ilog2() + 1);
        }
        write(5, 12);
        if have > 0 {
            packed.push(bits as u8);
        }
        let mut data = vec![2];
        for block in packed.chunks(251) {
            data.push(block.len() as u8);
            data.extend_from_slice(block);
        }
        data.push(0);
        let count = 4091 * 4092 / 2;
        let mut emitted = 0;
        decode(&mut data.as_slice(), count, false, &|| false, |span| {
            assert!(span.len() <= 8192 && span.iter().all(|&v| v == 2));
            emitted += span.len();
        })
        .unwrap();
        assert_eq!(emitted, count);
        assert_eq!(
            decode(&mut data.as_slice(), count - 1, false, &|| false, |_| ()),
            Err("GIF exceeds frame size")
        );
        assert_eq!(
            decode(&mut data.as_slice(), count, false, &|| true, |_| ()),
            Err(CANCELLED)
        );
    }

    #[test]
    fn gif_transparency_clear_and_delays() {
        let bytes = animation();
        let frames = super::super::read_frames_with(&bytes, &|| false).unwrap();
        assert_eq!(
            frames.iter().map(|x| x.1).collect::<Vec<_>>(),
            [500, 100, 300]
        );
        assert_eq!(frames[0].0.pixels, [RED, GREEN, BLUE, YELLOW]);
        assert_eq!(frames[1].0.pixels, [YELLOW, GREEN, BLUE, YELLOW]);
        assert_eq!(frames[2].0.pixels, [[0; 4], [0; 4], BLUE, YELLOW]);
        assert_eq!(
            super::super::read(&bytes).unwrap().pixels,
            frames[0].0.pixels
        );
    }
    #[test]
    fn restore_previous_retains_pending_clear_and_clips_to_canvas() {
        let mut s = header();
        frame(&mut s, 4, 1, [0, 0, 2, 2], &[0, 1, 2, 3]);
        frame(&mut s, 8, 2, [0, 1, 1, 1], &[3]);
        frame(&mut s, 12, 3, [1, 0, 2, 2], &[2, 3, 2, 3]);
        frame(&mut s, 12, 4, [0, 0, 1, 1], &[2]);
        frame(&mut s, 1, 5, [0, 0, 1, 1], &[0]);
        let f = frames(&s, 99, &|| false).unwrap();
        assert_eq!(f[0].1, 100);
        assert_eq!(f[1].1, 20);
        assert_eq!(f[2].0.pixels, [RED, BLUE, [0; 4], BLUE]);
        assert_eq!(f[3].0.pixels, [BLUE, GREEN, [0; 4], YELLOW]);
        assert_eq!(f[4].0.pixels, [RED, GREEN, [0; 4], YELLOW]);
    }
    #[test]
    fn short_clear_codes_retry_without_reusing_a_partial_frame() {
        // The 0041 transport fixture clears every three pixels using a
        // 3-bit code even when the next code would normally use four.
        let mut data = header();
        for idx in [0, 1] {
            data.extend([0x2c, 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 3]);
            let codes = [4, idx, idx, idx, 4, idx, 5]
                .into_iter()
                .enumerate()
                .fold(0u32, |acc, (i, c)| acc | (c << (3 * i)));
            data.extend(&codes.to_le_bytes()[..3]);
            data.push(0);
        }
        assert_eq!(
            frames(&data, 10, &|| false).unwrap()[1].0.pixels,
            [GREEN; 4]
        );
        // The recovery seek can cross both input and sub-block boundaries.
        for n in [1, 3, 7, 64] {
            let reader = io::BufReader::with_capacity(n, io::Cursor::new(&data));
            let result = stream(reader, 10, &|| false).unwrap();
            assert_eq!(result.len(), 2);
            assert_eq!(result[0].0.pixels, [RED; 4]);
            assert_eq!(result[1].0.pixels, [GREEN; 4]);
        }
        data.pop();
        assert_eq!(frames(&data, 10, &|| false).unwrap().len(), 1);
    }

    #[test]
    fn input_errors_are_not_treated_as_a_truncated_animation() {
        struct Broken(io::Cursor<Vec<u8>>);
        impl Read for Broken {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                match self.0.read(buf)? {
                    0 if !buf.is_empty() => Err(io::Error::other("lost input")),
                    n => Ok(n),
                }
            }
        }
        impl Seek for Broken {
            fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
                self.0.seek(pos)
            }
        }
        let mut data = animation();
        data.truncate(data.len() - 3);
        assert_eq!(frames(&data, 10, &|| false).unwrap().len(), 2);
        let reader = Broken(io::Cursor::new(data));
        assert_eq!(stream(reader, 10, &|| false).unwrap_err(), IO_ERROR);
    }

    #[test]
    fn undefined_dictionary_prefix_keeps_only_valid_indices() {
        let data = [
            71, 73, 70, 56, 57, 97, 4, 0, 2, 0, 0x81, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0,
            255, 0x2c, 0, 0, 0, 0, 4, 0, 2, 0, 0, 2, 3, 0xc4, 0x7d, 0x05, 0, 0x3b,
        ];
        assert_eq!(read(&data, &|| false).unwrap().pixels, [[0, 0, 0, 255]; 8]);
    }

    #[test]
    fn caps_and_download_damage_keep_only_complete_frames() {
        let mut s = header();
        assert!(frames(&s, 3, &|| false).is_err());
        frame(&mut s, 4, 1, [0, 0, 1, 1], &[0]);
        let complete = s.len();
        frame(&mut s, 4, 1, [1, 1, 1, 1], &[1]);
        for i in 0..complete {
            assert!(frames(&s[..i], 2, &|| false).is_err());
        }
        for i in complete..s.len() {
            assert_eq!(frames(&s[..i], 2, &|| false).unwrap().len(), 1);
        }
        assert_eq!(frames(&s, 1, &|| false).unwrap().len(), 1);
        let calls = std::cell::Cell::new(0);
        assert_eq!(
            frames(&s, 2, &|| {
                calls.set(calls.get() + 1);
                calls.get() == 3
            })
            .unwrap_err(),
            CANCELLED
        );
        s[6..10].fill(255);
        assert!(frames(&s, 2, &|| false).is_err());
        let mut s = header();
        for _ in 0..FRAME_LIMIT + 1 {
            frame(&mut s, 4, 1, [0, 0, 1, 1], &[0]);
        }
        assert_eq!(
            frames(&s, usize::MAX, &|| false).unwrap().len(),
            FRAME_LIMIT
        );
    }
}
