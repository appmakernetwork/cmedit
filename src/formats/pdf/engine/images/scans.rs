//! Single-stage, opaque 8-bit Flate images can be streamed into the
//! placement filter without keeping the entire expanded stream.
use super::*;
use crate::formats::{
    inflate::{self, Segments},
    pdf::MAX_STREAM,
};

impl Engine<'_> {
    pub(super) fn scan(
        &mut self,
        d: &Value,
        raw: &[u8],
        original: (usize, usize),
        size: (usize, usize),
    ) -> Result<Option<Picture>> {
        let file = self.file;
        let channels = match file.field(d, "ColorSpace").name() {
            "DeviceGray" | "G" => 1,
            "DeviceRGB" | "RGB" => 3,
            _ => return Ok(None),
        };
        if file.field(d, "ImageMask").flag()
            || file.field(d, "BitsPerComponent").int() != Some(8)
            || ["Mask", "SMask", "Decode"]
                .iter()
                .any(|key| !matches!(d.get(key), Value::Null))
        {
            return Ok(None);
        }
        let stages = stream::filters(file, d);
        let [("FlateDecode" | "Fl", params)] = stages.as_slice() else {
            return Ok(None);
        };
        if file.field(params, "Predictor").int().unwrap_or(1) > 1 {
            return Ok(None);
        }
        let count = original.0 * original.1;
        if count > self.pixels {
            return Err("PDF image limit");
        }
        let bytes = count * channels;
        let cost = bytes.max(raw.len());
        if cost > self.streams.min(MAX_STREAM) {
            return Ok(None);
        }
        let mut source = Flate {
            raw,
            bytes,
            stop: self.stop,
            budget: &mut self.streams,
        };
        let (width, height) = size;
        let packed = |pixels| {
            Picture::Scan(Arc::new(ScanImage {
                width,
                height,
                pixels,
            }))
        };
        let result = if size == original {
            let native = if channels == 1 {
                source.native::<1>()?.map(ScanPixels::Gray)
            } else {
                source.native::<3>()?.map(ScanPixels::Rgb)
            };
            native.map(packed)
        } else if channels == 1 && ScanRows::<1, 1>::opaque(original, size) {
            source
                .reduce::<1, 1>(original, size)?
                .map(ScanPixels::Gray)
                .map(packed)
        } else if channels == 1 {
            source
                .reduce::<1, 2>(original, size)?
                .map(ScanPixels::GrayAlpha)
                .map(packed)
        } else {
            source.reduce::<3, 4>(original, size)?.map(|pixels| {
                Picture::Color(Arc::new(Image {
                    width,
                    height,
                    pixels,
                    mode: Mode::Auto,
                    x: 0,
                    y: 0,
                    zoom: 0,
                    kind: "PDF",
                }))
            })
        };
        if result.is_some() {
            self.pixels -= count;
        }
        Ok(result)
    }
}

struct Flate<'a> {
    raw: &'a [u8],
    bytes: usize,
    stop: &'a dyn Fn() -> bool,
    budget: &'a mut usize,
}

impl Flate<'_> {
    fn decode(&mut self, mut emit: impl FnMut(&[u8]) -> Result<()>) -> Result<bool> {
        let mut seen = 0;
        let result = inflate::zlib_segments(
            Segments::Slices(&[self.raw]),
            self.bytes,
            self.stop,
            false,
            |src| {
                seen += src.len();
                emit(src)
            },
        );
        // Even a corrupt stream can consume considerable work. Charge
        // all delivered bytes before letting the general decoder retry
        // stale lengths, truncated samples, or surplus padding.
        *self.budget = self.budget.saturating_sub(seen.max(self.raw.len()));
        if (self.stop)() || matches!(result, Err("Cancelled" | "Image decoding cancelled")) {
            return Err("Cancelled");
        }
        Ok(result.is_ok())
    }

    fn native<const N: usize>(&mut self) -> Result<Option<Vec<[u8; N]>>> {
        let mut pixels = samples(self.bytes / N)?;
        let mut written = 0;
        let complete = self.decode(|src| {
            let end = written + src.len();
            pixels.resize(end.div_ceil(N), [0; N]);
            pixels.as_flattened_mut()[written..end].copy_from_slice(src);
            written = end;
            Ok(())
        })?;
        Ok(complete.then_some(pixels))
    }

    fn reduce<const N: usize, const M: usize>(
        &mut self,
        original: (usize, usize),
        size: (usize, usize),
    ) -> Result<Option<Vec<[u8; M]>>> {
        let Some(mut rows) = ScanRows::<N, M>::new(original, size)? else {
            return Ok(None);
        };
        let stop = self.stop;
        if !self.decode(|src| rows.push(src, stop))? {
            return Ok(None);
        }
        rows.finish().map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::deflate::Zlib;
    #[test]
    fn a_bad_checksum_still_pays_for_every_delivered_byte() {
        let mut z = Zlib::default();
        let mut raw = z.feed(&vec![5; 300_000]);
        raw.extend(z.finish());
        *raw.last_mut().unwrap() ^= 1;
        let mut budget = 600_000;
        let mut bad = Flate {
            raw: &raw,
            bytes: 300_000,
            stop: &|| false,
            budget: &mut budget,
        };
        assert!(bad.native::<3>().unwrap().is_none());
        assert_eq!(budget, 300_000);
    }
}
