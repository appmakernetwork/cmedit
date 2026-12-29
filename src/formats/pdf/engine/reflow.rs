//! Lightweight text pass over the same operators as the page renderer.
//! Decode font encodings and widths once per document without loading a
//! font program, bitmap or pattern. Repetitions consume the same budgets
//! as unique content, even when the form body came from the cache.
use super::*;
use crate::formats::{Emphasis, Kind, Reader, Section, TextBuilder};
use std::collections::BTreeMap;

impl Pdf {
    pub(in crate::formats::pdf) fn reading(&self, stop: &dyn Fn() -> bool) -> Result<Reader> {
        self.reading_within(stop, 128 * 1024 * 1024, usize::MAX)
    }
    pub(in crate::formats::pdf) fn reading_within(
        &self,
        stop: &dyn Fn() -> bool,
        bytes: usize,
        tokens: usize,
    ) -> Result<Reader> {
        let mut e = Engine::new(self, &|_, _, _| None, stop);
        e.extracting = true;
        e.streams = bytes.min(128 * 1024 * 1024);
        e.tokens = e.tokens.min(tokens);
        let mut left = 16 * 1024 * 1024usize;
        let mut work = 8_000_000usize;
        let mut parts = Vec::with_capacity(self.len());
        let mut unverified = false;
        let mut limited = false;
        for (n, page) in self.pages.iter().enumerate() {
            if stop() {
                return Err("Cancelled");
            }
            let mut frame = Frame::new(
                self.resolve(&page.resources).clone(),
                State::default(),
                page.size,
            );
            let mut args = vec![];
            e.letters = 200_000.min(work);
            let before = e.letters;
            for id in self.contents(n) {
                if e.exhausted() || e.streams == 0 {
                    break;
                }
                if stop() {
                    return Err("Cancelled");
                }
                match super::super::stream::content(self, id, &mut e.streams, stop, &mut unverified)
                {
                    Ok(data) => e.interpret(&mut frame, &data, &mut args),
                    Err("PDF stream limit") => {
                        limited = true;
                        break;
                    }
                    Err(_) => (),
                }
            }
            work = work.saturating_sub(before - e.letters);
            if stop() {
                return Err("Cancelled");
            }
            let title = format!("Page {}", n + 1);
            let glyphs: Vec<_> = frame
                .glyphs
                .into_iter()
                .filter_map(|g| g.finish(page.to_scene))
                .collect();
            let mut builder = TextBuilder::default();
            for column in selection::layout(&glyphs, None) {
                if stop() {
                    return Err("Cancelled");
                }
                if !builder.text.is_empty() {
                    builder.push('\n', Emphasis::default());
                    builder.push('\n', Emphasis::default())
                }
                paragraphs(&mut builder, &column, left)?;
            }
            if builder.text.trim().is_empty() {
                let note = if e.exhausted() || e.streams == 0 {
                    "[PDF text limit reached]"
                } else {
                    "[No extractable text on this page]"
                };
                parts.push(Section::text(&title, note))
            } else {
                left = left
                    .checked_sub(builder.text.len())
                    .ok_or("PDF text exceeds 16 MiB")?;
                parts.push(builder.finish(&title));
            }
            if limited || e.tokens == 0 || e.commands == 0 || (e.streams == 0 && n + 1 < self.len())
            {
                limited = true;
                break;
            }
        }
        let mut reader = Reader::new(Kind::Pdf, parts);
        if limited {
            reader.note = Some(
                "PDF text decoding limit reached. Only the first pages are available in reflow"
                    .into(),
            );
        }
        if unverified {
            let note = super::super::stream::UNVERIFIED;
            reader.note = Some(
                reader
                    .note
                    .map_or_else(|| note.into(), |s| format!("{note} · {s}")),
            );
        }
        Ok(reader)
    }
}
fn paragraphs(b: &mut TextBuilder, lines: &[selection::Line<'_>], left: usize) -> Result<()> {
    let mut edges: Vec<_> = lines.iter().map(|l| l.bounds.right()).collect();
    edges.sort_by(f32::total_cmp);
    let margin = edges[edges.len() * 85 / 100];
    let width = lines
        .iter()
        .map(|l| l.bounds)
        .reduce(Rect::union)
        .unwrap_or_default()
        .w
        .max(1.);
    let mut tally = BTreeMap::<i32, usize>::new();
    for w in lines.windows(2) {
        let step = w[1].baseline - w[0].baseline;
        if step > 0.5 {
            *tally.entry(step.round() as i32).or_default() += 1
        }
    }
    let leading = tally
        .into_iter()
        .max_by_key(|&(size, n)| (n, std::cmp::Reverse(size)))
        .map_or(0., |(size, _)| size as f32);
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            let prev = &lines[i - 1];
            let dy = l.baseline - prev.baseline;
            let size = l.size.max(prev.size);
            let normal = if leading > 0. {
                leading * 1.15
            } else {
                size * 1.35
            };
            let join = !l.fixed
                && !prev.fixed
                && dy > 0.
                && dy <= normal
                && (l.size - prev.size).abs() <= size * 0.15
                && l.bold == prev.bold
                && l.bounds.x <= prev.bounds.x + width * 0.02
                && prev.bounds.right() >= margin - width * 0.12;
            if join {
                if b.text.ends_with('-')
                    && b.text.chars().rev().nth(1).is_some_and(char::is_alphabetic)
                    && l.first_char().is_some_and(char::is_alphabetic)
                {
                    b.text.pop();
                    b.count -= 1;
                    if let Some(last) = b.spans.last_mut()
                        && last.end > b.count
                    {
                        last.end = b.count;
                        if last.start == b.count {
                            b.spans.pop();
                        }
                    }
                } else {
                    b.push(' ', Emphasis::default())
                }
            } else {
                b.push('\n', Emphasis::default());
                if dy > (leading * 1.6).max(size * 1.9) {
                    b.push('\n', Emphasis::default())
                }
            }
        }
        if !l.visit(|c, style| {
            if b.text.len() + c.len_utf8() > left {
                return false;
            }
            b.push(c, style);
            true
        }) {
            return Err("PDF text exceeds 16 MiB");
        }
    }
    Ok(())
}
