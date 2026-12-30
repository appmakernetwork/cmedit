//! Sparse, read-only huge-file view. A 1000-line stride doubles as needed to
//! keep the index below 65536 offsets even for newline-only files.
use crate::{buffer::Pos, document::Document};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const MAX_LINE: usize = 64 * 1024;
const MAX_INDEX: usize = 65536;
const STRIDE: usize = 1000;

#[derive(Debug)]
pub struct Pager {
    pub total: usize,
    pub bytes: u64,
    pub start: usize,
    pub lines: Vec<String>,
    sep: u8,
    stride: usize,
    offsets: Vec<u64>,
}

/// One byte of tally per lane lets the compiler use vectors.
fn count(data: &[u8], byte: u8) -> usize {
    data.chunks(255)
        .map(|c| usize::from(c.iter().fold(0u8, |n, &b| n + u8::from(b == byte))))
        .sum()
}

impl Pager {
    pub fn open(path: &Path) -> io::Result<Document> {
        Self::open_checked(path, None)
    }
    pub(crate) fn open_checked(
        path: &Path,
        stop: Option<&crate::jobs::Cancellation>,
    ) -> io::Result<Document> {
        let mut f = crate::file::Checked(File::open(path)?, stop);
        let stamp = crate::file::stamp(path)?;
        let pager = Self::index(&mut f)?;
        if stamp != crate::file::stamp(path)? {
            return Err(io::Error::other("File changed while indexing"));
        }
        let mut doc = Document::default();
        doc.pager = Some(pager);
        doc.path = Some(path.into());
        doc.stamp = stamp;
        doc.readonly = true;
        Ok(doc)
    }
    fn index(mut reader: impl Read) -> io::Result<Self> {
        let mut data = vec![0u8; 256 * 1024];
        let mut size = 0u64;
        let mut ends = [0usize; 2];
        let mut stride = [STRIDE; 2];
        let mut offsets = [vec![0u64], vec![0u64]];
        let mut last = 0;
        loop {
            let n = reader.read(&mut data)?;
            if n == 0 {
                break;
            }
            if size < 8192 && data[..n.min(8192 - size as usize)].contains(&0) {
                return Err(io::Error::other("Binary file — cannot page as text"));
            }
            let mut j = 0;
            while j < n {
                // Counting is much faster than finding each line, and only
                // the line that completes a stride needs its offset.
                let part = &data[j..n.min(j + 1024)];
                let feeds = count(part, b'\n');
                let id = usize::from(ends[0] == 0 && feeds == 0);
                let ahead = if id == 0 { feeds } else { count(part, b'\r') };
                if (ends[0] > 0 || feeds == 0) && ends[id] % stride[id] + ahead < stride[id] {
                    ends[id] += ahead;
                    j += part.len();
                    continue;
                }
                let end = j + part.len();
                while j < end {
                    let id = match data[j] {
                        b'\n' => 0,
                        b'\r' if ends[0] == 0 => 1,
                        _ => {
                            j += 1;
                            continue;
                        }
                    };
                    j += 1;
                    ends[id] += 1;
                    if ends[id].is_multiple_of(stride[id]) {
                        if offsets[id].len() >= MAX_INDEX {
                            let mut keep = false;
                            offsets[id].retain(|_| {
                                keep = !keep;
                                keep
                            });
                            stride[id] *= 2;
                        }
                        offsets[id].push(size + j as u64);
                    }
                }
            }
            last = data[n - 1];
            size += n as u64;
        }
        let i = usize::from(ends[0] == 0 && ends[1] > 0);
        let sep = b"\n\r"[i];
        let total = (ends[i] + usize::from(last != sep)).max(1);
        Ok(Self {
            total,
            bytes: size,
            start: 0,
            lines: vec![],
            sep,
            stride: stride[i],
            offsets: std::mem::take(&mut offsets[i]),
        })
    }
    pub fn contains(&self, top: usize, h: usize) -> bool {
        self.start <= top && (top + h).min(self.total) <= self.start + self.lines.len()
    }
    pub fn fill(&mut self, path: &Path, top: usize, h: usize) -> io::Result<()> {
        let start = top.saturating_sub(64);
        let count = (h + 128).min(self.total - start);
        let block = start / self.stride;
        let mut input = BufReader::with_capacity(65536, File::open(path)?);
        input.seek(SeekFrom::Start(self.offsets[block]))?;
        for _ in block * self.stride..start {
            if input.skip_until(self.sep)? == 0 {
                return Err(io::Error::other("File shortened on disk"));
            }
        }
        let mut lines = Vec::with_capacity(count);
        for i in 0..count {
            let mut bytes = Vec::new();
            while bytes.len() < MAX_LINE {
                let chunk = input.fill_buf()?;
                if chunk.is_empty() {
                    break;
                }
                let split = chunk.iter().position(|&c| c == self.sep);
                let end = split.unwrap_or(chunk.len());
                let take = end.min(MAX_LINE - bytes.len());
                bytes.extend_from_slice(&chunk[..take]);
                if split.is_some() {
                    input.consume(end + 1);
                    break;
                }
                input.consume(end);
                if bytes.len() == MAX_LINE && i + 1 < count {
                    input.skip_until(self.sep)?;
                    break;
                }
            }
            if self.sep == b'\n' && bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
            let s = if start + i == 0 {
                bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)
            } else {
                &bytes
            };
            lines.push(String::from_utf8_lossy(s).into_owned())
        }
        self.start = start;
        self.lines = lines;
        Ok(())
    }
    pub fn get(&self, i: usize) -> Option<&str> {
        self.lines
            .get(i.checked_sub(self.start)?)
            .map(String::as_str)
    }
    pub fn selected(&self, a: Pos, b: Pos) -> Option<String> {
        let (start, end) = (a.line.min(b.line), a.line.max(b.line));
        if end >= self.total || end - start >= 128 || !self.contains(start, end - start + 1) {
            return None;
        }
        Some(self.lines[start - self.start..=end - self.start].join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scrollbar_targets_use_the_pager_window_and_tab_width() {
        use crate::{
            editor::Editor,
            input::{Button, Key, Mouse},
            render::{Screen, Style, draw},
        };
        let text = ("\t".repeat(30) + "tail\n").repeat(75);
        let mut p = Pager::index(text.as_bytes()).unwrap();
        p.lines = text.lines().map(str::to_owned).collect();
        let mut e = Editor::new(16, 72, Default::default());
        e.config.tab_width = 4;
        e.doc_mut().pager = Some(p);
        e.doc_mut().readonly = true;
        let l = e.layout();
        let mut s = Screen::default();
        draw(&e, &mut s);
        let x = l.cols - 1;
        let y = l.top + l.view.height;
        assert_eq!(s.cells[y * l.cols + l.left].ch, '█');
        assert_eq!(s.cells[l.top * l.cols + x].style, Style::Scroll);
        let mouse = |x, y, drag| {
            Key::Mouse(Mouse {
                x,
                y,
                button: Button::Left,
                pressed: true,
                drag,
                mods: Default::default(),
                clicks: 1,
            })
        };
        e.update(mouse(l.left, y, false));
        e.update(mouse(x, 0, true));
        assert_eq!(e.doc().left, 124 - l.view.width);
        e.update(mouse(x, l.top, false));
        e.update(mouse(0, l.rows - 1, true));
        assert_eq!(e.doc().top.line, 75 - l.view.height);
        draw(&e, &mut s);
        assert_eq!(s.cells[(y - 1) * l.cols + x].ch, '█');
        assert_eq!(s.cells[(y - 1) * l.cols + x - 1].ch, 'l');
        assert!(e.doc().buffer.is_empty());
        assert!(!e.doc().modified());
    }

    #[test]
    fn indexes_final_and_cr_only_lines() {
        for (s, n, sep) in [
            ("a\rb\r", 2, b'\r'),
            ("a\r\nb\r\n", 2, b'\n'),
            ("a\nb", 2, b'\n'),
            ("", 1, b'\n'),
        ] {
            let p = Pager::index(s.as_bytes()).unwrap();
            assert_eq!((p.total, p.sep), (n, sep))
        }
        assert!(Pager::index(b"\0bin".as_slice()).is_err());
    }
    #[test]
    fn stride_offsets_match_a_byte_by_byte_reader() {
        // Sizes straddle the counting blocks, the read buffer and strides.
        let mut seed = 7u32;
        for (sep, long) in [("\n", 3), ("\r\n", 90), ("\r", 40), ("\n", 700)] {
            let mut text = String::from("\r");
            let mut starts = vec![0u64];
            for i in 1..=5200 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                text.extend(std::iter::repeat_n('x', (seed >> 16) as usize % long));
                text.push_str(sep);
                // A lone CR before the first LF is not a line in LF text,
                // but it is one where CR is the separator.
                let line = i + usize::from(sep == "\r");
                if line.is_multiple_of(STRIDE) {
                    starts.push(text.len() as u64)
                }
            }
            let p = Pager::index(text.as_bytes()).unwrap();
            assert_eq!(p.offsets, starts, "{sep:?} {long}");
            assert_eq!(p.total, 5200 + usize::from(sep == "\r"));
        }
    }
    #[test]
    fn long_line_and_window_skip_are_bounded() {
        let path = std::env::temp_dir().join(format!("cm-rs-paged-{}", std::process::id()));
        let data = format!("{}\n{}last", "a".repeat(2 * MAX_LINE), "b\n".repeat(3000));
        std::fs::write(&path, &data).unwrap();
        let mut p = Pager::index(data.as_bytes()).unwrap();
        p.fill(&path, 0, 20).unwrap();
        assert_eq!(p.get(0).unwrap().len(), MAX_LINE);
        assert_eq!(p.get(1), Some("b"));
        assert_eq!(p.selected(Pos::start(2), Pos::start(130)), None);
        p.fill(&path, 3000, 20).unwrap();
        assert_eq!(p.get(3001), Some("last"));
        std::fs::remove_file(&path).unwrap();
    }
}
