//! Bounded Kitty file-transfer messages. Data and file names never enter
//! the escape stream unencoded, and only a negotiated peer can start a job.
use std::{fmt::Write, path::PathBuf};
pub const MAX_PAYLOAD: usize = 65536;
pub const MAX_ENTRIES: usize = 10_000;
pub const MAX_NAMES: usize = 8 * 1024 * 1024;
pub const MAX_DROP: usize = 100;
pub(crate) const MAX_UPLOAD_PATHS: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Task {
    Download(Vec<PathBuf>, String),
    Upload(Vec<String>, PathBuf),
}
#[derive(Default)]
pub struct Ui {
    pub active: Option<bool>, // true if uploading into this workspace
    pub destination: String,
    pub stopping: bool,
}
pub fn supported(version: &str) -> bool {
    let Some(v) = version
        .get(..6)
        .filter(|s| s.eq_ignore_ascii_case("kitty("))
        .and_then(|_| version.get(6..))
    else {
        return false;
    };
    let Some((major, other)) = v.split_once('.') else {
        return false;
    };
    let minor = other
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or("");
    let number = |s: &str| {
        if s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()) {
            s.parse::<usize>().ok()
        } else {
            None
        }
    };
    matches!((number(major),number(minor)),(Some(a),Some(b)) if a>0||b>=30)
}
fn safe(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_:./@-".contains(c)
}
use crate::encoding::decode64;
fn text(s: &str) -> Option<String> {
    let bytes = decode64(s)?;
    if bytes.len() > 8192 {
        return None;
    }
    String::from_utf8(bytes).ok()
}
fn field(out: &mut String, key: &str, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    let _ = write!(out, ";{key}=");
    crate::encoding::base64(data, out);
    while out.ends_with('=') {
        out.pop();
    }
}
#[derive(Debug, PartialEq, Eq, Default, Clone, Copy)]
pub enum Kind {
    #[default]
    Regular,
    Directory,
    Symlink,
    Link,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub action: &'static str,
    pub kind: Kind,
    pub zipped: bool,
    pub rsync: bool,
    pub id: String,
    pub file: String,
    pub parent: String,
    pub size: Option<u64>,
    pub mode: Option<u64>,
    pub modified: Option<u64>,
    pub name: String,
    pub status: String,
    pub data: Vec<u8>,
}
impl Message {
    pub fn new(action: &'static str, id: &str) -> Self {
        Self {
            action,
            id: id.into(),
            ..Default::default()
        }
    }
    pub fn wire(&self) -> String {
        let mut out = String::with_capacity(80 + self.data.len() * 4 / 3);
        let _ = write!(out, "\x1b]5113;ac={}", self.action);
        if self.zipped {
            out.push_str(";zip=zlib")
        }
        match self.kind {
            Kind::Directory => out.push_str(";ft=directory"),
            Kind::Symlink => out.push_str(";ft=symlink"),
            Kind::Link => out.push_str(";ft=link"),
            _ => {}
        }
        if self.rsync {
            out.push_str(";tt=rsync")
        }
        for (key, s) in [("id", &self.id), ("fid", &self.file)] {
            if !s.is_empty() {
                let _ = write!(out, ";{key}=");
                out.extend(s.chars().filter(|&c| safe(c)))
            }
        }
        for (key, value) in [
            ("mod", self.modified),
            ("prm", self.mode),
            ("sz", self.size),
        ] {
            if let Some(n) = value {
                let _ = write!(out, ";{key}={n}");
            }
        }
        field(&mut out, "n", self.name.as_bytes());
        field(&mut out, "st", self.status.as_bytes());
        if !self.parent.is_empty() {
            out.push_str(";pr=");
            out.extend(self.parent.chars().filter(|&c| safe(c)))
        }
        field(&mut out, "d", &self.data);
        out.push_str("\x1b\\");
        out
    }
    pub fn parse(payload: &str) -> Option<Self> {
        if payload.len() > MAX_PAYLOAD {
            return None;
        }
        fn num(s: &str) -> Option<Option<u64>> {
            if s == "-1" {
                return Some(None);
            }
            if s.len() > 19 || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(Some(s.parse::<i64>().ok()? as u64))
        }
        let mut m = Self::default();
        for kv in payload.split(';') {
            let Some((k, v)) = kv.split_once('=') else {
                continue;
            };
            match k {
                "ac" => {
                    m.action = match v {
                        "send" => "send",
                        "receive" => "receive",
                        "file" => "file",
                        "status" => "status",
                        "cancel" => "cancel",
                        "data" => "data",
                        "end_data" => "end_data",
                        "finish" => "finish",
                        _ => return None,
                    }
                }
                "zip" => {
                    m.zipped = match v {
                        "zlib" => true,
                        "none" => false,
                        _ => return None,
                    }
                }
                "ft" => {
                    m.kind = match v {
                        "regular" => Kind::Regular,
                        "directory" => Kind::Directory,
                        "symlink" => Kind::Symlink,
                        "link" => Kind::Link,
                        _ => return None,
                    }
                }
                "tt" => {
                    m.rsync = match v {
                        "rsync" => true,
                        "simple" => false,
                        _ => return None,
                    }
                }
                "id" | "fid" | "pr" => {
                    if v.len() > 256 || !v.chars().all(safe) {
                        return None;
                    }
                    match k {
                        "id" => m.id = v.into(),
                        "fid" => m.file = v.into(),
                        _ => m.parent = v.into(),
                    }
                }
                "n" => m.name = text(v)?,
                "st" => m.status = text(v)?,
                "d" => m.data = decode64(v)?,
                "mod" => m.modified = num(v)?,
                "prm" => m.mode = num(v)?,
                "sz" => m.size = num(v)?,
                "q" => {
                    num(v)?;
                }
                _ => {}
            }
        }
        (!m.action.is_empty()).then_some(m)
    }
    pub fn code(&self) -> &str {
        let code = self.status.split(':').next().unwrap_or_default();
        if code.len() <= 16
            && code
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
        {
            code
        } else {
            ""
        }
    }
}
pub fn safe_name(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && name.len() <= 255
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}
pub fn base(name: &str) -> Option<&str> {
    let leaf = name.trim_end_matches('/').rsplit('/').next()?;
    safe_name(leaf).then_some(leaf)
}
pub fn destination(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() || s.contains(char::is_control) || s.len() > 4096 {
        return None;
    }
    if s == "/" {
        return Some("/".into());
    }
    let s = s.trim_end_matches('/');
    Some(if s == "~" || s.starts_with("~/") || s.starts_with('/') {
        s.into()
    } else {
        format!("~/{s}")
    })
}
pub fn join(parent: &str, name: &str) -> String {
    format!("{}/{name}", parent.trim_end_matches('/'))
}
fn uri(s: &str) -> Option<String> {
    let Some(file) = s.strip_prefix("file://") else {
        return Some(s.into());
    };
    let mut bytes = &file.as_bytes()[file.find('/')?..];
    let mut data = Vec::new();
    while let Some((&b, tail)) = bytes.split_first() {
        bytes = tail;
        if b == b'%'
            && let [a, b, ..] = bytes
            && a.is_ascii_hexdigit()
            && b.is_ascii_hexdigit()
        {
            data.push(u8::from_str_radix(std::str::from_utf8(&bytes[..2]).ok()?, 16).ok()?);
            bytes = &bytes[2..]
        } else {
            data.push(b)
        }
    }
    String::from_utf8(data)
        .ok()
        .filter(|s| !s.contains(char::is_control))
}
pub fn paths(s: &str) -> Option<Vec<String>> {
    if s.len() > 65536 {
        return None;
    }
    let mut out = vec![];
    let mut buf = String::new();
    let mut quote = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' && quote != Some('\'') {
            buf.push(chars.next()?)
        } else if quote == Some(c) {
            quote = None
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if quote.is_none() && c.is_whitespace() {
            if !buf.is_empty() {
                if out.len() >= MAX_UPLOAD_PATHS {
                    return None;
                }
                out.push(uri(&buf)?);
                buf.clear()
            }
        } else if c.is_control() {
            return None;
        } else {
            buf.push(c)
        }
    }
    if !buf.is_empty() {
        out.push(uri(&buf)?)
    }
    if quote.is_some() || out.is_empty() || out.len() > MAX_UPLOAD_PATHS {
        return None;
    }
    Some(out)
}
pub fn dropped(s: &str) -> Option<Vec<String>> {
    if s.len() > 65536 {
        return None;
    }
    let linewise = s
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(MAX_DROP + 1)
        .map(uri)
        .collect::<Option<Vec<_>>>()?;
    let valid = |v: &[String]| {
        !v.is_empty()
            && v.len() <= MAX_DROP
            && v.iter()
                .all(|s| s.starts_with('/') && s != "/" && !s.contains(char::is_control))
    };
    if linewise.len() > 1 && valid(&linewise) {
        return Some(linewise);
    }
    paths(s)
        .filter(|s| valid(s))
        .or_else(|| valid(&linewise).then_some(linewise))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_round_trip() {
        let mut cmd = Message::new("file", "s1");
        cmd.name = "~/雪 x;=".into();
        cmd.file = "hello".into();
        cmd.size = Some(4512);
        cmd.modified = Some(788);
        cmd.zipped = true;
        cmd.status = "STATUS".into();
        cmd.parent = "p".into();
        cmd.mode = Some(0o700);
        for i in 0..9 {
            cmd.data = (0..i).collect();
            let s = cmd.wire();
            assert_eq!(Message::parse(&s[7..s.len() - 2]).unwrap(), cmd)
        }
        for s in [
            "",
            "ac=bad",
            "ac=data;d=+",
            "ac=data;d=***",
            "ac=status;sz=99999999999999999999",
            "ac=file;n=/w",
            "ac=file;id=x\u{1b}",
        ] {
            assert!(Message::parse(s).is_none())
        }
    }
    #[test]
    fn transfer_codes_and_drop_limits_keep_manual_uploads_separate() {
        for (status, code) in [
            ("OK", "OK"),
            ("E_42: cannot read", "E_42"),
            ("too many: words", ""),
            ("A1234567890123456", ""),
            ("STATUS_UNKNOWN", "STATUS_UNKNOWN"),
        ] {
            let mut message = Message::new("status", "a");
            message.status = status.to_owned();
            assert_eq!(message.code(), code);
            assert_eq!(message.status, status);
        }
        for entry in ["/file\n", "'/a b' "] {
            assert_eq!(dropped(&entry.repeat(100)).unwrap().len(), 100);
            assert!(dropped(&entry.repeat(101)).is_none());
            assert_eq!(paths(&entry.repeat(256)).unwrap().len(), 256);
            assert!(paths(&entry.repeat(257)).is_none());
        }
    }

    #[test]
    fn strict_gating_and_drop_names() {
        assert!(supported("kitty(0.30.0)"));
        for v in [
            "kitty",
            "0.35.2",
            "kitty(0.29.2)",
            "tmux 3.4",
            "WezTerm kitty(1.0)",
        ] {
            assert!(!supported(v))
        }
        for s in [".", "..", "../go", "a\\b", "a/b", "a\0b", ""] {
            assert!(!safe_name(s))
        }
        assert_eq!(
            dropped("'/Users/me/a b' file:///Users/me/%e9%9b%aa").unwrap(),
            ["/Users/me/a b", "/Users/me/雪"]
        );
        assert_eq!(dropped("relative/a"), None)
    }
}
