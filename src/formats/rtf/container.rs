//! Word, OpenDocument and EPUB supply styled paragraphs directly. Keep
//! discretionary spacing out of the text searched by the workspace.
use super::{Color, Emphasis, Formatting, Paragraph, Section, TextBuilder};

const MAX_CHARS: usize = 8 * 1024 * 1024;
const MAX_PARAGRAPHS: usize = 400_000;
const MAX_HARD_LINES: usize = 1_000_000;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::formats) struct Run {
    pub style: Emphasis,
    pub color: Option<Color>,
}
impl Run {
    pub fn rgb(value: &str) -> Option<Color> {
        if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(value, 16).ok()?.to_be_bytes();
        Some([r, g, b])
    }
}

#[derive(Default)]
pub(in crate::formats) struct Content {
    out: TextBuilder,
    lines: Vec<Paragraph>,
    origins: Vec<u32>,
    first: usize,
    breaks: usize,
    count: usize,
    pub cut: bool,
}
impl Content {
    pub fn pending(&self) -> bool {
        self.out.count != self.first
    }
    pub fn push(&mut self, ch: char, run: Run) {
        if self.cut {
            return;
        }
        if self.out.count >= MAX_CHARS
            || self.count >= MAX_PARAGRAPHS
            || self.lines.len() + self.breaks + usize::from(ch == '\n') >= MAX_HARD_LINES
            || self.out.bytes() + ch.len_utf8() + 1 > 16 * 1024 * 1024
        {
            self.cut = true;
            return;
        }
        self.breaks += usize::from(ch == '\n');
        self.out.tinted(ch, run.style, run.color);
    }
    pub fn text(&mut self, s: &str, run: Run) {
        if self.cut || s.is_empty() {
            return;
        }
        // Use bytes as an upper bound on characters. Near a budget
        // boundary, keep the exact prefix accepted by the scalar checks.
        if self.out.count + s.len() <= MAX_CHARS
            && self.count < MAX_PARAGRAPHS
            && self.out.bytes() + s.len() < 16 * 1024 * 1024
        {
            let breaks = s.bytes().filter(|&b| b == b'\n').count();
            if self.lines.len() + self.breaks + breaks < MAX_HARD_LINES {
                self.breaks += breaks;
                self.out.run(s, run.style, run.color);
                return;
            }
        }
        for ch in s.chars() {
            self.push(ch, run);
            if self.cut {
                break;
            }
        }
    }
    pub fn close(&mut self, p: Paragraph, origin: Option<usize>) {
        if !self.pending() {
            return;
        }
        for i in 0..=self.breaks {
            self.lines.push(Paragraph {
                first: if i == 0 { p.first } else { 0 },
                space_after: i == self.breaks && p.space_after,
                page_after: i == self.breaks && p.page_after,
                ..p
            });
            if let Some(n) = origin {
                // Manual line breaks do not introduce new source paragraphs.
                self.origins.push(n as u32);
            }
        }
        self.out.paragraph_end();
        self.first = self.out.count;
        self.breaks = 0;
        self.count += 1;
    }
    pub fn page(&mut self) {
        if let Some(p) = self.lines.last_mut() {
            p.page_after = true;
        }
    }
    pub fn rule(&mut self) {
        debug_assert!(!self.pending());
        if self.lines.len() >= MAX_HARD_LINES
            || self.count >= MAX_PARAGRAPHS
            || self.out.count >= MAX_CHARS
            || self.out.bytes() >= 16 * 1024 * 1024
        {
            self.cut = true;
            return;
        }
        self.lines.push(Paragraph {
            page_after: true,
            ..Default::default()
        });
        self.out.paragraph_end();
        self.first = self.out.count;
        self.count += 1;
    }
    pub fn finish(self, title: &str) -> Section {
        debug_assert!(!self.pending());
        let mut part = self.out.finish(title);
        let mut layout = Formatting::new(self.lines, self.count);
        layout.truncated = self.cut;
        layout.origins = self.origins.into_boxed_slice();
        part.formatted = Some(Box::new(layout));
        part
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_boundaries_preserve_unicode_styles_manual_breaks_and_spacing() {
        let mut c = Content::default();
        let run = Run {
            color: Some([1, 2, 3]),
            ..Run::default()
        };
        let text = "ab猫".repeat(16000);
        c.text(&text, run);
        c.text("🪶", run);
        c.close(
            Paragraph {
                space_after: true,
                ..Paragraph::default()
            },
            Some(7),
        );
        c.text("a\nb\n", run);
        c.close(
            Paragraph {
                page_after: true,
                space_after: true,
                ..Paragraph::default()
            },
            Some(8),
        );
        let doc = c.finish("");
        assert_eq!(doc.spans.len(), 2);
        assert_eq!((doc.spans[0].start, doc.spans[0].end), (0, 48001));
        assert_eq!((doc.spans[1].start, doc.spans[1].end), (48002, 48006));
        assert_eq!(doc.body.text(), format!("{text}🪶\na\nb\n"));
        let layout = doc.formatted.as_ref().unwrap();
        assert_eq!(layout.origin(3), 8);
        let reader = crate::formats::Reader::new(crate::formats::Kind::Docx, vec![doc]);
        let expected = format!("{text}🪶\n\na\nb\n\n\n");
        assert_eq!(reader.export().text(), expected);
        let mut out = String::new();
        let result = reader.visit_export(|s| {
            out.push_str(s);
            if out.len() >= 1024 {
                Err("full")
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err("full"));
        assert!(out.len() < expected.len() && expected.starts_with(&out));
    }

    #[test]
    fn run_limits_accept_only_the_matching_character_prefix() {
        for (count, bytes, breaks, expected) in [
            (MAX_CHARS - 2, 0, 0, "猫a"),
            (0, 16 * 1024 * 1024 - 4, 0, "猫"),
            (0, 0, MAX_HARD_LINES - 1, "猫a"),
        ] {
            let mut c = Content::default();
            c.out.count = count;
            c.out.flushed = bytes;
            c.breaks = breaks;
            c.text("猫a\nb", Run::default());
            assert!(c.cut);
            assert_eq!(c.out.text, expected);
        }
    }
}
