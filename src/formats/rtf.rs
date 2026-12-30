//! RTF projection. Group-local formatting is restored at '}', and hidden
//! destinations, embedded objects, pictures and binary payloads are skipped.
use super::{Emphasis, Section, TextBuilder};

pub fn ansi(b: u8) -> char {
    const CP: &str = "€�‚ƒ„…†‡ˆ‰Š‹Œ�Ž��‘’“”•–—˜™š›œ�žŸ";
    if (128..160).contains(&b) {
        CP.chars().nth((b - 128) as usize).unwrap_or('�')
    } else {
        b as char
    }
}

mod container;
mod layout;
pub(super) use container::{Content, Run};
pub(crate) use layout::{Formatting, Line};

pub(crate) const LIMIT: usize = 8 * 1024 * 1024;
type Color = [u8; 3];

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Align {
    #[default]
    Left,
    Center,
    Right,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Paragraph {
    pub align: Align,
    pub left: i16,
    pub first: i16,
    pub rule: bool,
    pub page_after: bool,
    pub space_after: bool,
    /// Explicit heading size in half-points (zero inherits the body size).
    pub half_points: u8,
}
impl Paragraph {
    pub(super) fn indent(&mut self, left: i32, first: i32) {
        let cells = |n: i32| n.clamp(-1_000_000, 1_000_000).div_euclid(120) as i16;
        self.left = cells(left);
        self.first = cells(first);
    }
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Destination {
    #[default]
    Text,
    Starred,
    Skip,
    Colors,
}

#[derive(Default, Clone, Copy)]
struct State {
    dest: Destination,
    hidden: bool,
    uc: usize,
    emphasis: Emphasis,
    heading: bool,
    color: Option<Color>,
    para: Paragraph,
}
impl State {
    fn style(self) -> Emphasis {
        Emphasis {
            bold: self.heading || self.emphasis.bold,
            ..self.emphasis
        }
    }
}
#[derive(Default)]
struct Colors {
    entries: Vec<Option<Color>>,
    pending: Option<Color>,
}
impl Colors {
    fn component(&mut self, word: &str, n: i64) {
        let index = match word {
            "red" => 0,
            "green" => 1,
            "blue" => 2,
            _ => return,
        };
        self.pending.get_or_insert([0; 3])[index] = n.clamp(0, 255) as u8;
    }
    fn finish(&mut self) {
        if self.entries.len() < 65536 {
            self.entries.push(self.pending.take());
        }
    }
}

#[derive(Default)]
struct Output {
    body: TextBuilder,
    formats: Vec<Paragraph>,
    paragraphs: usize,
    breaks: usize,
    start: usize,
    high: Option<(u16, State)>,
}
impl Output {
    fn push(&mut self, mut c: char, s: State) {
        if c == '\r' {
            c = '\n'
        }
        self.breaks += usize::from(c == '\n');
        self.body.tinted(c, s.style(), s.color)
    }
    fn flush_high(&mut self) {
        if let Some((_, state)) = self.high.take() {
            self.push('�', state)
        }
    }
    fn unicode(&mut self, value: i64, s: State) {
        let code = if value < 0 { value + 65536 } else { value };
        if (0xdc00..=0xdfff).contains(&code)
            && let Some((high, style)) = self.high.take()
        {
            let cp = 0x10000 + ((high as u32 - 0xd800) << 10) + (code as u32 - 0xdc00);
            self.push(char::from_u32(cp).unwrap_or('�'), style);
            return;
        }
        self.flush_high();
        if (0xd800..=0xdbff).contains(&code) {
            self.high = Some((code as u16, s));
        } else {
            self.push(
                u32::try_from(code)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or('�'),
                s,
            );
        }
    }
    fn paragraph(&mut self, p: Paragraph, rule: bool) {
        self.flush_high();
        self.paragraphs += 1;
        self.formats.push(p);
        // Only the first hard line of a paragraph has a first-line indent.
        self.formats.extend(std::iter::repeat_n(
            Paragraph { first: 0, ..p },
            self.breaks,
        ));
        self.breaks = 0;
        self.body.paragraph_end();
        if rule {
            self.formats.push(Paragraph {
                rule: true,
                ..Default::default()
            });
            self.body.paragraph_end();
        }
        self.start = self.body.count;
    }
}

enum Token<'a> {
    Group,
    End,
    Star,
    Text(char),
    Word(&'a str, Option<i64>),
    Other,
}
/// Consume one symbol or word, including its optional delimiter. Fallback
/// text after a Unicode word is counted in tokens, not bytes.
fn token<'a>(input: &mut &'a str) -> Option<Token<'a>> {
    let ch = input.chars().next()?;
    *input = &input[ch.len_utf8()..];
    match ch {
        '{' => return Some(Token::Group),
        '}' => return Some(Token::End),
        '\\' => {}
        c => return Some(Token::Text(c)),
    }
    let control = *input;
    let c = input.chars().next()?;
    *input = &input[c.len_utf8()..];
    if !c.is_ascii_alphabetic() {
        return Some(match c {
            '*' => Token::Star,
            '{' | '}' | '\\' => Token::Text(c),
            '~' => Token::Text('\u{a0}'),
            '_' => Token::Text('‑'),
            '\'' => {
                if let Some(value) = input
                    .get(..2)
                    .filter(|s| s.as_bytes().iter().all(u8::is_ascii_hexdigit))
                    .and_then(|s| u8::from_str_radix(s, 16).ok())
                {
                    *input = &input[2..];
                    Token::Text(ansi(value))
                } else {
                    Token::Other
                }
            }
            _ => Token::Other,
        });
    }
    let bytes = control.as_bytes();
    let mut i = bytes.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let word = &control[..i];
    let negative = bytes.get(i) == Some(&b'-') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit);
    i += usize::from(negative);
    let start = i;
    let mut n = 0i64;
    while let Some(d) = bytes.get(i).filter(|c| c.is_ascii_digit()) {
        // Keep the reference's bounded decimal fields, consuming all
        // digits. A binary byte count must cover its entire payload.
        if word == "bin" {
            n = n.saturating_mul(10).saturating_add((d - b'0') as i64);
        } else if i - start < 7 {
            n = (n * 10 + (d - b'0') as i64).min(1_000_000);
        }
        i += 1;
    }
    let value = (i > start).then_some(if negative { -n } else { n });
    i += usize::from(bytes.get(i) == Some(&b' '));
    *input = &control[i..];
    Some(Token::Word(word, value))
}

