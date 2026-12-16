//! Standard encoding vectors and Adobe Glyph List subset from Cmedit.FontCore.
//! See assets/NOTICE for redistribution conditions.
use std::{collections::HashMap, sync::OnceLock};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    MacGlyphs,
    CffStrings,
    Standard,
    Expert,
    MacRoman,
    WinAnsi,
    Symbol,
    Dingbats,
}
pub fn name(encoding: Encoding, index: usize) -> Option<&'static str> {
    static NAMES: OnceLock<Vec<Vec<&str>>> = OnceLock::new();
    let rows = NAMES.get_or_init(|| {
        include_str!("../../../assets/font-encoding.txt")
            .lines()
            .map(|s| s.split_ascii_whitespace().collect())
            .collect()
    });
    rows[encoding as usize]
        .get(index)
        .copied()
        .filter(|s| *s != "-")
}
struct Glyphs {
    codes: HashMap<&'static str, char>,
    names: HashMap<char, Vec<&'static str>>,
}
fn tables() -> &'static Glyphs {
    static AGL: OnceLock<Glyphs> = OnceLock::new();
    AGL.get_or_init(|| {
        let mut codes = HashMap::new();
        let mut names = HashMap::new();
        for s in include_str!("../../../assets/glyph-names.txt").lines() {
            let mut words = s.split_ascii_whitespace();
            let c = char::from_u32(words.next().unwrap().parse().unwrap()).unwrap();
            let values: Vec<_> = words.collect();
            for &k in &values {
                codes.insert(k, c);
            }
            names.insert(c, values);
        }
        Glyphs { codes, names }
    })
}
pub fn unicode(name: &str) -> Option<char> {
    let key = name.split('.').next()?;
    if key.len() == 1 {
        return key.chars().next();
    }
    if let Some(c) = tables().codes.get(key) {
        return Some(*c);
    }
    let n = key.strip_prefix("uni").or_else(|| key.strip_prefix('u'))?;
    if !(4..=6).contains(&n.len()) {
        return None;
    }
    char::from_u32(u32::from_str_radix(n, 16).ok()?)
}
pub fn aliases(c: char) -> impl Iterator<Item = std::borrow::Cow<'static, str>> {
    use std::borrow::Cow;
    tables()
        .names
        .get(&c)
        .into_iter()
        .flatten()
        .copied()
        .map(Cow::Borrowed)
        .chain(std::iter::once_with(move || {
            Cow::Owned(if c as u32 <= 0xffff {
                format!("uni{:04X}", c as u32)
            } else {
                format!("u{:X}", c as u32)
            })
        }))
}
pub fn mac(byte: u8) -> char {
    if byte < 128 {
        byte as char
    } else {
        MAC.chars().nth(byte as usize - 128).unwrap_or('�')
    }
}
pub(super) fn mac_code(c: char) -> Option<usize> {
    if c.is_ascii() {
        Some(c as usize)
    } else {
        MAC.chars().position(|u| u == c).map(|i| i + 128)
    }
}

const MAC: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
