//! Quick Look state and shared cell/pixel geometry. A session belongs to
//! one folder visit. A resize or a page change invalidates a worker reply.
use super::Folder;
use crate::{
    dialog::Rect,
    editor::{Editor, Layout},
    formats::image::Image,
    width,
};
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct Look {
    pub page: usize,
    pub pages: usize,
    pub result: Option<(Request, Arc<Preview>)>,
}
#[derive(Debug, Default)]
pub struct Preview {
    #[cfg(test)]
    pub(crate) pdf_source: Option<std::sync::Weak<str>>,
    /// The file may have changed since its directory was listed.
    pub modified: Option<[i32; 5]>,
    pub card: bool,
    pub runs: Vec<Vec<crate::syntax::Run>>,
    pub image: Option<Arc<Image>>,
    pub lines: Vec<String>,
    pub facts: String,
    pub pages: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub document: u64,
    pub revision: u64,
    pub session: u64,
    pub index: usize,
    pub page: usize,
    pub cells: (usize, usize),
    pub pixels: (usize, usize),
}
impl Preview {
    pub fn picture(img: Image, facts: String) -> Self {
        Self {
            image: Some(Arc::new(img)),
            facts,
            ..Default::default()
        }
    }
}
impl Request {
    pub fn current(e: &Editor) -> Option<Self> {
        let f = e.doc().folder.as_deref()?;
        let q = f.look.as_ref()?;
        f.active()?;
        let b = body(e.layout());
        if b.w == 0 || b.h == 0 {
            return None;
        }
        let (cw, ch) = e.caps.cell_size().unwrap_or((8, 16));
        let w = b.w * cw;
        let h = b.h * ch;
        let scale = (4096. / w.max(h) as f64)
            .min((12_000_000. / (w * h) as f64).sqrt())
            .min(1.);
        Some(Self {
            document: e.doc().id,
            revision: f.revision,
            session: f.session,
            index: f.selected,
            page: q.page,
            cells: (b.w, b.h),
            pixels: (
                ((w as f64 * scale) as usize).max(1),
                ((h as f64 * scale) as usize).max(1),
            ),
        })
    }
    pub fn publish(self, e: &mut Editor, content: Arc<Preview>) -> bool {
        if Self::current(e) != Some(self) {
            return false;
        }
        let q = e.doc_mut().folder.as_mut().unwrap().look.as_mut().unwrap();
        q.pages = content.pages;
        q.result = Some((self, content));
        true
    }
}
pub fn shown(e: &Editor) -> Option<&Preview> {
    let (key, content) = e.doc().folder.as_ref()?.look.as_ref()?.result.as_ref()?;
    let request = Request::current(e)?;
    let same = (
        request.document,
        request.session,
        request.revision,
        request.index,
        request.page,
    ) == (key.document, key.session, key.revision, key.index, key.page);
    let fits = content.image.as_ref().is_some_and(|image| {
        !content.card && image.width <= request.pixels.0 && image.height <= request.pixels.1
    });
    (same && (request == *key || fits)).then_some(content)
}
pub fn body(l: Layout) -> Rect {
    Rect {
        x: l.left + 1,
        y: l.top + 3,
        w: l.view.width.saturating_sub(2),
        h: l.view.height.saturating_sub(4),
    }
}
pub fn center(r: Rect, cell: (usize, usize), img: &Image) -> Rect {
    let w = img.width.div_ceil(cell.0).min(r.w);
    let h = img.height.div_ceil(cell.1).min(r.h);
    Rect {
        x: r.x + (r.w - w) / 2,
        y: r.y + (r.h - h) / 2,
        w,
        h,
    }
}
impl Folder {
    pub fn open_look(&mut self) {
        if self.active().is_some() {
            self.drag = None;
            self.location = None;
            self.session = self.session.wrapping_add(1);
            self.look = Some(Look::default());
        }
    }
    pub fn turn_preview(&mut self, delta: isize) {
        let Some(q) = self.look.as_mut() else { return };
        let page = q
            .page
            .saturating_add_signed(delta)
            .min(q.pages.saturating_sub(1));
        if q.page != page {
            q.page = page;
            q.result = None;
        }
    }
}

/// Decode a sample only. No escape or other terminal control can enter
/// the screen as part of an untrusted document preview.
pub fn lines(sample: &[u8]) -> Option<Vec<String>> {
    let sample = &sample[..sample.len().min(65536)];
    if sample.contains(&0) {
        return None;
    }
    Some(
        String::from_utf8_lossy(sample.strip_prefix(b"\xef\xbb\xbf").unwrap_or(sample))
            .lines()
            .take(400)
            .map(|line| {
                line.trim_end_matches('\r')
                    .chars()
                    .take(1000)
                    .map(|ch| {
                        if ch.is_control() && ch != '\t' {
                            '\u{fffd}'
                        } else {
                            ch
                        }
                    })
                    .collect()
            })
            .collect(),
    )
}
pub fn wrap(lines: &[String], (cols, rows): (usize, usize)) -> Vec<String> {
    let mut out = Vec::new();
    for line in lines {
        if out.len() >= rows {
            break;
        }
        let clean = line.replace('\t', "    ");
        let mut chars = clean.chars();
        for (lo, hi) in width::wrap(&clean, cols.max(1), 4) {
            if out.len() >= rows {
                break;
            }
            let mut row: String = chars.by_ref().take(hi - lo).collect();
            row.truncate(row.trim_end().len());
            out.push(row)
        }
    }
    out
}
pub fn table(lines: &[String], (cols, rows): (usize, usize)) -> Vec<String> {
    use crate::{
        buffer::Buffer,
        csv::{Cell, Table, unquote},
    };
    let buf = Buffer::new(&lines.join("\n"));
    let Ok(t) = Table::build(&buf, ',') else {
        return wrap(lines, (cols, rows));
    };
    let mut widths = vec![0; t.cols().min(cols / 2 + 1)];
    let mut values = Vec::new();
    for y in 0..t.rows().min(rows) {
        let record = t.row_text(&buf, y);
        let mut cells = vec![];
        for (x, w) in widths.iter_mut().enumerate().take(t.row_len(y)) {
            let value = unquote(t.raw(&record, Cell::new(y, x))).replace(['\n', '\t'], " ");
            *w = (*w).max(width::cells(&value));
            cells.push(value)
        }
        values.push(cells)
    }
    values
        .into_iter()
        .map(|cells| {
            let mut row = String::new();
            let mut x = 0;
            for (value, w) in cells.iter().zip(&widths) {
                if x >= cols {
                    break;
                }
                let s = width::take_cells(value, cols - x);
                row.push_str(s);
                row.extend(std::iter::repeat_n(
                    ' ',
                    (w + 2).min(cols - x).saturating_sub(width::cells(s)),
                ));
                x += w + 2
            }
            row.truncate(row.trim_end().len());
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_samples_are_wrapped_by_cells() {
        assert!(lines(b"a\0b").is_none());
        assert_eq!(
            lines(b"\xef\xbb\xbfone\r\n\ttwo\x1b\nthree\xff").unwrap(),
            ["one", "\ttwo�", "three�"]
        );
        assert_eq!(lines(&[b'a'; 2000]).unwrap()[0].len(), 1000);
        assert_eq!(
            wrap(
                &["one two three four".into(), "".into(), "x".repeat(25)],
                (10, 20)
            ),
            [
                "one two",
                "three four",
                "",
                "xxxxxxxxxx",
                "xxxxxxxxxx",
                "xxxxx"
            ]
        );
        assert_eq!(wrap(&["中文字符串".into()], (6, 2)), ["中文字", "符串"]);
    }
}
