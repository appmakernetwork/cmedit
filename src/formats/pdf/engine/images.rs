//! Packed image samples, JPEG, fax, masks and inline images. A stencil
//! stays a mask until it is combined with the current nonstroking paint.
use super::*;
use crate::formats::{
    image::{self, Image, Mode},
    pdf::{
        fax,
        object::{Dict, name},
        stream, white,
    },
};
use std::borrow::Cow;

// Keep the raw decode budget independent of retained scene pixels.
// In particular, a second larger placement still pays for the re-decode.
pub(super) struct SavedImage {
    pixels: Picture,
    original: (usize, usize),
}

#[derive(Clone)]
enum Picture {
    Color(Arc<Image>),
    Scan(Arc<ScanImage>),
}
impl Picture {
    fn size(&self) -> (usize, usize) {
        match self {
            Self::Color(im) => (im.width, im.height),
            Self::Scan(im) => (im.width, im.height),
        }
    }
}

fn samples<T>(n: usize) -> Result<Vec<T>> {
    let mut data = Vec::new();
    data.try_reserve_exact(n)
        .map_err(|_| "Not enough memory for the picture")?;
    Ok(data)
}

fn placement(f: &Frame) -> Option<(f32, f32)> {
    let m = f.to_scene? * f.gs.m;
    m.valid().then(|| (m.0.hypot(m.1), m.2.hypot(m.3)))
}

fn target((w, h): (usize, usize), placed: Option<(f32, f32)>, used: usize) -> (usize, usize) {
    // Allow for close zoom up to 600 dpi, without enlarging a small image.
    let at_600 = |points: f32| ((points * (600. / 72.)).ceil() as usize).max(1);
    let (w, h) = if let Some((x, y)) = placed {
        (w.min(at_600(x)), h.min(at_600(y)))
    } else {
        (w, h)
    };
    let cap = 32_000_000usize
        .saturating_sub(used)
        .clamp(1_000_000, 8_000_000);
    if w * h <= cap {
        return (w, h);
    }
    let scale = (cap as f64 / (w * h) as f64).sqrt();
    let w = ((w as f64 * scale) as usize).clamp(1, cap);
    let h = ((h as f64 * scale) as usize).clamp(1, cap / w);
    (w, h)
}

