//! Shared paragraph output for XML container formats. Whitespace is
//! collapsed across tag boundaries, but explicit spaces and tabs survive.
use crate::formats::rtf::{Content, Paragraph, Run};

#[derive(Default)]
pub(super) struct Prose {
    pub body: Content,
    pub par: Paragraph,
    pub marker: String,
    ws: bool,
}
impl Prose {
    fn marker(&mut self) {
        if !self.marker.is_empty() {
            self.body.text(&self.marker, Run::default());
            self.marker.clear();
        }
    }
    pub fn literal(&mut self, c: char, run: Run) {
        self.marker();
        self.body.push(c, run);
        self.ws = c == ' ' || c == '\n';
    }
    fn text(&mut self, s: &str, run: Run) {
        if !s.is_empty() {
            self.marker();
            self.body.text(s, run);
            self.ws = s.ends_with(' ');
        }
    }
    pub fn collapsed(&mut self, s: &str, run: Run) {
        if self.body.cut {
            return;
        }
        // Keep ordinary words and single spaces in one styled run.
        let mut start = 0;
        let mut space = self.ws || !self.body.pending();
        for (i, c) in s.char_indices() {
            let whitespace = crate::width::break_space(c);
            if whitespace && (space || c != ' ') {
                self.text(&s[start..i], run);
                if !space {
                    self.literal(' ', run);
                }
                if self.body.cut {
                    return;
                }
                start = i + c.len_utf8();
            }
            space = whitespace;
        }
        self.text(&s[start..], run);
    }
    pub fn close(&mut self, tight: bool) {
        self.par.space_after = !tight;
        self.body.close(std::mem::take(&mut self.par), None);
        self.ws = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collapse_across_tags_preserves_markers_and_spaces_in_their_original_style() {
        let mut p = Prose {
            marker: "• ".into(),
            ..Default::default()
        };
        let red = Run {
            color: Some([255, 0, 0]),
            ..Default::default()
        };
        p.collapsed("  \t", red);
        p.collapsed(" \u{a0}一 two  ", red);
        p.collapsed(" \tβ\u{2002}  three\u{2028}!", Run::default());
        p.literal('\t', red);
        p.collapsed(" a", red);
        p.close(false);
        let doc = p.body.finish("");
        assert_eq!(doc.body.text(), "• 一 two β three\u{2028}!\t a");
        assert_eq!(doc.spans.len(), 2);
        assert_eq!((doc.spans[0].start, doc.spans[0].end), (2, 8));
        assert_eq!(doc.spans[1].end - doc.spans[1].start, 3);
    }
}
