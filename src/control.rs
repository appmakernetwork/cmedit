//! Version 1 of CMeDit's open-file / show-stdin protocol. Payloads are
//! untrusted. The protocol does not accept editor gestures or shell commands.
use std::path::PathBuf;
pub const HEADER: usize = 6;
pub const MAX_TEXT: usize = 16 * 1024 * 1024;
pub const MAX_FRAME: usize = MAX_TEXT + 8192;
pub const MAX_NAME: usize = 4096;
pub const OK: u8 = 0x81;
pub const CLOSED: u8 = 0x82;
pub const ERROR: u8 = 0x83;
pub type Result<T> = std::result::Result<T, &'static str>;
#[derive(Debug, PartialEq, Eq)]
pub enum Content {
    Open(PathBuf, Option<usize>),
    Text(String, String),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub content: Content,
    pub wait: bool,
}

pub fn frame_len(header: &[u8]) -> Result<usize> {
    if header.len() < HEADER || header[0] != 0xc1 {
        return Err("Invalid control header");
    }
    let n = u32::from_be_bytes(header[2..6].try_into().unwrap()) as usize;
    if n > MAX_FRAME - HEADER {
        return Err("Control message too large");
    }
    Ok(n + HEADER)
}
fn frame(tag: u8, mut body: Vec<u8>) -> Vec<u8> {
    let n = (body.len() - HEADER) as u32;
    body[0] = 0xc1;
    body[1] = tag;
    body[2..6].copy_from_slice(&n.to_be_bytes());
    body
}
fn string(out: &mut Vec<u8>, s: &str, limit: usize) -> Result<()> {
    if s.len() > limit {
        return Err("Field too long");
    }
    out.extend_from_slice(&(s.len() as u32).to_be_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}
pub fn response(tag: u8, msg: &str) -> Vec<u8> {
    let mut buf = vec![0; HEADER];
    if tag == ERROR {
        let _ = string(
            &mut buf,
            if msg.len() > MAX_NAME {
                "Cannot open file"
            } else {
                msg
            },
            MAX_NAME,
        );
    }
    frame(tag, buf)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn word(&mut self) -> Result<usize> {
        let (n, rest) = self.0.split_at_checked(4).ok_or("Truncated number")?;
        self.0 = rest;
        Ok(u32::from_be_bytes(n.try_into().unwrap()) as usize)
    }
    fn text(&mut self, limit: usize) -> Result<String> {
        let n = self.word()?;
        if n > limit {
            return Err("Field too long");
        }
        let (s, rest) = self.0.split_at_checked(n).ok_or("Truncated text")?;
        self.0 = rest;
        Ok(std::str::from_utf8(s).map_err(|_| "Invalid UTF-8")?.into())
    }
    fn flag(&mut self) -> Result<bool> {
        let (&v, rest) = self.0.split_first().ok_or("Missing flag")?;
        self.0 = rest;
        match v {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("Invalid flag"),
        }
    }
    fn end(&self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("Trailing bytes")
        }
    }
}
pub fn check_response(data: &[u8], tag: u8) -> std::result::Result<(), String> {
    if frame_len(data)? != data.len() {
        return Err("Invalid response size".into());
    }
    let mut body = Reader(&data[HEADER..]);
    if data[1] == ERROR {
        let msg = body.text(MAX_NAME)?;
        body.end()?;
        return Err(msg.chars().filter(|c| !c.is_control()).collect());
    }
    if data[1] != tag {
        return Err("Unexpected response".into());
    }
    body.end()?;
    Ok(())
}
impl Request {
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut body = vec![0; HEADER];
        let tag = match &self.content {
            Content::Open(path, line) => {
                string(&mut body, path.to_str().ok_or("Non-UTF-8 path")?, MAX_NAME)?;
                body.push(u8::from(line.is_some()));
                body.extend_from_slice(
                    &(line.unwrap_or(0).min(i32::MAX as usize) as u32).to_be_bytes(),
                );
                1
            }
            Content::Text(title, s) => {
                string(&mut body, title, MAX_NAME)?;
                string(&mut body, s, MAX_TEXT)?;
                2
            }
        };
        body.push(u8::from(self.wait));
        Ok(frame(tag, body))
    }
    pub fn decode(data: &[u8]) -> Result<Self> {
        if frame_len(data)? != data.len() {
            return Err("Invalid length");
        }
        let mut body = Reader(&data[HEADER..]);
        let content = match data[1] {
            1 => {
                let path = body.text(MAX_NAME)?;
                let present = body.flag()?;
                let line = body.word()?;
                if !path.starts_with('/') || path.contains('\0') {
                    return Err("Expected an absolute file path");
                }
                if (!present && line != 0) || line > i32::MAX as usize {
                    return Err("Invalid line");
                }
                Content::Open(path.into(), present.then_some(line))
            }
            2 => Content::Text(body.text(MAX_NAME)?, body.text(MAX_TEXT)?),
            _ => return Err("Unknown control request"),
        };
        let wait = body.flag()?;
        body.end()?;
        Ok(Self { content, wait })
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Item {
    Stdin,
    File(String, Option<usize>),
}
pub fn client_args(args: impl Iterator<Item = String>) -> Option<(bool, Vec<Item>)> {
    let (mut wait, mut line, mut literal) = (false, None, false);
    let mut items = Vec::new();
    for a in args {
        if !literal {
            match a.as_str() {
                "--" => {
                    literal = true;
                    continue;
                }
                "--wait" | "-w" => {
                    wait = true;
                    continue;
                }
                "-" => {
                    items.push(Item::Stdin);
                    line = None;
                    continue;
                }
                _ if a.starts_with('-') => return None,
                _ => {}
            }
            if let Some(n) = a
                .strip_prefix('+')
                .and_then(|n| n.parse().ok())
                .filter(|n| *n > 0)
            {
                line = Some(n);
                continue;
            }
        }
        items.push(Item::File(a, line.take()))
    }
    (!items.is_empty()).then_some((wait, items))
}
pub fn line_suffix(s: &str) -> Option<(&str, usize, Option<usize>)> {
    fn split(s: &str) -> Option<(&str, usize)> {
        let (a, b) = s.rsplit_once(':')?;
        if a.is_empty() || b.len() > 9 || !b.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some((a, b.parse().ok().filter(|&n| n > 0)?))
    }
    let (a, n) = split(s)?;
    Some(match split(a) {
        Some((path, line)) => (path, line, Some(n)),
        None => (a, n, None),
    })
}

pub fn doc_title(name: &str, body: &str) -> String {
    let name = name.trim();
    let mut title = if name.is_empty() {
        "output".into()
    } else {
        name.chars()
            .take(60)
            .map(|c| {
                if c == '/' {
                    '∕'
                } else if c.is_control() || c == '\\' {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>()
    };
    let lower = title.to_ascii_lowercase();
    if [".txt", ".csv", ".tsv", ".diff"]
        .iter()
        .any(|s| lower.ends_with(s))
    {
        return title;
    }
    let lines: Vec<_> = body[..body.floor_char_boundary(65536)]
        .lines()
        .filter(|s| !s.trim().is_empty())
        .take(50)
        .collect();
    let consistent = |sep| {
        let mut rows = lines.iter().map(|s| {
            let mut inside = false;
            s.chars()
                .filter(|&c| {
                    if c == '"' {
                        inside = !inside
                    }
                    !inside && c == sep
                })
                .count()
        });
        lines.len() >= 2 && rows.next().is_some_and(|n| n > 0 && rows.all(|v| v == n))
    };
    title.push_str(if consistent('\t') {
        ".tsv"
    } else if consistent(',') {
        ".csv"
    } else if ["diff --git ", "--- ", "Index: "]
        .iter()
        .any(|s| body.starts_with(s))
    {
        ".diff"
    } else {
        ".txt"
    });
    title
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_limits_and_roundtrip() {
        for content in [
            Content::Open("/tmp/a".into(), None),
            Content::Open("/tmp/b".into(), Some(3)),
            Content::Text("λ".into(), "x\n界".into()),
        ] {
            let r = Request {
                content,
                wait: true,
            };
            let mut bytes = r.encode().unwrap();
            assert_eq!(Request::decode(&bytes).unwrap(), r);
            for i in 0..bytes.len() {
                assert!(Request::decode(&bytes[..i]).is_err())
            }
            *bytes.last_mut().unwrap() = 2;
            assert!(Request::decode(&bytes).is_err());
            bytes[2..6].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(frame_len(&bytes).is_err())
        }
        for path in ["", "../../foo", "/x\0y"] {
            let r = Request {
                content: Content::Open(path.into(), None),
                wait: false,
            };
            assert!(Request::decode(&r.encode().unwrap()).is_err())
        }
        assert_eq!(response(OK, ""), [0xc1, 0x81, 0, 0, 0, 0]);
        assert_eq!(
            check_response(&response(ERROR, "oops"), OK),
            Err("oops".into())
        )
    }
    #[test]
    fn client_arguments() {
        let parse = |s: &str| client_args(s.split_whitespace().map(str::to_owned));
        assert!(parse("--nested a").is_none() && parse("-w").is_none());
        assert_eq!(
            parse("--wait +12 a - -- -b"),
            Some((
                true,
                vec![
                    Item::File("a".into(), Some(12)),
                    Item::Stdin,
                    Item::File("-b".into(), None)
                ]
            ))
        );
        assert_eq!(line_suffix("a:1:2"), Some(("a", 1, Some(2))));
        assert_eq!(line_suffix("a:0"), None)
    }
}
