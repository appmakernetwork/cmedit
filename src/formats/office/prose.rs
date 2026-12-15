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
    pub fn literal(&mut self, c: char, run: Run) {
        if !self.marker.is_empty() {
            self.body.text(&self.marker, Run::default());
            self.marker.clear();
        }
        self.body.push(c, run);
        self.ws = c == ' ' || c == '\n';
    }
    pub fn collapsed(&mut self, s: &str, run: Run) {
        for c in s.chars() {
            if self.body.cut {
                break;
            }
            if crate::width::break_space(c) {
                if !self.ws && self.body.pending() {
                    self.literal(' ', run);
                }
            } else {
                self.literal(c, run);
            }
        }
    }
    pub fn close(&mut self, tight: bool) {
        self.par.space_after = !tight;
        self.body.close(std::mem::take(&mut self.par), None);
        self.ws = true;
    }
}
