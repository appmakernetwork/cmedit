//! Terminal cell geometry shared by painting, movement and hit testing.
#[path = "width_tables.rs"]
mod tables;
use tables::{WIDE, ZEROWIDTH};

fn contains(table: &[(u32, u32)], c: char) -> bool {
    let n = c as u32;
    table
        .get(table.partition_point(|&(_, end)| end < n))
        .is_some_and(|&(lo, _)| lo <= n)
}

pub fn char_width(c: char) -> usize {
    if c.is_control() {
        0
    } else if c < '\u{300}' {
        1
    } else if contains(ZEROWIDTH, c) {
        0
    } else {
        1 + usize::from(contains(WIDE, c))
    }
}

pub fn invisible(c: char) -> bool {
    matches!(c as u32, 0x200b|0x200e..=0x200f|0x202a..=0x202e|0x2060..=0x2064|0xfeff)
}

pub fn combining(c: char) -> bool {
    c >= '\u{300}'
        && !matches!(c as u32, 0x200b..=0x200f|0x202a..=0x202e|0x2060..=0x2064|0xfe00..=0xfeff)
        && contains(ZEROWIDTH, c)
}

pub fn caret(c: char) -> char {
    match c {
        '\u{7f}' => '?',
        '\u{0}'..='\u{1f}' => (c as u8 + 64) as char,
        _ => '[',
    }
}

pub fn glyph(d: usize, c: char) -> usize {
    if c < '\u{300}' {
        1
    } else if d > 0 && combining(c) {
        0
    } else {
        1 + usize::from(contains(WIDE, c))
    }
}

pub fn advance(tab: usize, d: usize, c: char) -> usize {
    if c == '\t' {
        tab.max(1) - d % tab.max(1)
    } else if c.is_control() {
        2
    } else {
        glyph(d, c)
    }
}

pub fn ui_width(d: usize, c: char) -> usize {
    if invisible(c) { 0 } else { glyph(d, c) }
}

pub fn cells(s: &str) -> usize {
    s.chars().fold(0, |d, c| d + ui_width(d, c))
}

pub fn take_cells(s: &str, width: usize) -> &str {
    let mut d = 0;
    for (i, c) in s.char_indices() {
        d += ui_width(d, c);
        if d > width {
            return &s[..i];
        }
    }
    s
}

pub fn suffix(s: &str, width: usize) -> &str {
    // dropCellsEnd charges the first printable mark one cell in the
    // original string, even after that mark is clipped. Keep the fast
    // backwards scan for a short suffix of a long path.
    let mut d = usize::from(s.chars().find(|&c| !invisible(c)).is_some_and(combining));
    for (i, c) in s.char_indices().rev() {
        d += ui_width(1, c);
        if d > width {
            return s[i + c.len_utf8()..].trim_start_matches(combining);
        }
    }
    s.trim_start_matches(combining)
}

pub fn input_window(s: &str, cur: usize, width: usize) -> (usize, usize) {
    let mut d = s.chars().take(cur).fold(0, |x, c| x + ui_width(x, c));
    if d < width {
        return (0, d);
    }
    let mut off = 0;
    for c in s.chars() {
        if d <= width.saturating_sub(1) && (off >= cur || !combining(c)) {
            break;
        }
        d = d.saturating_sub(ui_width(1, c));
        off += 1;
    }
    (off, d)
}

pub fn display(s: &str, col: usize, tab: usize) -> usize {
    s.chars().take(col).fold(0, |d, c| d + advance(tab, d, c))
}

pub fn column(s: &str, target: usize, tab: usize) -> usize {
    let mut d = 0;
    let mut col = 0;
    for c in s.chars() {
        let n = advance(tab, d, c);
        if d + n > target {
            break;
        }
        d += n;
        col += 1;
    }
    col
}

/// Data.Char.isSpace in the reference treats these three separators as
/// ordinary characters. Share the rule between wrapping and word motion.
pub(crate) fn break_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Greedy word wrap with absolute tab stops. Row bounds are character indices.
pub fn wrap(s: &str, width: usize, tab: usize) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    wrap_each(s, width, tab, |a, b| rows.push((a, b)));
    rows
}

/// Stream spans without allocating a second index for a long paragraph.
pub(crate) fn wrap_each(s: &str, width: usize, tab: usize, mut push: impl FnMut(usize, usize)) {
    if s.is_empty() || width == 0 {
        push(0, s.chars().count());
        return;
    }
    let (mut start, mut start_x, mut i, mut x) = (0, 0, 0, 0);
    let mut space = None;
    for c in s.chars() {
        let next = x + advance(tab, x, c);
        if next - start_x > width && i > start {
            let (end, xend) = space.take().unwrap_or((i, x));
            push(start, end);
            (start, start_x) = (end, xend);
            if next - start_x > width && i > start {
                push(start, i);
                (start, start_x) = (i, x);
            }
        }
        x = next;
        i += 1;
        if break_space(c) {
            space = Some((i, x));
        }
    }
    push(start, i);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_widths() {
        assert_eq!(display("\tx", 1, 4), 4);
        assert_eq!(display("abc", 3, 4), 3);
        assert_eq!(char_width('一'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        assert_eq!(column("\tx", 4, 4), 1);
        assert_eq!(column("\tx", 3, 4), 0);
        assert_eq!(display("ℹ️x", 2, 4), 2);
        assert_eq!(display("ℹ️x", 3, 4), 3);
        for c in "✨⌚⏳✅⚡🟥".chars() {
            assert_eq!(char_width(c), 2);
        }
        assert_eq!(cells("✨The Portal✨ Mount Shasta"), 27);
        assert_eq!(cells("👍 Reviews 📌 Map ℹ️ Information"), 32);
    }
    #[test]
    fn controls_and_marks() {
        let s = "a\u{301}界\t\u{1b}x";
        assert_eq!(column(s, 1, 4), 2);
        assert_eq!(column(s, 2, 4), 2);
        assert_eq!(column(s, 3, 4), 3);
        assert_eq!(display(s, 5, 4), 6);
        assert_eq!(take_cells(s, 1), "a\u{301}");
        assert_eq!(suffix("界a\u{301}b", 2), "a\u{301}b");
        assert_eq!(input_window("界abcd", 3, 4), (1, 2));
        assert_eq!(input_window("a\u{301}bc", 4, 3), (2, 2));
    }
    #[test]
    fn reference_range_order_and_clipped_marks() {
        for c in ['\u{1ab0}', '\u{1dff}', '\u{20dd}', '\u{20ff}'] {
            assert_eq!(char_width(c), 1);
            assert!(!combining(c));
            assert_eq!(display(&format!("x{c}"), 2, 4), 2);
        }
        assert_eq!(suffix("\u{301}xy", 2), "y");
        assert_eq!(suffix("\u{200b}\u{301}xy", 1), "");
        assert_eq!(suffix("a\u{301}xy", 2), "xy");
        assert_eq!(input_window("汉字汉字", 4, 6), (2, 4));
        assert_eq!(input_window("汉字汉字", 2, 10), (0, 4));
        assert_eq!(input_window("a\u{301}b", 2, 0), (2, 0));
    }
    #[test]
    fn wrapping() {
        assert_eq!(wrap("", 4, 4), vec![(0, 0)]);
        assert_eq!(wrap("hi there", 5, 4), vec![(0, 3), (3, 8)]);
        assert_eq!(wrap("a\tbcd", 4, 4), vec![(0, 2), (2, 5)]);
        assert_eq!(wrap("界ab", 1, 4), vec![(0, 1), (1, 2), (2, 3)]);
    }
}