fn dimensions(file: &Pdf, d: &Value) -> Option<(usize, usize)> {
    let w = file.field(d, "Width").int()?;
    let h = file.field(d, "Height").int()?;
    (w > 0 && h > 0 && w <= 65536 && h <= 65536 && w <= 16 * 1024 * 1024 / h).then_some((w, h))
}
fn expand(key: &str, value: &mut Value) {
    if let Value::Array(a) = value {
        for v in Arc::make_mut(a)
            .iter_mut()
            .take(if key == "Filter" { 9 } else { 1 })
        {
            if matches!(v, Value::Name(_)) {
                expand(key, v);
            }
        }
        return;
    }
    let replacement = match (key, value.name()) {
        ("Filter", "AHx") => "ASCIIHexDecode",
        ("Filter", "A85") => "ASCII85Decode",
        ("Filter", "Fl") => "FlateDecode",
        ("Filter", "LZW") => "LZWDecode",
        ("Filter", "CCF") => "CCITTFaxDecode",
        ("Filter", "DCT") => "DCTDecode",
        ("Filter", "RL") => "RunLengthDecode",
        ("ColorSpace", "RGB") => "DeviceRGB",
        ("ColorSpace", "CMYK") => "DeviceCMYK",
        ("ColorSpace", "G") => "DeviceGray",
        ("ColorSpace", "I") => "Indexed",
        _ => return,
    };
    *value = Value::Name(replacement.into());
}
fn inline<'a>(lex: &mut Lexer<'a>, left: &mut usize) -> Option<(Value, &'a [u8])> {
    let mut d = Dict::new();
    loop {
        let token = lex.next()?;
        if token == b"ID" {
            break;
        }
        if d.len() > 64 || !token.starts_with(b"/") {
            return None;
        }
        let full = match token {
            b"/BPC" => "BitsPerComponent",
            b"/CS" => "ColorSpace",
            b"/D" => "Decode",
            b"/DP" => "DecodeParms",
            b"/F" => "Filter",
            b"/H" => "Height",
            b"/IM" => "ImageMask",
            b"/I" => "Interpolate",
            b"/W" => "Width",
            _ => "",
        };
        let key = if full.is_empty() {
            name(token)
        } else {
            full.into()
        };
        let value = lex.next()?;
        let mut item = lex.value(value, left, 0, false)?;
        expand(&key, &mut item);
        d.insert(key, item);
    }
    let d = Value::Dict(Arc::new(d));
    let bytes = lex.bytes;
    if bytes.get(lex.at..)?.starts_with(b"\r\n") {
        lex.at += 2
    } else if bytes.get(lex.at).is_some_and(|&x| white(x)) {
        lex.at += 1
    }
    let raw = &bytes[lex.at..];
    let expected = if matches!(d.get("Filter"), Value::Null) {
        let channels = match d.get("ColorSpace").name() {
            "RGB" | "DeviceRGB" => 3,
            "CMYK" | "DeviceCMYK" => 4,
            _ => 1,
        };
        let (w, h) = (
            d.get("Width").int()?.min(65536),
            d.get("Height").int()?.min(65536),
        );
        let bpc = d.get("BitsPerComponent").int().unwrap_or(1).min(16);
        (w * channels * bpc).div_ceil(8) * h
    } else {
        0
    };
    let end = |i: usize| {
        raw.get(i..)
            .is_some_and(|s| s.starts_with(b"EI") && s.get(2).is_none_or(|&c| white(c)))
    };
    if expected > 0 && expected < raw.len() {
        let index = expected + raw[expected..].iter().take_while(|&&c| white(c)).count();
        if end(index) {
            lex.at += index + 2;
            return Some((d, &raw[..expected]));
        }
    }
    let mut i = 0;
    while i + 2 <= raw.len() {
        if (i == 0 || white(raw[i - 1])) && end(i) {
            lex.at += i + 2;
            return Some((d, &raw[..i.saturating_sub(1)]));
        }
        i += 1;
    }
    lex.at = lex.bytes.len();
    None
}
mod scans;
impl Engine<'_> {
    fn raw_image(
        &mut self,
        resources: &Value,
        d: &Value,
        raw: &[u8],
        stencil: bool,
    ) -> Result<Image> {
        self.decode_picture(resources, d, raw, stencil, None)
            .map(|(image, _)| image)
    }
    fn decode_picture(
        &mut self,
        resources: &Value,
        d: &Value,
        raw: &[u8],
        stencil: bool,
        frame: Option<&Frame>,
    ) -> Result<(Image, (usize, usize))> {
        let file = self.file;
        let (mut w, mut h) = dimensions(file, d).ok_or("Invalid PDF image size")?;
        let (codec, params) = stream::filters(file, d)
            .last()
            .copied()
            .unwrap_or(("", &Value::Null));
        if matches!(codec, "CCITTFaxDecode" | "CCF") {
            let height = h;
            h = h.min(self.pixels / w);
            if let Some(rows) = params.get("Rows").int().filter(|&n| n > 0) {
                h = h.min(rows);
            }
            if h < height {
                self.warn("Partial CCITT image");
            }
        }
        if h == 0 || w * h > self.pixels {
            return Err("PDF image limit");
        }
        let mut space = if stencil {
            Space::Gray
        } else {
            Space::read(file, resources, d.get("ColorSpace"), &mut self.streams)
        };
        let mut bpc = if stencil {
            1
        } else {
            file.field(d, "BitsPerComponent").int().unwrap_or(8)
        };
        let mut data = stream::decode(file, d, raw, &mut self.streams, true, self.stop)?;
        match codec {
            "DCTDecode" | "DCT" => {
                let convert = file.field(params, "ColorTransform").num().map(|v| v != 0.);
                let (width, height, channels, samples) =
                    image::jpeg_document_samples(&data, convert, self.stop)?;
                w = width;
                h = height;
                bpc = 8;
                if channels != space.channels() {
                    space = match channels {
                        4 => Space::Cmyk,
                        3 => Space::Rgb,
                        _ => Space::Gray,
                    }
                }
                data = Cow::Owned(samples);
            }
            "CCITTFaxDecode" | "CCF" => {
                bpc = 1;
                data = Cow::Owned(fax::decode(&data, params, w, h).ok_or("Bad CCITT image")?);
            }
            "JPXDecode" => return Err("JPEG 2000 image"),
            "JBIG2Decode" => return Err("JBIG2 image"),
            _ => (),
        }
        if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
            return Err("Invalid PDF sample depth");
        }
        let n = space.channels();
        let stride = (w * bpc * n).div_ceil(8);
        let truncated = stride * h > data.len();
        if truncated {
            self.warn("Truncated PDF image. Missing samples shown as zero");
        }
        self.pixels = self.pixels.checked_sub(w * h).ok_or("PDF image limit")?;
        let max = ((1u32 << bpc) - 1) as f32;
        let decode = file.field(d, "Decode");
        let ranges: Vec<_> = (0..n)
            .map(
                |i| match (decode.at(2 * i).num(), decode.at(2 * i + 1).num()) {
                    (Some(a), Some(b)) => (a, b),
                    _ => space.range(i, bpc),
                },
            )
            .collect();
        let keys = file.field(d, "Mask");
        let color_key = keys.array().len() == 2 * n;
        let direct = bpc == 8
            && !color_key
            && !stencil
            && ranges.iter().all(|&r| r == (0., 1.))
            && matches!(space, Space::Gray | Space::Rgb);
        // Avoid the full RGBA allocation when the PDF supplies simple
        // samples. A colour key, explicit mask or matte must be applied
        // at source resolution before any averaging takes place.
        if direct
            && !truncated
            && let Some(f) = frame
            && d.get("Mask").id().is_none()
            && d.get("SMask").id().is_none()
        {
            let size = target((w, h), placement(f), self.retained_pixels);
            if size != (w, h) {
                let mut image = if n == 1 {
                    prescale(data.as_chunks::<1>().0, (w, h), size, self.stop)
                } else {
                    prescale(data.as_chunks::<3>().0, (w, h), size, self.stop)
                }
                .ok_or("Cancelled")?;
                image.kind = "PDF";
                return Ok((image, (w, h)));
            }
        }
        let mut img = Image {
            width: w,
            height: h,
            mode: Mode::Auto,
            x: 0,
            y: 0,
            zoom: 0,
            pixels: samples(w * h)?,
            kind: "PDF",
        };
        let cost = space.cost();
        if cost.saturating_mul(w * h) > 150_000_000 {
            return Err("PDF colour function limit");
        }
        let mut samples = [0.; 16];
        // Retain only one row of padding on incomplete streams. Their
        // declared dimensions have already been charged to the pixel cap.
        let mut padded = Vec::new();
        for y in 0..h {
            let from = y * stride;
            let row = if let Some(r) = data.get(from..from + stride) {
                r
            } else {
                padded.clear();
                padded.extend_from_slice(data.get(from..).unwrap_or_default());
                padded.resize(stride, 0);
                &padded
            };
            if (self.stop)() {
                return Err("Cancelled");
            }
            if direct {
                if n == 1 {
                    img.pixels.extend(row.iter().map(|&g| [g, g, g, 255]));
                } else {
                    img.pixels.extend(
                        row.as_chunks::<3>()
                            .0
                            .iter()
                            .map(|&[r, g, b]| [r, g, b, 255]),
                    );
                }
                continue;
            }
            for x in 0..w {
                let mut masked = color_key;
                for i in 0..n {
                    let sample =
                        stream::bits(row, (x * n + i) * bpc, bpc).ok_or("Short image row")? as f32;
                    if masked {
                        masked = sample >= keys.at(i * 2).num().unwrap_or(0.)
                            && sample <= keys.at(i * 2 + 1).num().unwrap_or(max)
                    }
                    let (a, b) = ranges[i];
                    samples[i] = a + (b - a) * (sample / max)
                }
                let pixel = if stencil {
                    let a = if samples[0] < 0.5 { 255 } else { 0 };
                    [a, a, a, a]
                } else {
                    let mut p = space.pixel(&samples[..n]);
                    if masked {
                        p[3] = 0
                    }
                    p
                };
                img.pixels.push(pixel)
            }
        }
        Ok((img, (w, h)))
    }
    fn with_mask(&mut self, f: &Frame, d: &Value, raw: &[u8]) -> Result<(Image, (usize, usize))> {
        let file = self.file;
        let resources = &f.resources;
        let stencil = file.field(d, "ImageMask").flag();
        let (mut img, original) = self.decode_picture(resources, d, raw, stencil, Some(f))?;
        if stencil {
            return Ok((img, original));
        }
        let soft = d.get("SMask").id();
        if let Some(id) = soft.or_else(|| d.get("Mask").id())
            && let Some(data) = file.raw(id)
        {
            let obj = file.lookup(id);
            if let Ok(mask) = self.raw_image(resources, obj, data, soft.is_none()) {
                let matte = file.field(obj, "Matte");
                let background = (!matte.array().is_empty()).then(|| {
                    let space =
                        Space::read(file, resources, d.get("ColorSpace"), &mut self.streams);
                    space.pixel(
                        &matte
                            .array()
                            .iter()
                            .take(16)
                            .filter_map(Value::num)
                            .collect::<Vec<_>>(),
                    )
                });
                // Preserve a fine stencil edge when its resolution is
                // higher than the underlying colour image.
                if mask.width >= img.width
                    && mask.height >= img.height
                    && (mask.width > img.width || mask.height > img.height)
                {
                    let n = mask.width * mask.height;
                    self.pixels = self
                        .pixels
                        .checked_sub(n - img.pixels.len())
                        .ok_or("PDF image mask limit")?;
                    let mut samples = samples(n)?;
                    for y in 0..mask.height {
                        if (self.stop)() {
                            return Err("Cancelled");
                        }
                        let base = (2 * y + 1) * img.height / (2 * mask.height) * img.width;
                        samples.extend((0..mask.width).map(|x| {
                            img.pixels[base + (2 * x + 1) * img.width / (2 * mask.width)]
                        }));
                    }
                    img.width = mask.width;
                    img.height = mask.height;
                    img.pixels = samples;
                }
                for (y, row) in img.pixels.chunks_exact_mut(img.width).enumerate() {
                    if (self.stop)() {
                        return Err("Cancelled");
                    }
                    let sy = (2 * y + 1) * mask.height / (2 * img.height);
                    for (x, p) in row.iter_mut().enumerate() {
                        let sx = (2 * x + 1) * mask.width / (2 * img.width);
                        let a = mask.pixels[sy * mask.width + sx][0];
                        if let Some(bg) = background
                            && a > 0
                        {
                            for k in 0..3 {
                                p[k] = (bg[k] as f32
                                    + (p[k] as f32 - bg[k] as f32) * 255. / a as f32)
                                    .round() as u8
                            }
                        }
                        p[3] = a;
                    }
                }
            } else {
                self.warn("Unsupported PDF image mask")
            }
        }
        let size = (original.0.max(img.width), original.1.max(img.height));
        Ok((img, size))
    }
    fn prepare(&mut self, f: &Frame, d: &Value, raw: &[u8]) -> Result<(Picture, (usize, usize))> {
        let placed = placement(f);
        if let Some(original) = dimensions(self.file, d)
            && original.0 * original.1 >= 256 * 1024
            && let Some(picture) = self.scan(
                d,
                raw,
                original,
                target(original, placed, self.retained_pixels),
            )?
        {
            return Ok((picture, original));
        }
        let (src, original) = self.with_mask(f, d, raw)?;
        let (w, h) = target(original, placed, self.retained_pixels);
        let pixels = if (w, h) == (src.width, src.height) {
            Arc::new(src)
        } else {
            let mut image =
                prescale(&src.pixels, original, (w, h), self.stop).ok_or("Cancelled")?;
            image.kind = src.kind;
            Arc::new(image)
        };
        Ok((Picture::Color(pixels), original))
    }

    fn picture(&mut self, f: &Frame, d: &Value, raw: &[u8], id: Option<usize>) -> Result<Picture> {
        self.image_uses += 1;
        let placed = placement(f);
        if let Some(saved) = id.and_then(|k| self.images.get(&k)) {
            let (w, h) = target(saved.original, placed, self.retained_pixels);
            let (sw, sh) = saved.pixels.size();
            if sw >= w && sh >= h {
                return Ok(saved.pixels.clone());
            }
        }
        let (pixels, original) = match self.prepare(f, d, raw) {
            Ok(img) => img,
            Err(reason) => {
                // A previous placement can still be drawn at its original
                // detail level when a refinement runs out of decode work.
                if reason != "Cancelled"
                    && let Some(img) = id
                        .and_then(|k| self.images.get(&k))
                        .map(|v| v.pixels.clone())
                {
                    self.warn(reason);
                    return Ok(img);
                }
                return Err(reason);
            }
        };
        let (w, h) = pixels.size();
        self.retained_pixels += w * h;
        if let Some(id) = id
            && (self.images.len() < 1024 || self.images.contains_key(&id))
        {
            self.images.insert(
                id,
                SavedImage {
                    pixels: pixels.clone(),
                    original,
                },
            );
        }
        Ok(pixels)
    }
    fn placed(&mut self, f: &mut Frame, d: &Value, result: Result<Picture>) {
        let place = f.gs.m * Matrix(1., 0., 0., -1., 0., 1.);
        self.commands = self.commands.saturating_sub(1);
        let node = match result {
            Ok(img) => {
                // The interpolation threshold refers to the declared
                // source pixels, even if the scene retains a smaller copy.
                let (w, h) = dimensions(self.file, d).unwrap_or_else(|| img.size());
                let smooth = self.file.field(d, "Interpolate").flag()
                    || placement(f)
                        .is_none_or(|(x, y)| (x / w as f32).min(y / h as f32) * (100. / 72.) < 4.);
                let bitmap = Node::new(match img {
                    Picture::Color(im) => Kind::Image(im, smooth),
                    Picture::Scan(im) => Kind::Scan(im, smooth),
                })
                .at(place);
                if self.file.field(d, "ImageMask").flag() {
                    // The stencil already contains edge coverage. Clipping
                    // a second unit-square fill would square that coverage.
                    let ink = Node::fill(Path::rect(f.visible), f.gs.fill.at(Matrix::ID));
                    Node::new(Kind::Group(Group {
                        children: Arc::new([ink]),
                        clip: Some(Arc::new([bitmap])),
                        ..Group::default()
                    }))
                } else {
                    bitmap
                }
            }
            Err(reason) => {
                if reason == "JPEG 2000 image" {
                    self.jpx_skipped += 1;
                } else {
                    self.warn(reason);
                }
                if !matches!(reason, "JPEG 2000 image" | "JBIG2 image") {
                    return;
                }
                let rect = Arc::new(Path::rect(Rect::new(0., 0., 1., 1.)));
                let mut items = vec![
                    Node::fill(rect.clone(), [219, 219, 219, 255]),
                    Node::stroke(rect, [140, 140, 140, 255], 0.),
                ];
                let (w, h) = (place.0.hypot(place.1), place.2.hypot(place.3));
                if w > 4. && h > 4. {
                    let id = self.fonts.select("Helvetica", false, false);
                    let face = self.fonts.get(id);
                    let gids: Vec<_> = reason.chars().filter_map(|c| face.glyph(c)).collect();
                    let advance = gids.iter().map(|&g| face.advance(g)).sum::<f32>();
                    let size = 10f32.min(h * 0.4).min(w * 0.9 / advance.max(0.1));
                    let mut x = (w - size * advance) * 0.5;
                    let y = (h + size * 0.7) * 0.5;
                    for g in gids {
                        let key = (usize::MAX - id as usize, g);
                        let path = self
                            .outlines
                            .entry(key)
                            .or_insert_with(|| Arc::new(face.path(g)));
                        items.push(Node::fill(path.clone(), [89, 89, 89, 255]).at(Matrix(
                            size / w,
                            0.,
                            0.,
                            size / h,
                            x / w,
                            y / h,
                        )));
                        x += size * face.advance(g)
                    }
                    self.commands = self.commands.saturating_sub(items.len())
                }
                Node::group(items).at(place)
            }
        };
        f.push(node, f.gs.fill.alpha)
    }
    pub(super) fn image(&mut self, f: &mut Frame, id: usize) {
        let d = self.file.lookup(id);
        let Some(data) = self.file.raw(id) else {
            return;
        };
        let result = self.picture(f, d, data, Some(id));
        self.placed(f, d, result);
    }
    pub(super) fn inline_image(&mut self, f: &mut Frame, lex: &mut Lexer<'_>) {
        if let Some((d, data)) = inline(lex, &mut self.tokens) {
            if self.extracting || f.hidden() > 0 {
                return;
            }
            let result = self.picture(f, &d, data, None);
            self.placed(f, &d, result)
        } else {
            self.warn("Invalid inline PDF image")
        }
    }
}

