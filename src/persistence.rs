//! Portable CMeDit v1 journal and v2 session formats. Recovery is deliberately
//! separate from saving a document. Never trust a path from an invalid header.
use crate::{
    buffer::{Buffer, Pos},
    document::{Document, Eol, Format},
};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn picos(t: SystemTime) -> i128 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128 * 1000,
        Err(e) => -(e.duration().as_nanos() as i128) * 1000,
    }
}
pub(crate) fn disk_time(picos: i128) -> Option<SystemTime> {
    let nanos = (picos / 1000).unsigned_abs();
    let d = std::time::Duration::new(
        (nanos / 1_000_000_000).try_into().ok()?,
        (nanos % 1_000_000_000) as u32,
    );
    if picos < 0 {
        UNIX_EPOCH.checked_sub(d)
    } else {
        UNIX_EPOCH.checked_add(d)
    }
}

pub fn path_key(path: &Path) -> String {
    let hash = path
        .to_string_lossy()
        .chars()
        .fold(14695981039346656037u64, |h, c| {
            (h ^ (c as u64)).wrapping_mul(1099511628211)
        });
    let basename: String = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(40)
        .map(|c| {
            if c.is_ascii_alphanumeric() || ".-_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "{hash:016x}-{}",
        if basename.is_empty() {
            "file"
        } else {
            &basename
        }
    )
}

pub fn journal_name(path: Option<&Path>, id: u64) -> String {
    match path {
        Some(p) => format!("{}.cmj", path_key(p)),
        None => format!("untitled-{id}.cmj"),
    }
}

pub fn quote(text: &str) -> String {
    let mut result = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => result.push_str("\\\\"),
            '"' => result.push_str("\\\""),
            '\n' => result.push_str("\\n"),
            '\t' => result.push_str("\\t"),
            '\r' => result.push_str("\\r"),
            c if c.is_control() || !c.is_ascii() => {
                let _ = write!(result, "\\{}\\&", c as u32);
            }
            _ => result.push(c),
        }
    }
    result.push('"');
    result
}

pub fn unquote(s: &str) -> Option<String> {
    let mut s = s.strip_prefix('"')?.strip_suffix('"')?.chars().peekable();
    let mut out = String::new();
    while let Some(c) = s.next() {
        if c == '\\' {
            match s.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '&' => {}
                c if c.is_ascii_digit() => {
                    let mut n = c.to_digit(10)?;
                    while let Some(c) = s.next_if(char::is_ascii_digit) {
                        n = n.checked_mul(10)?.checked_add(c.to_digit(10)?)?
                    }
                    out.push(char::from_u32(n)?)
                }
                _ => return None,
            }
        } else if c == '"' || c.is_control() {
            return None;
        } else {
            out.push(c)
        }
    }
    Some(out)
}

#[derive(Debug, Clone)]
pub struct Journal {
    pub path: Option<PathBuf>,
    pub mtime: Option<i128>,
    pub format: Format,
    pub readonly: bool,
    pub cursor: Pos,
    pub buffer: Buffer,
}

