//! Page-space hit testing. Group adjacent glyphs into visual lines, and
//! return both the selected text and the merged rectangles to highlight.
use super::{PageGlyph, Rect};

fn middle(r: Rect) -> f32 {
    r.y + r.h * 0.5
}
pub fn text_in(glyphs: &[PageGlyph], area: Rect) -> (String, Vec<Rect>) {
    let mut hits: Vec<_> = glyphs
        .iter()
        .filter(|g| g.bounds.intersects(area))
        .collect();
    hits.sort_by(|a, b| middle(a.bounds).total_cmp(&middle(b.bounds)));
    let mut text = String::new();
    let mut boxes = vec![];
    let mut rest = &mut hits[..];
    while let Some(first) = rest.first() {
        let y = middle(first.bounds) + first.bounds.h.max(0.001) * 0.48;
        let len = rest.partition_point(|g| middle(g.bounds) <= y).max(1);
        let (line, tail) = rest.split_at_mut(len);
        rest = tail;
        line.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        if !text.is_empty() {
            text.push('\n')
        }
        let mut run = None::<Rect>;
        for g in line {
            let rect = g.bounds;
            if let Some(prev) = run {
                let gap = rect.x - prev.right();
                if gap > 0.17 * rect.h && !text.ends_with([' ', '\n']) && !g.text.starts_with(' ') {
                    text.push(' ')
                }
                if gap > rect.h * 0.75 {
                    boxes.push(prev);
                    run = None
                }
            }
            run = Some(run.map_or(rect, |r| r.union(rect)));
            for c in g.text.chars() {
                match c {
                    '\u{fb00}' => text += "ff",
                    '\u{fb01}' => text += "fi",
                    '\u{fb02}' => text += "fl",
                    '\u{fb03}' => text += "ffi",
                    '\u{fb04}' => text += "ffl",
                    c if !c.is_control() => text.push(c),
                    _ => (),
                }
            }
            if text.len() > 16 * 1024 * 1024 {
                return (text, boxes);
            }
        }
        if let Some(r) = run {
            boxes.push(r)
        }
        while text.ends_with(' ') {
            text.pop();
        }
        if text.len() > 16 * 1024 * 1024 {
            break;
        }
    }
    (text.trim().to_owned(), boxes)
}
