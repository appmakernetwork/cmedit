//! RTF projection. Group-local formatting is restored at '}', and hidden
//! destinations, embedded objects, pictures and binary payloads are skipped.
use super::{Emphasis, Section, TextBuilder};

#[derive(Clone, Copy)]
struct State {
    skip: bool,
    hidden: bool,
    uc: usize,
    emphasis: Emphasis,
}

pub fn ansi(b: u8) -> char {
    const CP: &str = "€�‚ƒ„…†‡ˆ‰Š‹Œ�Ž��‘’“”•–—˜™š›œ�žŸ";
    if (128..160).contains(&b) {
        CP.chars().nth((b - 128) as usize).unwrap_or('�')
    } else {
        b as char
    }
}

pub fn read(text: &str) -> Result<Section, &'static str> {
    if text.len() > 8 * 1024 * 1024 {
        return Err("RTF exceeds 8 MiB");
    }
    if !text.trim_start_matches('\u{feff}').starts_with("{\\rtf") {
        return Err("Not an RTF file");
    }
    let bytes = text.as_bytes();
    let mut out = TextBuilder::default();
    let mut state = State {
        skip: false,
        hidden: false,
        uc: 1,
        emphasis: Emphasis::default(),
    };
    let mut stack = Vec::new();
    let mut skip = 0;
    let mut i = 0;
    let mut high = None;
    while i < bytes.len() {
        let c = bytes[i];
        i += 1;
        let mut emit = None;
        match c {
            b'{' => {
                if stack.len() >= 256 {
                    return Err("RTF nesting limit");
                };
                stack.push(state);
                skip = 0;
                continue;
            }
            b'}' => {
                state = stack.pop().ok_or("Unmatched RTF group")?;
                skip = 0;
                continue;
            }
            b'\n' | b'\r' => continue,
            b'\\' => {
                let Some(&control) = bytes.get(i) else { break };
                i += 1;
                match control {
                    b'*' => {
                        state.skip = true;
                        continue;
                    }
                    b'{' | b'}' | b'\\' => emit = Some(control as char),
                    b'~' => emit = Some('\u{a0}'),
                    b'_' => emit = Some('‑'),
                    b'-' => emit = Some('\u{ad}'),
                    b'\'' => {
                        if let Some(hex) = bytes.get(i..i + 2) {
                            emit = std::str::from_utf8(hex)
                                .ok()
                                .and_then(|s| u8::from_str_radix(s, 16).ok())
                                .map(ansi);
                            i += 2;
                        }
                    }
                    _ if control.is_ascii_alphabetic() => {
                        let start = i - 1;
                        while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
                            i += 1
                        }
                        let word = &text[start..i];
                        let neg = bytes.get(i) == Some(&b'-');
                        if neg {
                            i += 1
                        }
                        let digits = i;
                        let mut value = 0i64;
                        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                            value = value
                                .saturating_mul(10)
                                .saturating_add((bytes[i] - b'0') as i64);
                            i += 1;
                        }
                        let flag = i == digits || value != 0;
                        let value = if neg { -value } else { value };
                        if bytes.get(i) == Some(&b' ') {
                            i += 1
                        }
                        if word == "bin" {
                            i = i.saturating_add(value.max(0) as usize).min(bytes.len());
                            continue;
                        }
                        if skip > 0 {
                            skip -= 1;
                            continue;
                        }
                        if state.skip {
                            continue;
                        }
                        match word {
                            "fonttbl" | "colortbl" | "stylesheet" | "generator" | "info"
                            | "filetbl" | "object" | "objdata" | "pict" | "nonshppict"
                            | "shppict" | "header" | "footer" | "headerl" | "headerr"
                            | "footerl" | "footerr" | "fldinst" | "listtable"
                            | "listoverridetable" | "xmlnstbl" | "themedata" | "datastore"
                            | "shp" | "annotation" | "footnote" | "revtbl" | "rsidtbl"
                            | "latentstyles" => state.skip = true,
                            "v" => state.hidden = flag,
                            "plain" => {
                                state.emphasis = Emphasis::default();
                                state.hidden = false
                            }
                            "b" => state.emphasis.bold = flag,
                            "i" => state.emphasis.italic = flag,
                            "ul" => state.emphasis.underline = flag,
                            "ulnone" => state.emphasis.underline = false,
                            "strike" => state.emphasis.strike = flag,
                            "uc" => state.uc = value.clamp(0, 32) as usize,
                            "u" => {
                                skip = state.uc;
                                let code = value as u16;
                                if !state.hidden {
                                    if (0xd800..=0xdbff).contains(&code) {
                                        if high.replace(code).is_some() {
                                            out.push('�', state.emphasis)
                                        }
                                        continue;
                                    }
                                    let scalar =
                                        if (0xdc00..=0xdfff).contains(&code) && high.is_some() {
                                            0x10000
                                                + ((high.take().unwrap() as u32 - 0xd800) << 10)
                                                + (code as u32 - 0xdc00)
                                        } else {
                                            code as u32
                                        };
                                    if high.take().is_some() {
                                        out.push('�', state.emphasis)
                                    }
                                    out.push(char::from_u32(scalar).unwrap_or('�'), state.emphasis);
                                }
                                continue;
                            }
                            "par" | "line" | "row" | "page" => emit = Some('\n'),
                            "tab" | "cell" => emit = Some('\t'),
                            "emdash" => emit = Some('—'),
                            "endash" => emit = Some('–'),
                            "bullet" => emit = Some('•'),
                            "lquote" => emit = Some('‘'),
                            "rquote" => emit = Some('’'),
                            "ldblquote" => emit = Some('“'),
                            "rdblquote" => emit = Some('”'),
                            "emspace" | "enspace" => emit = Some(' '),
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            _ if c < 128 => emit = Some(c as char),
            _ => {
                if let Some(ch) = text.get(i - 1..).and_then(|s| s.chars().next()) {
                    i += ch.len_utf8() - 1;
                    emit = Some(ch)
                }
            }
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if let Some(ch) = emit
            && !state.skip
            && !state.hidden
        {
            if high.take().is_some() {
                out.push('�', state.emphasis)
            }
            out.push(ch, state.emphasis)
        }
    }
    if high.is_some() {
        out.push('�', state.emphasis)
    }
    Ok(out.finish("RTF"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn destinations_styles_and_unicode() {
        let d=read(r"{\rtf1\ansi{\fonttbl secret;}{\*\generator hidden;}\b Heading\b0\par\v hide\v0 shown\par Caf\'e9 \u233?X \ldblquote q\rdblquote \emdash end\par}").unwrap();
        assert_eq!(d.body.text(), "Heading\nshown\nCafé éX “q”—end");
        assert!(d.spans[0].style.bold);
        assert_eq!(
            read(r"{\rtf1\uc2 [\u233??]\uc1\u-10179?\u-8704?}")
                .unwrap()
                .body
                .text(),
            "[é]😀"
        )
    }
}