impl Journal {
    pub fn capture(d: &Document) -> Self {
        let source = d.source_document();
        Self {
            path: d.path.clone(),
            mtime: d.stamp.map(|s| picos(s.modified)),
            format: source.format,
            readonly: source.readonly,
            cursor: source.cursor,
            buffer: source.buffer.clone(),
        }
    }
    pub fn header(&self) -> String {
        let mut out = String::from("cmedit-journal 1\n");
        if let Some(p) = self.path.as_ref().and_then(|p| p.to_str()) {
            let _ = writeln!(out, "path: {}", quote(p));
        }
        if let Some(t) = self.mtime {
            let _ = writeln!(out, "mtime: {t}");
        }
        let yes = |b| if b { "yes" } else { "no" };
        let _ = writeln!(
            out,
            "eol: {}\nbom: {}\nfinal-newline: {}\nread-only: {}\ncursor: {}:{}\n--",
            self.format.eol.name().to_ascii_lowercase(),
            if self.format.bom { "utf8" } else { "none" },
            yes(self.format.final_newline),
            yes(self.readonly),
            self.cursor.line,
            self.cursor.col
        );
        out
    }
    pub fn parse(text: &str) -> Option<Self> {
        let (head, body) = text.split_once("\n--\n")?;
        if head.len() > 65536 || text.contains('\0') {
            return None;
        }
        let mut lines = head.lines();
        if lines.next()? != "cmedit-journal 1" {
            return None;
        }
        // v1 writers may omit individual optional fields. Require the
        // magic, separator and a valid value for every field supplied.
        let (mut path, mut mtime) = (None, None);
        let (mut eol, mut bom, mut final_newline, mut readonly, mut cursor) =
            (Eol::Lf, false, true, false, Pos::default());
        let boolean = |s: &str| match s {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        };
        for line in lines {
            let (key, value) = line.split_once(": ")?;
            match key {
                "path" => {
                    let p = PathBuf::from(unquote(value)?);
                    if !p.is_absolute() || p.as_os_str().as_encoded_bytes().contains(&0) {
                        return None;
                    }
                    path = Some(p);
                }
                "mtime" => {
                    let n = value.parse().ok()?;
                    disk_time(n)?;
                    mtime = Some(n)
                }
                "eol" => {
                    eol = match value {
                        "lf" => Eol::Lf,
                        "crlf" => Eol::CrLf,
                        "cr" => Eol::Cr,
                        _ => return None,
                    }
                }
                "bom" => {
                    bom = match value {
                        "utf8" => true,
                        "none" => false,
                        _ => return None,
                    }
                }
                "final-newline" => final_newline = boolean(value)?,
                "read-only" => readonly = boolean(value)?,
                "cursor" => {
                    let (l, c) = value.split_once(':')?;
                    cursor = Pos::new(l.parse().ok()?, c.parse().ok()?);
                }
                _ => {}
            }
        }
        let buffer = Buffer::from_journal(body);
        Some(Self {
            path,
            mtime,
            format: Format {
                eol,
                bom,
                final_newline,
            },
            readonly,
            // Keep the serialized position intact. Document::recover clamps
            // it against the installed buffer before using it as a caret.
            cursor,
            buffer,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFile {
    pub path: PathBuf,
    pub cursor: Pos,
    pub mtime: Option<i128>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub folder: Option<PathBuf>,
    pub files: Vec<SessionFile>,
    pub active: usize,
    pub closed: i128,
}

impl Session {
    pub fn encode(&self) -> String {
        let mut s = String::from("cmedit-session 2\n");
        if let Some(folder) = self
            .folder
            .as_deref()
            .and_then(Path::to_str)
            .filter(|s| !s.contains(['\n', '\r']))
        {
            let _ = writeln!(s, "folder: {folder}");
        }
        let _ = writeln!(s, "closed: {}\nactive: {}", self.closed, self.active);
        for f in self.files.iter().take(50) {
            if let Some(p) = f.path.to_str().filter(|s| !s.contains(['\n', '\r'])) {
                let mt = f.mtime.map_or_else(|| "-".into(), |t| t.to_string());
                let _ = writeln!(s, "{}:{}:{mt}:{p}", f.cursor.line + 1, f.cursor.col + 1);
            }
        }
        s
    }

    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 1024 * 1024 || text.contains('\0') {
            return None;
        }
        let mut lines = text.lines();
        let v2 = match lines.next()? {
            "cmedit-session 2" => true,
            "cmedit-session 1" => false,
            _ => return None,
        };
        let mut session = Self::default();
        for line in lines {
            if let Some(p) = line.strip_prefix("folder: ") {
                if Path::new(p).is_absolute() {
                    session.folder = Some(p.into())
                }
            } else if let Some(t) = line.strip_prefix("closed: ") {
                session.closed = t.parse().unwrap_or(0)
            } else if let Some(a) = line.strip_prefix("active: ") {
                session.active = a.parse().unwrap_or(0)
            } else if session.files.len() < 50
                && let Some(f) = parse_file(line, v2)
            {
                session.files.push(f)
            }
        }
        Some(session)
    }
}

fn parse_file(s: &str, v2: bool) -> Option<SessionFile> {
    let (l, s) = s.split_once(':')?;
    let (c, s) = s.split_once(':')?;
    let (mtime, path) = if v2 {
        let (x, p) = s.split_once(':')?;
        (
            if x == "-" {
                None
            } else {
                Some(x.parse().ok()?)
            },
            p,
        )
    } else {
        (None, s)
    };
    let cursor = Pos::new(
        l.parse::<usize>().ok()?.saturating_sub(1),
        c.parse::<usize>().ok()?.saturating_sub(1),
    );
    if !Path::new(path).is_absolute() {
        return None;
    }
    Some(SessionFile {
        path: path.into(),
        cursor,
        mtime,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn journal_round_trip_and_corruption() {
        let mut d = Document::default();
        d.path = Some(std::env::temp_dir().join("🦀5\\\"\n.rs"));
        d.buffer = Buffer::new("a\n--\n");
        d.cursor = d.buffer.end();
        d.format = Format {
            bom: true,
            final_newline: false,
            eol: Eol::CrLf,
        };
        let j = Journal::capture(&d);
        let text = j.header() + &j.buffer.text();
        let read = Journal::parse(&text).unwrap();
        assert_eq!(read.buffer, j.buffer);
        assert_eq!(read.cursor, j.cursor);
        assert_eq!(read.path, j.path);
        assert_eq!(read.format, j.format);
        assert!(Journal::parse(&text.replace("journal 1", "journal 2")).is_none());
        assert!(Journal::parse(&(text + "\0")).is_none());
    }
    #[test]
    fn session_contains_colons_and_unicode() {
        let path = std::env::temp_dir().join("test:3 🦀.txt");
        let f = SessionFile {
            path: path.clone(),
            cursor: Pos::new(2, 4),
            mtime: Some(1234567890123456789000),
        };
        let s = Session {
            folder: Some(std::env::temp_dir()),
            files: vec![f],
            active: 0,
            closed: 9,
        };
        assert_eq!(Session::parse(&s.encode()), Some(s));
        assert_eq!(
            Session::parse(&format!("cmedit-session 1\n1:2:{}", path.display()))
                .unwrap()
                .files[0]
                .path,
            path
        );
    }
}
