//! Choose a face before measuring each character. Keep the resolver lazy.
//! An empty parent span needs no font, and a working first choice need
//! not open the rest of a potentially expensive fallback list.
use crate::vector::font::{self, Book};

// Until there is a shaper, joiners and variation selectors cannot change
// the neighbouring outlines. They must not add a missing-glyph advance
// or cause a search through the entire font catalogue.
pub(super) fn format_char(c: char) -> bool {
    matches!(c as u32,
        0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x2069 |
        0xfe00..=0xfe0f | 0xfeff | 0xe0100..=0xe01ef)
}

// Read the already-decoded text nodes, including character references and
// local entities. Embedded documents share the book and may introduce new
// letters, so leave the font complete when an image is present.
pub(super) fn letters(
    tree: &super::Tree<'_>,
    stop: &dyn Fn() -> bool,
) -> Option<std::sync::Arc<[char]>> {
    let mut chars = std::collections::BTreeSet::new();
    let mut left = 200_000usize;
    for node in &tree.nodes {
        if node.tag == "image" || stop() {
            return None;
        }
        for c in node.text().chars() {
            left = left.checked_sub(1)?;
            if left.is_multiple_of(4096) && stop() {
                return None;
            }
            if !format_char(c) {
                chars.insert(if c.is_ascii_whitespace() { ' ' } else { c });
            }
            if chars.len() > font::MAX_LABEL_CHARS {
                return None;
            }
        }
    }
    Some(chars.into_iter().collect())
}

// These are family requests to the document's existing bounded font
// resolver. Prefer the small coverage fonts before a full CJK collection.
// A face found for one script must not take over an unrelated script
// just because an earlier character happened to request it.
fn coverage(c: char) -> &'static [&'static str] {
    match c as u32 {
        0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7ff => {
            &["Unifont, Malgun Gothic, Noto Sans CJK"]
        }
        0x2e80..=0x9fff | 0xf900..=0xfaff | 0xff01..=0xffef | 0x20000..=0x323af => &[
            "Droid Sans Fallback Full",
            "Unifont, Noto Sans CJK, MS Gothic",
        ],
        0x2190..=0x23ff | 0x27c0..=0x2aff | 0x1d400..=0x1d7ff => {
            &["Noto Sans Math, Cambria Math", "Noto Sans Symbols 2"]
        }
        0x2400..=0x27bf | 0x2b00..=0x2bff | 0x1f000..=0x1faff => &[
            "Noto Sans Symbols 2",
            "Symbola Hint, Symbola, Segoe UI Symbol",
        ],
        _ => &[],
    }
}

