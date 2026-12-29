use super::{Point, Tab};
use crate::{buffer::Pos, lint::location, vt};
pub enum Link {
    Url(String),
    File(String, Pos),
}
/// Diff paths are ambiguous. Prefer a literal match before trying
/// the path without Git's old/new side prefix.
pub(crate) fn alternatives(path: &std::path::Path) -> impl Iterator<Item = &std::path::Path> {
    std::iter::once(path).chain(
        path.strip_prefix("a")
            .or_else(|_| path.strip_prefix("b"))
            .ok()
            .filter(|rest| !rest.as_os_str().is_empty()),
    )
}
impl Link {
    pub fn label(&self) -> String {
        match self {
            Self::Url(u) => u.clone(),
            Self::File(path, pos) if *pos == Pos::ZERO => path.clone(),
            Self::File(path, pos) => format!("{}:{}:{}", path, pos.line + 1, pos.col + 1),
        }
    }
    pub fn parse(word: &str) -> Option<Link> {
        if word.len() > 4096 || word.contains(char::is_control) {
            return None;
        }
        let word = word
            .trim_matches(['\'', '"', '[', ']', '<', '>', '`'])
            .trim_end_matches(['.', ',', ';']);
        if word.starts_with("https://") || word.starts_with("http://") {
            return Some(Link::Url(word.into()));
        }
        let word = word
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(word);
        if let Some(path) = word.strip_prefix("file://").filter(|p| p.starts_with('/')) {
            // A display link uses replacement characters for invalid UTF-8.
            // Working-directory reports remain strict. Reject controls in both.
            return Some(Link::File(vt::percent_decode(path, true)?, Pos::ZERO));
        }
        if word.contains("://") {
            return None;
        }
        if let Some((path, p)) = location(word) {
            return Some(Link::File(path.to_owned(), p));
        }
        // Extensionless files (including build scripts) are only hinted
        // after the driver verifies them in the terminal directory.
        (word.chars().any(char::is_alphabetic)
            && word
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')))
        .then(|| Link::File(word.to_owned(), Pos::ZERO))
    }
}
impl Tab {
    pub fn link(&self, point: Point) -> Option<Link> {
        self.link_span(point).map(|(link, _, _)| link)
    }
    pub(crate) fn link_span(&self, (y, x): Point) -> Option<(Link, usize, usize)> {
        let line = self.vt.cells(y)?;
        let head = line.get(x)?;
        if let Some(url) = head.link() {
            return Some((Link::parse(url)?, x, x + 1));
        }
        if head.ch.is_whitespace() {
            return None;
        }
        let mut a = x;
        let mut b = x + 1;
        while a > 0 && !line[a - 1].ch.is_whitespace() {
            a -= 1
        }
        while b < line.len() && !line[b].ch.is_whitespace() {
            b += 1
        }
        while a < b && matches!(line[a].ch, '\'' | '"' | '[' | '<' | '`') {
            a += 1;
        }
        while b > a
            && matches!(
                line[b - 1].ch,
                '\'' | '"' | ']' | '>' | '`' | '.' | ',' | ';' | ':'
            )
        {
            b -= 1;
        }
        if b > a + 1 && line[a].ch == '(' && line[b - 1].ch == ')' {
            a += 1;
            b -= 1;
        }
        if !(a..b).contains(&x) {
            return None;
        }
        Some((Link::parse(&vt::text(&line[a..b]))?, a, b))
    }
}
