//! Word paragraph break opportunities. Keep only class and base information
//! since the last opportunity. Every legal break starts a fresh suffix.
use super::{Atom, Break, Unit};
use crate::formats::docx::node::Element;
use std::{collections::HashSet, sync::Arc};

const NO_START: &str = "!%),.:;?]}¢°’”‰′″℃、。々〉》」』】〕ぁぃぅぇぉっゃゅょゎ゛゜ゝゞァィゥェォッャュョヮヵヶ・ーヽヾ！％），．：；？］｝";
const NO_END: &str = "$([{£¥‘“〈《「『【〔＄（［｛￡￥";
#[derive(Clone, PartialEq)]
pub(crate) struct Rules {
    before: Option<HashSet<char>>,
    after: Option<HashSet<char>>,
}
impl Rules {
    pub(crate) fn read(settings: Option<&Element<'_>>) -> Option<Arc<Self>> {
        let e = settings?;
        let disabled = e
            .child("compat")
            .and_then(|c| c.flag("doNotUseEastAsianBreakRules"))
            .unwrap_or(false);
        let set = |key| {
            if disabled {
                return Some(HashSet::new());
            }
            let s = e.get(key);
            (!s.is_empty()).then(|| s.chars().take(4096).collect())
        };
        let before = set("noLineBreaksBefore");
        let after = set("noLineBreaksAfter");
        (before.is_some() || after.is_some()).then(|| Arc::new(Self { before, after }))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Hard,
    Cr,
    Lf,
    Space,
    Zero,
    Glue,
    Object,
    Hyphen,
    Slash,
    Dash,
    After,
    Open,
    Close,
    Punct,
    Quote,
    Ellipsis,
    Prefix,
    Postfix,
    Number,
    Mark,
    Ideo,
    Other,
}
use Class::*;
pub(in crate::formats::docx) fn east_asian(c: char) -> bool {
    matches!(c as u32,0x1100..=0x11ff|0x2e80..=0x2fdf|0x2ff0..=0x4dbf|0x4e00..=0xa4cf|0xa960..=0xa97f|0xac00..=0xd7ff|0xf900..=0xfaff|0xfe10..=0xfe1f|0xfe30..=0xfe6f|0xff00..=0xffef|0x20000..=0x3ffff)
}
pub(in crate::formats::docx) fn extends(c: char) -> bool {
    crate::width::combining(c) || matches!(c as u32,0x200d|0xfe00..=0xfe0f|0xe0100..=0xe01ef)
}
fn classify(c: char) -> Class {
    match c {
        '\n' => Lf,
        '\r' => Cr,
        '\u{2028}' | '\u{2029}' | '\x0b' | '\x0c' | '\u{85}' => Hard,
        ' ' => Space,
        '\u{200b}' => Zero,
        '\u{a0}' | '\u{2011}' | '\u{202f}' | '\u{2060}' | '\u{feff}' => Glue,
        '\u{fffc}' => Object,
        '-' => Hyphen,
        '/' => Slash,
        '—' => Dash,
        '\u{ad}'
        | '‐'
        | '–'
        | '\t'
        | '|'
        | '‧'
        | '\u{1680}'
        | '\u{205f}'
        | '\u{3000}'
        | '\u{2000}'..='\u{200a}' => After,
        '(' | '[' | '{' | '¡' | '¿' => Open,
        ')' | ']' | '}' => Close,
        '!' | '?' | ',' | '.' | ':' | ';' => Punct,
        '"' | '\'' | '«' | '»' | '‘'..='‟' | '‹' | '›' => Quote,
        '․' | '‥' | '…' | '︙' => Ellipsis,
        '$' | '+' | '#' | '\\' | '£' | '¥' | '±' | '€' | '₩' | '₹' | '₽' | '№' | '−' => {
            Prefix
        }
        '%' | '¢' | '°' | '‰' | '‱' | '′' | '″' | '℃' | '℉' => Postfix,
        '0'..='9' => Number,
        _ if c.is_ascii() => Other,
        _ if c.is_numeric() && !east_asian(c) => Number,
        _ if extends(c) => Mark,
        _ if east_asian(c) => Ideo,
        _ => Other,
    }
}
fn allowed(
    base: Class,
    prev: char,
    spaces: bool,
    c: char,
    b: Class,
    rules: Option<&Rules>,
) -> bool {
    if matches!(b, Hard | Cr | Lf | Mark | Space | Zero | Glue) || base == Glue && !spaces {
        return false;
    }
    if base == Zero {
        return true;
    }
    if base == Open
        || base == Quote && b == Open
        || base == Dash && b == Dash
        || matches!(b, Close | Punct | Slash)
    {
        return false;
    }
    let no_start = || {
        rules
            .and_then(|r| r.before.as_ref())
            .map_or_else(|| NO_START.contains(c), |set| set.contains(&c))
    };
    if spaces {
        return base != Close || !no_start();
    }
    if base == Quote || b == Quote {
        return false;
    }
    // The only positive pairs are objects, break-after characters, em
    // dashes and ideographs. Avoid set lookups for ordinary word text.
    if !matches!(base, Object | Hyphen | After | Slash | Dash | Ideo)
        && !matches!(b, Object | Dash | Ideo)
    {
        return false;
    }
    if no_start()
        || rules
            .and_then(|r| r.after.as_ref())
            .map_or_else(|| NO_END.contains(prev), |set| set.contains(&prev))
    {
        return false;
    }
    if base == Object || b == Object {
        return true;
    }
    !(matches!(b, After | Hyphen | Ellipsis)
        || b == Number && matches!(base, Hyphen | Slash)
        || base == Prefix && b == Ideo
        || base == Ideo && b == Postfix)
}
fn code(unit: Unit<'_>) -> char {
    match unit {
        Unit::Char(c) => c,
        Unit::Tab(_) => '\t',
        Unit::Break(_) => '\u{2028}',
        Unit::Object(_) | Unit::Field(_) => '\u{fffc}',
        Unit::Note(_) => '\u{2060}',
    }
}
pub(super) fn mark(atoms: &mut [Atom<'_>], rules: Option<&Rules>) {
    let (mut base, mut prev, mut spaces) = (Other, '\0', false);
    let mut reset = true;
    for i in 0..atoms.len() {
        let c = code(atoms[i].kind);
        let b = classify(c);
        if !reset && allowed(base, prev, spaces, c, b, rules) {
            atoms[i - 1].allowed = true;
            reset = true;
        }
        if reset || !matches!(b, Mark | Space) {
            base = if b == Mark { Other } else { b };
            prev = c;
            spaces = b == Space;
        } else if b == Space {
            spaces = true;
        }
        reset = matches!(b, Hard | Lf)
            || b == Cr && atoms.get(i + 1).is_none_or(|a| code(a.kind) != '\n');
        if reset && matches!(atoms[i].kind, Unit::Char(_)) {
            atoms[i].kind = Unit::Break(Break::Line);
            atoms[i].width = 0;
        }
    }
}