fn skipped(word: &str) -> bool {
    matches!(
        word,
        "fonttbl"
            | "filetbl"
            | "stylesheet"
            | "listtable"
            | "listoverridetable"
            | "revtbl"
            | "rsidtbl"
            | "generator"
            | "info"
            | "pict"
            | "object"
            | "objdata"
            | "objclass"
            | "objname"
            | "objalias"
            | "objsect"
            | "themedata"
            | "nonshppict"
            | "shppict"
            | "shp"
            | "colorschememapping"
            | "datastore"
            | "latentstyles"
            | "xmlnstbl"
            | "xmlopen"
            | "header"
            | "headerl"
            | "headerr"
            | "headerf"
            | "footer"
            | "footerl"
            | "footerr"
            | "footerf"
            | "footnote"
            | "ftnsep"
            | "ftnsepc"
            | "ftncn"
            | "aftnsep"
            | "aftnsepc"
            | "aftncn"
            | "annotation"
            | "atnid"
            | "atnauthor"
            | "atndate"
            | "atnref"
            | "atnparent"
            | "bkmkstart"
            | "bkmkend"
            | "fldinst"
            | "template"
            | "mmathPr"
            | "wgrffmtfilter"
    )
}

pub(crate) fn looks_like(data: &[u8]) -> bool {
    let bytes = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    bytes.trim_ascii_start().starts_with(b"{\\rtf")
}
pub fn read(text: &str) -> Result<Section, &'static str> {
    if text.len() > LIMIT {
        return Err("RTF exceeds 8 MiB");
    }
    if !looks_like(text.as_bytes()) {
        return Err("Not an RTF file");
    }
    let mut input = text.trim_start_matches('\u{feff}').trim_ascii_start();
    let mut state = State {
        uc: 1,
        ..State::default()
    };
    let mut out = Output::default();
    let mut colors = Colors::default();
    let mut stack = Vec::new();
    let mut skip = 0usize;
    while !input.is_empty() {
        if input.starts_with(['\r', '\n']) {
            input = &input[1..];
            continue;
        }
        // Only literal text has no per-token side effects. Leave fallback
        // characters, starred destinations and color tables to the tokenizer.
        if skip == 0 && matches!(state.dest, Destination::Text | Destination::Skip) {
            let n = input
                .bytes()
                .position(|b| matches!(b, b'\\' | b'{' | b'}' | b'\r' | b'\n'))
                .unwrap_or(input.len());
            if n != 0 {
                if state.dest == Destination::Text && !state.hidden {
                    out.flush_high();
                    out.body.run(&input[..n], state.style(), state.color);
                }
                input = &input[n..];
                continue;
            }
        }
        let Some(t) = token(&mut input) else { break };
        match t {
            Token::Group => {
                if stack.len() >= 256 {
                    return Err("RTF nesting limit");
                }
                stack.push(state);
                skip = 0;
                continue;
            }
            Token::End => {
                let outer = stack.pop().ok_or("Unmatched RTF group")?;
                if stack.is_empty() && (out.body.count > out.start || out.high.is_some()) {
                    out.paragraph(state.para, false);
                }
                state = outer;
                skip = 0;
                continue;
            }
            Token::Word("bin", Some(n)) => {
                let len = usize::try_from(n.max(0))
                    .unwrap_or(usize::MAX)
                    .min(input.len());
                input = &input[input.ceil_char_boundary(len)..];
                skip = skip.saturating_sub(1);
                continue;
            }
            _ if skip > 0 => {
                skip -= 1;
                continue;
            }
            _ => {}
        }
        if state.dest == Destination::Colors {
            match t {
                Token::Text(';') => colors.finish(),
                Token::Word(word, value) => colors.component(word, value.unwrap_or(0)),
                _ => {}
            }
            continue;
        }
        if state.dest == Destination::Starred {
            state.dest = if matches!(t, Token::Word("pntext" | "listtext", _)) {
                Destination::Text
            } else {
                Destination::Skip
            };
            continue;
        }
        if state.dest == Destination::Skip {
            continue;
        }
        let c = match t {
            Token::Star => {
                state.dest = Destination::Starred;
                continue;
            }
            Token::Text(c) => c,
            Token::Word(word, value) => {
                let flag = value != Some(0);
                let n = value.unwrap_or(0);
                let cols = || n.clamp(-1_000_000, 1_000_000).div_euclid(120) as i16;
                match word {
                    "colortbl" => {
                        state.dest = Destination::Colors;
                        colors.pending = None;
                    }
                    "v" => state.hidden = flag,
                    "plain" => {
                        state.color = None;
                        state.emphasis = Emphasis::default();
                        state.heading = false;
                    }
                    "b" => state.emphasis.bold = flag,
                    "i" => state.emphasis.italic = flag,
                    "ulnone" => state.emphasis.underline = false,
                    w if w.starts_with("ul") => state.emphasis.underline = flag,
                    "strike" | "striked" => state.emphasis.strike = flag,
                    "fs" => state.heading = n >= 28,
                    "cf" => {
                        state.color = usize::try_from(n)
                            .ok()
                            .and_then(|i| colors.entries.get(i))
                            .copied()
                            .flatten()
                    }
                    "pard" => state.para = Paragraph::default(),
                    "li" => state.para.left = cols(),
                    "fi" => state.para.first = cols(),
                    "ql" | "qj" => state.para.align = Align::Left,
                    "qc" => state.para.align = Align::Center,
                    "qr" => state.para.align = Align::Right,
                    "uc" => state.uc = value.unwrap_or(1).clamp(0, 32) as usize,
                    "u" if value.is_some() => {
                        skip = state.uc;
                        if !state.hidden {
                            out.unicode(n, state);
                        }
                    }
                    "par" | "row" | "nestrow" | "page" | "sect" => {
                        out.paragraph(state.para, matches!(word, "page" | "sect"));
                    }
                    word if skipped(word) => state.dest = Destination::Skip,
                    _ => {
                        let ch = match word {
                            "line" => '\n',
                            "tab" | "cell" | "nestcell" => '\t',
                            "emdash" => '—',
                            "endash" => '–',
                            "bullet" => '•',
                            "lquote" => '‘',
                            "rquote" => '’',
                            "ldblquote" => '“',
                            "rdblquote" => '”',
                            "emspace" | "enspace" | "qmspace" => ' ',
                            _ => continue,
                        };
                        if !state.hidden {
                            out.flush_high();
                            out.push(ch, state)
                        }
                    }
                }
                continue;
            }
            _ => continue,
        };
        if !state.hidden {
            out.flush_high();
            out.push(c, state);
        }
    }
    out.flush_high();
    if out.body.count > out.start {
        out.paragraph(state.para, false);
    }
    let mut part = out.body.finish("RTF");
    part.formatted = Some(Box::new(Formatting::new(out.formats, out.paragraphs)));
    Ok(part)
}

#[cfg(test)]
mod tests;
