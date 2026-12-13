//! Character classes shared by word navigation, literal and regex matches.
//! Every case mapping addresses one original scalar. Unicode's derived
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
        let mut checked = 0;
        for c in (0..=0x10ffff).filter_map(char::from_u32) {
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
        assert!(records.next().is_none() && tail.is_empty());
    }
}
