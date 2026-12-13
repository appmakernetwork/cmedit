//! Share the two lines of a tile label between terminal cells and font
//! rasterisation. Measure forward and backward once, including kerning.
//! Long paths only need the as-yet-unclipped ends.
use super::Entry;
use crate::width;
use std::path::Path;

impl Entry {
    pub(crate) fn label_lines(
        &self,
        root: &Path,
        limit: f32,
        measure: impl Fn(Option<char>, char) -> (f32, f32),
    ) -> [String; 2] {
        let fit = |s: &str, max: f32| {
            let mut prev = None;
            let mut best = 0;
            let mut used = 0.;
            for (i, c) in s.char_indices() {
                if c == '.' && i > 0 && used * 2. >= max {
                    best = i;
                }
                let (kern, w) = measure(prev, c);
                used += kern + w;
                if used > max {
                    return (i, best);
                }
                if matches!(c, ' ' | '-' | '_') && used * 2. >= max {
                    best = i + c.len_utf8();
                }
                prev = Some(c);
            }
            (s.len(), best)
        };
        let tail = |s: &str| {
            if fit(s, limit).0 == s.len() {
                return s.to_owned();
            }
            let mut next = None;
            let mut used = measure(None, '…').1;
            let mut start = s.len();
            for (i, c) in s.char_indices().rev() {
                used += measure(None, c).1 + next.map_or(0., |n| measure(Some(c), n).0);
                if used > limit {
                    break;
                }
                start = i;
                next = Some(c);
            }
            format!("…{}", s[start..].trim_start_matches(width::combining))
        };
        let name: String = self.name.chars().filter(|c| !c.is_control()).collect();
        let (fit_end, best) = fit(&name, limit);
        if self.search_hit {
            let parent = self
                .path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .map(|p| p.to_string_lossy())
                .unwrap_or_default();
            let parent: String = parent.chars().filter(|c| !c.is_control()).collect();
            let first = if fit_end == name.len() {
                name
            } else {
                let end = fit(&name, (limit - measure(None, '…').1).max(0.)).0;
                format!("{}…", &name[..end])
            };
            [first, tail(&parent)]
        } else if fit_end == name.len() {
            [name, String::new()]
        } else {
            let end = if best > 0 { best } else { fit_end };
            [name[..end].to_owned(), tail(&name[end..])]
        }
    }
    pub(crate) fn cell_labels(&self, root: &Path, cells: usize) -> [String; 2] {
        self.label_lines(root, cells as f32, |prev, c| {
            (0., width::ui_width(usize::from(prev.is_some()), c) as f32)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrap_at_breaks_keep_extensions_and_show_hit_parents() {
        let dir = Path::new("/work");
        let lines = |path: &str, hit, w| {
            let mut file = Entry::new(dir.join(path), false, 0, 0);
            file.search_hit = hit;
            file.cell_labels(dir, w)
        };
        assert_eq!(lines("dist-ghc-test", false, 11), ["dist-ghc-", "test"]);
        assert_eq!(lines("abcde.txt", false, 6), ["abcde", ".txt"]);
        assert_eq!(lines("long filename.txt", false, 6), ["long ", "…e.txt"]);
        assert_eq!(lines("abc/child/needle.txt", true, 6), ["needl…", "…child"]);
        assert_eq!(lines("note.md", true, 8), ["note.md", ""]);
        assert_eq!(lines("字字字字.md", false, 5), ["字字", "….md"]);
    }
}
