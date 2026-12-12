//! Diagnostics use zero-based character positions. Parsing is independent of
//! process discovery and execution, and all retained strings are owned.
use crate::buffer::{Buffer, Pos};
use std::path::{Path, PathBuf};
mod terminal;
pub use terminal::{location, parse_errors, summary};
pub const MAX_DIAGS: usize = 500;
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(usize)]
pub enum Tool {
    Ruff,
    Flake8,
    Eslint,
    Stylelint,
    Pyright,
    Shellcheck,
    Terminal,
}
use Severity::*;
use Tool::*;
pub const TOOLS: [Tool; 6] = [Ruff, Flake8, Eslint, Stylelint, Pyright, Shellcheck];
impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Ruff => "ruff",
            Flake8 => "flake8",
            Eslint => "eslint",
            Stylelint => "stylelint",
            Pyright => "pyright",
            Shellcheck => "shellcheck",
            Terminal => "terminal",
        }
    }
    pub fn matches(self, path: &Path) -> bool {
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            return false;
        };
        self.extensions()
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    }
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Ruff | Flake8 | Pyright => &["py", "pyi"],
            Eslint => &["js", "jsx", "ts", "tsx", "mjs", "cjs"],
            Stylelint => &["css", "scss", "sass", "less"],
            Shellcheck => &["sh", "bash"],
            Terminal => &[],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub pos: Pos,
    pub severity: Severity,
    pub tool: Tool,
    pub code: String,
    pub message: String,
    pub span: (usize, usize),
}
impl Diagnostic {
    fn new(tool: Tool, pos: Pos, severity: Severity, code: &str, message: &str) -> Self {
        Self {
            tool,
            pos,
            severity,
            code: code.to_owned(),
            message: message.to_owned(),
            span: (pos.col, pos.col.saturating_add(1)),
        }
    }
    pub fn attach(&mut self, b: &Buffer) {
        if self.pos.line >= b.lines() {
            self.span = (0, 0);
            return;
        }
        let n = b.len(self.pos.line);
        if n == 0 {
            self.span = (0, 0);
            return;
        }
        let start = self.pos.col.min(n - 1);
        let len = b
            .chars_from(Pos::new(self.pos.line, start))
            .take(4096)
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .count()
            .max(1);
        self.span = (start, start + len)
    }
    pub fn describe(&self) -> String {
        if self.code.is_empty() {
            self.message.clone()
        } else {
            format!("{} {}", self.code, self.message)
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    pub diag: Diagnostic,
}

pub fn may_fetch(real: &Path, head: &[u8]) -> bool {
    let base = real.to_string_lossy().to_ascii_lowercase();
    let mut parts = base.rsplit(['/', '\\']);
    let file = parts.next().unwrap_or("");
    let stem = [".exe", ".cmd", ".bat", ".ps1", ".js", ".cjs", ".mjs"]
        .iter()
        .rev()
        .fold(file, |s, e| s.strip_suffix(e).unwrap_or(s));
    parts.any(|s| matches!(s, "corepack" | "npm" | "pnpm" | "yarn" | "bun"))
        || matches!(
            stem,
            "corepack"
                | "npx"
                | "npm"
                | "pnpm"
                | "pnpx"
                | "yarn"
                | "yarnpkg"
                | "bun"
                | "bunx"
                | "uvx"
                | "pipx"
                | "deno"
        )
        || (head.starts_with(b"#!") || !head.contains(&0)) && {
            let data = String::from_utf8_lossy(head).to_ascii_lowercase();
            [
                "corepack",
                "npx",
                "npm exec",
                "npm x ",
                "pnpm dlx",
                "pnpm exec",
                "pnpx",
                "yarn dlx",
                "yarn exec",
                "bunx",
                "bun x ",
                "pipx run",
                "uvx",
                "uv tool run",
                "uv run",
                "pyright.cli",
                "nodeenv",
            ]
            .iter()
            .any(|k| data.contains(k))
        }
}
fn number(s: &str) -> Option<(usize, &str)> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    Some((s[..n].parse().ok()?, &s[n..]))
}
fn zero(row: usize, col: usize) -> Pos {
    Pos::new(row.saturating_sub(1), col.saturating_sub(1))
}
fn scan<'a>(s: &'a str, sep: &str) -> Option<(Pos, &'a str)> {
    s.match_indices(':').find_map(|(i, _)| {
        let (line, rest) = number(&s[i + 1..])?;
        let (col, rest) = number(rest.strip_prefix(':')?)?;
        let rest = rest.strip_prefix(sep)?;
        Some((
            zero(line, col),
            if sep == ":" {
                rest.strip_prefix(' ').unwrap_or(rest)
            } else {
                rest
            },
        ))
    })
}
fn trailing(s: &str, left: char, right: char) -> Option<(&str, &str)> {
    let (msg, key) = s.trim_end().strip_suffix(right)?.rsplit_once(left)?;
    Some((msg.trim_end(), key))
}
fn severity(s: &str) -> Severity {
    if s.to_ascii_lowercase().contains("error") {
        Error
    } else {
        Warning
    }
}
fn stylish(s: &str) -> Option<Diagnostic> {
    if !s.starts_with(char::is_whitespace) {
        return None;
    }
    let (l, s) = number(s.trim_start())?;
    let (c, s) = number(s.strip_prefix(':')?)?;
    let mut f = s
        .trim_end()
        .split("  ")
        .map(|f| f.trim_start_matches(' '))
        .filter(|s| !s.is_empty());
    let sev = severity(f.next()?);
    let mut fields: Vec<_> = f.collect();
    let last = *fields.last()?;
    let code = if fields.len() > 1
        && last.chars().any(char::is_alphanumeric)
        && last
            .chars()
            .all(|c| c.is_alphanumeric() || "@/-_+:.".contains(c))
    {
        fields.pop().unwrap()
    } else {
        ""
    };
    Some(Diagnostic::new(
        Eslint,
        zero(l, c),
        sev,
        code,
        &fields.join("  "),
    ))
}
fn parse_line(tool: Tool, s: &str) -> Option<Diagnostic> {
    if tool == Eslint {
        return stylish(s);
    }
    let (p, s) = scan(s, if tool == Pyright { " - " } else { ":" })?;
    let mut d = Diagnostic::new(tool, p, Warning, "", s);
    match tool {
        Ruff | Flake8 => {
            let mut fields = s.split_whitespace().peekable();
            let Some(key) = fields.next() else {
                return Some(d);
            };
            let n = key.bytes().take_while(u8::is_ascii_uppercase).count();
            if n > 0 && n < key.len() && key[n..].bytes().all(|c| c.is_ascii_digit()) {
                d.code = key.into();
                if tool == Ruff && fields.peek() == Some(&"[*]") {
                    fields.next();
                }
                d.message = fields.collect::<Vec<_>>().join(" ");
                if if tool == Ruff {
                    key == "E999" || d.message.contains("SyntaxError")
                } else {
                    key.starts_with("E9") || key.starts_with("F8")
                } {
                    d.severity = Error
                }
            }
        }
        Stylelint => {
            if let Some((msg, level)) = trailing(s, '[', ']') {
                let (msg, code) = trailing(msg, '(', ')').unwrap_or((msg, ""));
                d = Diagnostic::new(tool, p, severity(level), code, msg)
            }
        }
        Shellcheck | Pyright => {
            let (name, msg) = match s.split_once(':') {
                Some(pair) => pair,
                None if tool == Shellcheck => (s, ""),
                None => return None,
            };
            let msg = msg.trim_start();
            let sev = match name.trim_end().to_ascii_lowercase().as_str() {
                "error" => Error,
                "information" if tool == Pyright => Info,
                "note" if tool == Shellcheck => Info,
                _ => Warning,
            };
            let pair = if tool == Shellcheck {
                trailing(msg, '[', ']')
            } else {
                trailing(msg, '(', ')').filter(|(_, c)| c.starts_with("report"))
            };
            let (msg, code) = pair.unwrap_or((msg, ""));
            d = Diagnostic::new(tool, p, sev, code, msg)
        }
        Terminal => d.severity = Error,
        Eslint => unreachable!(),
    }
    Some(d)
}

pub fn parse(tool: Tool, text: &str) -> Vec<Diagnostic> {
    // Keep the earliest 500 even if a tool outputs positions out of order.
    let mut items = Vec::new();
    for d in text.split('\n').filter_map(|line| parse_line(tool, line)) {
        items.push(d);
        if items.len() == 2 * MAX_DIAGS {
            items.sort_by_key(|d| d.pos);
            items.truncate(MAX_DIAGS)
        }
    }
    items.sort_by_key(|d| d.pos);
    items.truncate(MAX_DIAGS);
    items
}
