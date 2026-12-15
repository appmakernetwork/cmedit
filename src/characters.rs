//! Character classes shared by word navigation, literal and regex matches.
//! Position-sensitive mappings address one original scalar. Unicode's derived
//! Alphabetic set also contains some combining marks, unlike the letters
//! and numbers recognised by the reference editor.
#[path = "character_tables.rs"]
mod tables;

#[inline]
pub fn is_word(c: char) -> bool {
    if c.is_ascii() {
        return c == '_' || c.is_ascii_alphanumeric();
    }
    let i = c as usize;
    let page = tables::PAGES[i >> 8] as usize;
    tables::WORDS[page][(i >> 6) & 3] & (1u64 << (i & 63)) != 0
}

/// The reference scanner uses letters only at the start of an
/// identifier. The generic word class also contains numbers.
#[inline]
pub(crate) fn is_alpha(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic()
    } else {
        is_word(c) && !c.is_numeric()
    }
}

#[inline]
pub(crate) fn is_upper(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_uppercase()
    } else {
        is_alpha(c) && (c.is_uppercase() || lower(c) != c)
    }
}

fn mapped(c: char, ranges: &[(u32, u32, u32, i32)]) -> char {
    let n = c as u32;
    if let Some(&(start, _, stride, delta)) =
        ranges.get(ranges.partition_point(|&(_, end, _, _)| end < n))
        && n >= start
        && (stride == 1 || (n - start) & 1 == 0)
    {
        return char::from_u32(n.wrapping_add_signed(delta)).unwrap_or(c);
    }
    c
}

#[inline]
pub(crate) fn lower(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        mapped(c, tables::LOWER)
    }
}

#[inline]
pub(crate) fn upper(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_uppercase()
    } else {
        mapped(c, tables::UPPER)
    }
}

/// Full case folding for text sort keys. Expansions change the length,
/// so matching and cursor calculations continue to use simple mappings.
pub(crate) fn push_folded(out: &mut String, c: char) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
    } else if let Ok(i) = tables::FOLD.binary_search_by_key(&c, |&(k, _)| k) {
        out.push_str(tables::FOLD[i].1);
    } else {
        out.push(lower(c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_classes_and_simple_mappings() {
        assert!(is_word('漢') && is_word('১') && is_word('_'));
        assert!(!is_word('े') && !is_word('\u{301}') && !is_word('€'));
        assert_eq!(lower('İ'), 'i');
        assert_eq!(lower('K'), 'k');
        assert_eq!(upper('ß'), 'ß');
        assert_eq!(upper('ᾀ'), 'ᾈ');
        let mut folded = String::new();
        for c in "ẞﬃſςİ".chars() {
            push_folded(&mut folded, c);
        }
        assert_eq!(folded, "ssffisσi\u{307}");
    }

    #[test]
    #[ignore = "make parity-characters builds the Haskell oracle"]
    fn all_scalars() {
        let result = std::process::Command::new("target/hs-chars")
            .output()
            .unwrap();
        assert!(result.status.success());
        let (data, tail) = result.stdout.as_chunks::<8>();
        let mut records = data.iter();
        let folded = std::process::Command::new("target/hs-chars")
            .arg("--fold")
            .output()
            .unwrap();
        assert!(folded.status.success());
        let mut expected = folded.stdout.split(|&b| b == 255);
        let mut text = String::new();
        let mut checked = 0;
        for c in (0..=0x10ffff).filter_map(char::from_u32) {
            text.clear();
            push_folded(&mut text, c);
            assert_eq!(
                text.as_bytes(),
                expected.next().unwrap(),
                "U+{:04X}",
                c as u32
            );
            let row = records.next().unwrap();
            let code = |i| {
                char::from_u32(u32::from_le_bytes([row[i], row[i + 1], row[i + 2], 0])).unwrap()
            };
            assert_eq!(
                (
                    is_word(c),
                    crate::width::break_space(c),
                    is_alpha(c),
                    is_upper(c),
                    lower(c),
                    upper(c)
                ),
                (
                    row[0] != 0,
                    row[1] & 1 != 0,
                    row[1] & 2 != 0,
                    row[1] & 4 != 0,
                    code(2),
                    code(5)
                ),
                "U+{:04X}",
                c as u32
            );
            checked += 1;
        }
        assert_eq!(checked, 0x110000 - 0x800);
        assert_eq!(expected.next(), Some(&[][..]));
        assert!(expected.next().is_none());
        assert!(records.next().is_none() && tail.is_empty());
    }
}
