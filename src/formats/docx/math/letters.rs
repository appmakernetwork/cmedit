//! Mathematical letter variants and the letterlike symbols that occupy
//! holes in the supplementary-plane alphabets.
pub(super) fn styled(c: char, script: &str, bold: bool, italic: bool) -> Option<char> {
    let (latin, digits, holes) = match script {
        "double-struck" => (0x1d538, 0x1d7d8, "CℂHℍNℕPℙQℚRℝZℤ"),
        "script" if bold => (0x1d4d0, 0, ""),
        "script" => (0x1d49c, 0, "BℬEℰFℱHℋIℐLℒMℳRℛeℯgℊoℴ"),
        "fraktur" if bold => (0x1d56c, 0, ""),
        "fraktur" => (0x1d504, 0, "CℭHℌIℑRℜZℨ"),
        "monospace" => (0x1d670, 0x1d7f6, ""),
        "sans-serif" => {
            let letter = match (bold, italic) {
                (true, true) => 0x1d63c,
                (true, false) => 0x1d5d4,
                (false, true) => 0x1d608,
                _ => 0x1d5a0,
            };
            (letter, if bold { 0x1d7ec } else { 0x1d7e2 }, "")
        }
        _ => return super::alphabet(c, bold, italic),
    };
    let mut pairs = holes.chars();
    while let (Some(key), Some(value)) = (pairs.next(), pairs.next()) {
        if c == key {
            return Some(value);
        }
    }
    char::from_u32(match c {
        'A'..='Z' => latin + c as u32 - 65,
        'a'..='z' => latin + 26 + c as u32 - 97,
        '0'..='9' if digits != 0 => digits + c as u32 - 48,
        _ => return None,
    })
}