pub(super) fn selector(
    family: &str,
    bold: bool,
    italic: bool,
) -> impl FnMut(&mut Book<'_>, char) -> (u16, usize) {
    let mut primary = None;
    let mut tried = Vec::new();
    let names = if family.len() <= 512 { family } else { "" };
    let mut remaining =
        font::family::names(names)
            .take(12)
            .chain(["sans-serif", "serif", "monospace"]);
    let mut extra = Vec::new();
    move |fonts, c| {
        let first = *primary.get_or_insert_with(|| fonts.select(family, bold, italic));
        if let Some(gid) = fonts.get(first).glyph(c) {
            return (first, gid);
        }
        for &face in &tried {
            if let Some(gid) = fonts.get(face).glyph(c) {
                return (face, gid);
            }
        }
        for name in remaining.by_ref() {
            if name.is_empty() || name == family {
                continue;
            }
            let face = fonts.select(name, bold, italic);
            if face == first || tried.contains(&face) {
                continue;
            }
            tried.push(face);
            if let Some(gid) = fonts.get(face).glyph(c) {
                return (face, gid);
            }
        }
        for &name in coverage(c) {
            let face = if let Some(&(_, id)) = extra.iter().find(|&&(n, _)| n == name) {
                id
            } else {
                let id = fonts.select(name, bold, italic);
                extra.push((name, id));
                id
            };
            if let Some(gid) = fonts.get(face).glyph(c) {
                return (face, gid);
            }
        }
        (first, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, sync::Arc};

    fn narrow() -> Arc<font::Face> {
        let data = include_bytes!("../../../tests/data/font/narrow.ttf");
        Arc::new(font::Face::parse(data.as_slice().into(), 0).unwrap())
    }

    #[test]
    fn collect_decoded_characters_once_and_decline_unknown_embedded_text() {
        use super::super::{Tree, parse_with_text_fonts};
        let src = r#"<svg><text font-family="A">東&#x4eac;  東</text>
            <text font-family="B">Q&#65039;<tspan>9</tspan></text></svg>"#;
        let mut snapshots = vec![];
        let log = RefCell::new(&mut snapshots);
        let face = font::bundled("sans-serif");
        parse_with_text_fonts(
            src,
            &|_| None,
            &|_, _, _, chars| {
                log.borrow_mut().push(chars().unwrap());
                Some(face.clone())
            },
            &|| false,
        )
        .unwrap();
        assert!(snapshots.len() >= 2);
        assert_eq!(&*snapshots[0], &[' ', '9', 'Q', '京', '東']);
        assert!(snapshots.iter().all(|s| Arc::ptr_eq(s, &snapshots[0])));
        let tree = Tree::read("<svg><image href='other.svg'/></svg>", &|| false).unwrap();
        assert!(letters(&tree, &|| false).is_none());
        let tree = Tree::read(src, &|| false).unwrap();
        assert!(letters(&tree, &|| true).is_none());
    }

    #[test]
    fn genuine_missing_glyphs_warn_once_but_variation_selectors_do_not() {
        let face = narrow();
        let render = |text: &str| {
            let svg = format!("<svg><text y='10'>{text}</text></svg>");
            super::super::parse_with_fonts(&svg, &|_| None, &|_, _, _| Some(face.clone()), &|| {
                false
            })
            .unwrap()
        };
        assert!(render("a&#xfe0f;&#x200d;a").warnings.is_empty());
        assert_eq!(
            render("aＺＺ").warnings,
            ["SVG text omitted: missing glyph"]
        );
    }

    #[test]
    fn unused_fonts_stay_cold_and_names_with_commas_stay_together() {
        let first = narrow();
        let second = font::bundled("monospace");
        let requested = RefCell::new(vec![]);
        let family = "First, 'North, South', Large";
        let resolve = |name: &str, bold: bool, italic: bool| {
            assert!(bold && !italic);
            requested.borrow_mut().push(name.to_string());
            match name {
                x if x == family || x == "First" => Some(first.clone()),
                "'North, South'" => Some(second.clone()),
                _ => panic!("unused family {name} loaded"),
            }
        };
        let mut book = Book::provided(&resolve);
        let mut pick = selector(family, true, false);
        assert!(requested.borrow().is_empty());
        let (id, _) = pick(&mut book, 'a');
        assert!(Arc::ptr_eq(&first, &book.shared(id)));
        assert_eq!(requested.borrow().len(), 1);
        for c in ['Z', 'Y', 'Z'] {
            let (id, gid) = pick(&mut book, c);
            assert!(Arc::ptr_eq(&second, &book.shared(id)));
            assert_eq!(Some(gid), second.glyph(c));
        }
        assert_eq!(*requested.borrow(), [family, "First", "'North, South'"]);
    }

    #[test]
    fn a_symbol_fallback_does_not_replace_the_preferred_math_face() {
        let first = narrow();
        let symbols = font::bundled("monospace");
        let math = font::bundled("serif");
        let resolve = |name: &str, _: bool, _: bool| {
            Some(match name {
                "Noto Sans Symbols 2" => symbols.clone(),
                "Noto Sans Math, Cambria Math" => math.clone(),
                _ => first.clone(),
            })
        };
        let mut book = Book::provided(&resolve);
        let mut pick = selector("First", false, false);
        for (c, face) in [
            ('✓', &symbols),
            ('→', &math),
            ('a', &first),
            ('✓', &symbols),
        ] {
            let (id, gid) = pick(&mut book, c);
            assert_ne!(gid, 0);
            assert!(Arc::ptr_eq(face, &book.shared(id)));
        }
    }

    #[test]
    fn a_child_with_its_own_font_does_not_load_the_parents_face() {
        let src =
            r#"<svg><text font-family="Large"><tspan font-family="Small">a</tspan></text></svg>"#;
        let resolve = |name: &str, _: bool, _: bool| {
            assert_eq!(name, "Small");
            Some(narrow())
        };
        let scene = super::super::parse_with_fonts(src, &|_| None, &resolve, &|| false).unwrap();
        assert!(!scene.nodes.is_empty());
    }
}
