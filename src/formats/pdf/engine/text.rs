use super::*;
mod cmap;
#[cfg(test)]
pub(crate) use cmap::original_intervals;
mod metrics;
pub(super) use cmap::Map;
mod font;
#[cfg(test)]
pub(crate) use font::original_pdf_codes;
mod spans;
pub(super) use font::GlyphCache;
pub(in crate::formats::pdf) use font::PdfFont;
pub(in crate::formats::pdf) use spans::Span;

impl Frame {
    fn shift_text(&mut self, x: f32, y: f32) {
        self.line = self.line * Matrix::translate(x, y);
        self.tm = self.line;
    }
    fn spacing(&mut self, delta: f32) {
        let (x, y) = if self.gs.font.as_ref().is_some_and(|v| v.vertical) {
            (0., delta)
        } else {
            (delta * self.gs.horiz, 0.)
        };
        self.tm = self.tm * Matrix::translate(x, y)
    }
}
impl Engine<'_> {
    pub(super) fn text_op(&mut self, f: &mut Frame, op: &[u8], args: &[Value]) -> Option<()> {
        let n = || args.last().and_then(Value::num);
        match op {
            b"BT" => {
                f.tm = Matrix::ID;
                f.line = Matrix::ID;
                f.text_clip.clear()
            }
            b"ET" => {
                if !f.text_clip.is_empty() {
                    let items = std::mem::take(&mut f.text_clip);
                    f.clip(items)
                }
            }
            b"Tf" => {
                f.gs.size = n()?;
                if let [.., Value::Name(name), _] = args {
                    let value = self.resource(f, "Font", name).clone();
                    f.gs.font = self.font(&value);
                    if f.gs.font.is_none() {
                        self.warn("Missing PDF font")
                    }
                }
            }
            b"Tm" => {
                f.tm = Matrix::new(nums(args)?);
                f.line = f.tm
            }
            b"Td" | b"TD" => {
                let [x, y] = nums(args)?;
                if op == b"TD" {
                    f.gs.leading = -y
                }
                f.shift_text(x, y)
            }
            b"T*" => f.shift_text(
                0.,
                -if (self.extracting || f.gs.font.is_none()) && f.gs.leading == 0. {
                    f.gs.size
                } else {
                    f.gs.leading
                },
            ),
            b"Tc" => f.gs.tracking = n()?,
            b"Tw" => f.gs.word = n()?,
            b"Tz" => f.gs.horiz = n()? * 0.01,
            b"TL" => f.gs.leading = n()?,
            b"Ts" => f.gs.rise = n()?,
            b"Tr" => f.gs.mode = (n()? as u8).min(7),
            b"Tj" | b"'" | b"\"" => {
                if op != b"Tj" {
                    if op == b"\""
                        && let [a, b, ..] = args
                    {
                        f.gs.word = a.num()?;
                        f.gs.tracking = b.num()?
                    }
                    f.shift_text(0., -f.gs.leading)
                }
                self.show(f, args.last()?.bytes())
            }
            b"TJ" => {
                for item in args.last()?.array() {
                    if self.exhausted() {
                        break;
                    }
                    if let Some(v) = item.num() {
                        f.spacing(-0.001 * f.gs.size * v)
                    } else {
                        self.show(f, item.bytes())
                    }
                }
            }
            _ => (),
        }
        Some(())
    }
    fn show(&mut self, f: &mut Frame, mut bytes: &[u8]) {
        let font = match f.gs.font.clone() {
            Some(f) => f,
            None => Arc::new(PdfFont::default()),
        };
        let first = f.glyphs.len();
        let mut bom = font.id == 0 && bytes.starts_with(b"\xfe\xff");
        if bom {
            bytes = &bytes[2..]
        }
        while !bytes.is_empty() && !self.exhausted() {
            if (self.stop)() {
                break;
            }
            self.letters -= 1;
            let mut glyph = font.decode(bytes, &mut self.glyphs);
            if bom {
                if let Some(pair) = bytes.first_chunk::<2>() {
                    let high = u16::from_be_bytes(*pair);
                    let second = bytes.get(2..4).map(|b| u16::from_be_bytes([b[0], b[1]]));
                    let c = char::decode_utf16(std::iter::once(high).chain(second))
                        .next()
                        .unwrap()
                        .unwrap_or('�');
                    glyph.text = PageGlyph::label(c.encode_utf8(&mut [0; 4]));
                    glyph.n = c.len_utf16() * 2
                } else {
                    bom = false
                }
            }
            bytes = &bytes[glyph.n..];
            if let Some(set) = &mut self.collecting {
                // Use the same decoding and ToUnicode logic as the actual
                // renderer, including variable-width codes and form text.
                if let Some(c) = glyph.text.chars().next() {
                    set.insert(c);
                }
                if set.len() > crate::vector::font::MAX_LABEL_CHARS {
                    self.letters = 0;
                    break;
                }
                continue;
            }
            let m = f.tm
                * Matrix::translate(0., f.gs.rise)
                * Matrix::scale(f.gs.size * f.gs.horiz, f.gs.size)
                * Matrix::translate(glyph.offset.x, glyph.offset.y);
            let advance = glyph.advance * f.gs.size
                + f.gs.tracking
                + if glyph.code == 32 && glyph.n == 1 {
                    f.gs.word
                } else {
                    0.
                };
            let pen = f.gs.m * f.tm;
            f.spacing(advance);
            let device = f.gs.m * m;
            if !device.valid() {
                continue;
            }
            if !glyph.text.is_empty()
                && (self.extracting || {
                    let w = if font.vertical {
                        1.
                    } else {
                        glyph.advance.abs().max(0.08)
                    };
                    Rect::new(0., -0.2, w, 1.).map(device).intersects(f.visible)
                })
            {
                let span = if font.vertical {
                    Span::vertical(device, glyph.text, font.style)
                } else {
                    Span::horizontal(pen, &f.gs, advance, glyph.text, font.style)
                };
                span.append(&mut f.glyphs, &mut self.letters);
            }
            if self.extracting || f.gs.mode == 3 {
                continue;
            }
            if let Some((scale, procs, resources)) = &font.type3 {
                if f.gs.mode == 7 {
                    continue;
                }
                if let Some(id) = font.name(glyph.code).and_then(|name| procs.get(name).id()) {
                    let mut state = f.gs.clone();
                    state.font = None;
                    state.size = 1.;
                    state.mode = 0;
                    state.mask = None;
                    state.fill.alpha = 1.;
                    state.stroke.alpha = 1.;
                    state.blend = Blend::Normal;
                    let res = if matches!(resources, Value::Null) {
                        &f.resources
                    } else {
                        resources
                    };
                    if let Some(sub) = self.subscene(
                        id,
                        res,
                        state,
                        false,
                        f.to_scene.map(|s| s * device * *scale),
                    ) {
                        f.push(sub.node.at(device * *scale), f.gs.fill.alpha)
                    }
                }
                continue;
            }
            let (Some(gid), Some(face)) = (glyph.gid, &font.face) else {
                continue;
            };
            if face.omitted(gid) {
                self.incomplete_font = true;
                return;
            }
            let key = (font.id, gid);
            let path = if let Some(p) = self.outlines.get(&key) {
                p.clone()
            } else {
                let p = Arc::new(face.path(gid));
                self.points = self.points.saturating_sub(p.0.len());
                if self.outlines.len() < 32768 {
                    self.outlines.insert(key, p.clone());
                }
                p
            };
            if path.0.is_empty() {
                continue;
            }
            let local = m * Matrix::scale(glyph.scale, -1.);
            let view = f.gs.m * local;
            let fill = matches!(f.gs.mode, 0 | 2 | 4 | 6);
            let stroke = matches!(f.gs.mode, 1 | 2 | 5 | 6);
            if fill {
                f.push(
                    Node::fill(path.clone(), f.gs.fill.at(view))
                        .glyph(face.clone(), gid)
                        .at(view),
                    f.gs.fill.alpha,
                )
            }
            if stroke {
                self.points = self.points.saturating_sub(path.0.len());
                let outline = Arc::new(path.map(local));
                let node = Node::new(Kind::Stroke(
                    outline,
                    f.gs.stroke.at(f.gs.m),
                    Arc::new(f.gs.pen.clone()),
                ))
                .at(f.gs.m);
                f.push(node, f.gs.stroke.alpha)
            }
            if f.gs.mode >= 4 {
                f.text_clip.push(Node::fill(path, WHITE).at(view))
            }
            self.commands = self
                .commands
                .saturating_sub(1 + usize::from(stroke && fill))
        }
        // A separate all-space string advances the pen but has no
        // selectable ink of its own. The gap still separates words.
        if f.glyphs[first..].iter().all(Span::space) {
            f.glyphs.truncate(first);
        }
    }
}