/// Visit original components before compositing. This is also the input to
/// the image-decoder comparison harness. Each indirect object is read once.
impl Pdf {
    pub fn visit_images(&self, mut visitor: impl FnMut(&str, &str, bool, Result<Image>)) {
        let mut cx = Engine::new(self, &|_, _, _| None, &|| false);
        let mut seen = std::collections::HashSet::new();
        for (index, page) in self.pages.iter().enumerate() {
            let mut stack = vec![(&page.resources, 0)];
            while let Some((resources, depth)) = stack.pop() {
                if depth > 8 {
                    continue;
                }
                let Value::Dict(objects) = self.field(resources, "XObject") else {
                    continue;
                };
                for reference in objects.values() {
                    let Some(id) = reference.id() else { continue };
                    if !seen.insert(id) {
                        continue;
                    }
                    let d = self.lookup(id);
                    match d.get("Subtype").name() {
                        "Form" => stack.push((d.get("Resources"), depth + 1)),
                        "Image" => {
                            for (ref_, kind) in [
                                (reference, "img"),
                                (d.get("SMask"), "smask"),
                                (d.get("Mask"), "mask"),
                            ] {
                                let Some(raw) = ref_.id().and_then(|r| self.raw(r)) else {
                                    continue;
                                };
                                let dict = self.resolve(ref_);
                                let stencil = kind == "mask" || dict.get("ImageMask").flag();
                                let inv = dict.get("Decode").at(0).num() == Some(1.);
                                let result = cx.raw_image(resources, dict, raw, stencil);
                                visitor(
                                    &id.to_string(),
                                    if stencil && kind == "img" {
                                        "stencil"
                                    } else {
                                        kind
                                    },
                                    inv,
                                    result,
                                )
                            }
                        }
                        _ => (),
                    }
                }
            }
            let mut count = 0;
            for id in self.contents(index) {
                let Ok(data) = self.stream(id, &mut cx.streams) else {
                    continue;
                };
                let mut lex = Lexer::new(&data);
                while let Some(token) = lex.next() {
                    if token != b"BI" {
                        continue;
                    }
                    let Some((d, bytes)) = inline(&mut lex, &mut cx.tokens) else {
                        break;
                    };
                    let stencil = d.get("ImageMask").flag();
                    let result = cx.raw_image(&page.resources, &d, bytes, stencil);
                    visitor(
                        &format!("inline-{}-{count}", index + 1),
                        if stencil { "stencil" } else { "img" },
                        d.get("Decode").at(0).num() == Some(1.),
                        result,
                    );
                    count += 1
                }
            }
        }
        // Masks can be separate indirect objects with no resource name.
        for id in self.image_ids().filter(|id| !seen.contains(id)) {
            if let Some(raw) = self.raw(id) {
                let d = self.lookup(id);
                let stencil = d.get("ImageMask").flag();
                let raw = cx.raw_image(&Value::Null, d, raw, stencil);
                visitor(
                    &id.to_string(),
                    if stencil { "stencil" } else { "img" },
                    d.get("Decode").at(0).num() == Some(1.),
                    raw,
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::target;

    #[test]
    fn placement_limits_respect_both_axes_and_the_remaining_page_budget() {
        let scan = (3072, 4096);
        assert_eq!(target(scan, Some((9., 4.5)), 0), (75, 38));
        assert_eq!(target((8, 4), Some((400., 400.)), 0), (8, 4));
        for (used, cap) in [
            (0, 8_000_000),
            (29_000_000, 3_000_000),
            (33_000_000, 1_000_000),
        ] {
            let (w, h) = target(scan, None, used);
            assert!((cap - 10_000..=cap).contains(&(w * h)));
            assert!((w as f64 / h as f64 - 0.75).abs() < 0.002);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/original/pdf_images.rs"]
pub(crate) mod original_pdf_images;
