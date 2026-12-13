//! Cheap, language-specific declaration shapes. A definition result has to
//! be a complete identifier in declaration context, not just a substring.
use crate::{
    buffer::{Buffer, Pos, byte_at, is_word},
    characters::{is_alpha, lower},
    width::break_space,
};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Python,
    Js,
    Sql,
    Haskell,
    Shell,
    Ruby,
    Go,
    Php,
    Rust,
}
impl Language {
    pub fn from_path(p: &Path) -> Option<Self> {
        Some(
            match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
                "py" | "pyw" => Self::Python,
                "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "vue" => Self::Js,
                "sql" | "pgsql" | "psql" => Self::Sql,
                "hs" => Self::Haskell,
                "sh" | "bash" => Self::Shell,
                "rb" => Self::Ruby,
                "go" => Self::Go,
                "php" => Self::Php,
                "rs" => Self::Rust,
                _ => return None,
            },
        )
    }
    pub fn find(self, name: &str, line: &str) -> Option<usize> {
        if name.is_empty() || line.len() > MAX_LINE {
            return None;
        }
        let folded;
        let (name, line) = if self == Self::Sql {
            // The overwhelming majority of SQL lines are not declarations.
            // Reject those before allocating the two folded strings.
            let start = line.trim_start_matches(break_space);
            if !start
                .get(..6)
                .is_some_and(|w| w.eq_ignore_ascii_case("create"))
            {
                return None;
            }
            // Simple lowercase keeps original character columns even for İ.
            let fold = |s: &str| s.chars().map(lower).collect::<String>();
            folded = (fold(name), fold(line));
            (folded.0.as_str(), folded.1.as_str())
        } else {
            (name, line)
        };
        let body = line.trim_start_matches(break_space);
        let leading = line.len() - body.len();
        if self == Self::Sql
            && !body
                .strip_prefix("create")
                .is_some_and(|s| s.starts_with(break_space))
        {
            return None;
        }
        let opens_block = self == Self::Js && body.trim_end_matches(break_space).ends_with('{');
        let mut rejected_qualifier = 0;
        for (i, _) in body.match_indices(name) {
            if i < rejected_qualifier {
                continue;
            }
            let (pre, post) = (&body[..i], &body[i + name.len()..]);
            if pre.chars().next_back().is_some_and(is_word)
                || post.chars().next().is_some_and(is_word)
            {
                continue;
            }
            let p = pre.trim_end_matches(break_space);
            if self.declared(name, p, post, leading + i == 0, opens_block) {
                return Some(line[..leading + i].chars().count());
            }
            if self == Self::Sql && p.ends_with('.') {
                // All remaining components of a.b.c have this same
                // declaration context. Do not rescan the growing prefix.
                let rest = body[i..].trim_start_matches(|c| is_word(c) || c == '$' || c == '.');
                rejected_qualifier = body.len() - rest.len();
            }
        }
        None
    }
    fn declared(self, name: &str, p: &str, post: &str, first: bool, opens_block: bool) -> bool {
        let t = post.trim_start_matches(break_space);
        let last = last_keyword(p);
        match self {
            Self::Python => matches!(p, "def" | "async def" | "class"),
            Self::Js => {
                let rhs = t
                    .strip_prefix('=')
                    .filter(|r| !r.starts_with(['=', '>']))
                    .or_else(|| t.strip_prefix(':'));
                let method = matches!(p, "" | "async" | "static" | "get" | "set" | "static async")
                    && t.starts_with('(')
                    && opens_block
                    && !matches!(
                        name,
                        "if" | "for"
                            | "while"
                            | "switch"
                            | "catch"
                            | "return"
                            | "function"
                            | "do"
                            | "else"
                            | "with"
                            | "new"
                            | "typeof"
                            | "await"
                            | "yield"
                    );
                matches!(
                    last,
                    "function" | "function*" | "const" | "let" | "var" | "class"
                ) || method
                    || rhs.is_some_and(|s| {
                        let s = s.trim_start_matches(break_space);
                        s.starts_with('(')
                            || ["async", "function"].iter().any(|kw| {
                                s.strip_prefix(kw)
                                    .is_some_and(|r| r.chars().next().is_none_or(|c| !is_word(c)))
                            })
                    })
            }
            Self::Php => matches!(last, "function" | "class" | "const" | "interface" | "trait"),
            Self::Rust => {
                matches!(
                    last,
                    "fn" | "struct"
                        | "trait"
                        | "enum"
                        | "union"
                        | "mod"
                        | "type"
                        | "const"
                        | "static"
                        | "macro_rules!"
                ) || p.ends_with("static mut")
            }
            Self::Sql => {
                let mut stem = p;
                while let Some(q) = stem.strip_suffix('.') {
                    stem = q.trim_end_matches(|c| is_word(c) || c == '$')
                }
                matches!(
                    last_keyword(stem.trim_end_matches(break_space)),
                    "function" | "procedure"
                )
            }
            Self::Haskell => {
                if first {
                    t.starts_with("::")
                        || post.contains(" = ")
                        || post.trim_end_matches(break_space).ends_with(" =")
                } else {
                    matches!(p, "data" | "newtype" | "type" | "class")
                }
            }
            Self::Shell => {
                p.is_empty()
                    && post
                        .trim_start_matches(' ')
                        .strip_prefix('(')
                        .is_some_and(|v| v.trim_start_matches(' ').starts_with(')'))
                    || p == "function" && (t.is_empty() || t.starts_with(['(', '{']))
            }
            Self::Ruby => matches!(p, "def" | "class" | "module") || p.ends_with("def self."),
            Self::Go => matches!(p, "func" | "type") || p.starts_with("func (") && p.ends_with(')'),
        }
    }
}
pub(crate) const MAX_LINE: usize = 65536;
pub(crate) const MAX_RESULTS: usize = 2048;

// On minified input many candidates may share one giant whitespace-free
// prefix. Every declaration keyword is shorter than sixteen bytes.
fn last_keyword(s: &str) -> &str {
    let start = s.floor_char_boundary(s.len().saturating_sub(16));
    s[start..].rsplit(break_space).next().unwrap_or_default()
}

/// Same word selection as the editor, bounded before extracting from a
/// potentially multi-megabyte line. Include one extra scalar on each side
/// to reject a long identifier instead of searching for its suffix.
pub(crate) fn identifier(buffer: &Buffer, at: Pos) -> Option<String> {
    const LIMIT: usize = 512;
    let p = buffer.clamp(at);
    let start = p.col.saturating_sub(LIMIT + 1);
    let window = buffer.range(Pos::new(p.line, start), Pos::new(p.line, p.col + LIMIT + 1));
    let (before, after) = window.split_at(byte_at(&window, p.col - start));
    if !is_word(
        after
            .chars()
            .next()
            .or_else(|| before.chars().next_back())?,
    ) {
        return None;
    }
    let left = before.trim_end_matches(is_word).len();
    let right = window.len() - after.trim_start_matches(is_word).len();
    let word = &window[left..right];
    (word.len() <= LIMIT && word.starts_with(|c| c == '_' || is_alpha(c))).then(|| word.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_declaration_shapes() {
        for row in include_str!("../tests/fixtures/definitions.tsv").lines() {
            let mut fields = row.split('\t');
            let [label, ext, name, line, at] = std::array::from_fn(|_| fields.next().unwrap());
            let lang = Language::from_path(Path::new(&format!("test.{ext}"))).unwrap();
            assert_eq!(lang.find(name, line), at.parse().ok(), "{label}");
        }
    }
    #[test]
    fn bounded_identifier_never_uses_a_suffix_or_a_combining_mark() {
        let long = "界".repeat(100_000);
        let line = Buffer::new(&format!("{long} _other åβ"));
        for col in [0, 512, 65000, 99999, 100000] {
            assert_eq!(identifier(&line, Pos::new(0, col)), None)
        }
        assert_eq!(
            identifier(&line, Pos::new(0, 100002)).as_deref(),
            Some("_other")
        );
        assert_eq!(identifier(&line, line.end()).as_deref(), Some("åβ"));
        for word in ["77th", "Ⅻseven", "\u{345}word", "[", ""] {
            assert_eq!(identifier(&Buffer::new(word), Pos::ZERO), None)
        }
        for n in [512, 513] {
            let b = Buffer::new(&"x".repeat(n));
            assert_eq!(identifier(&b, Pos::new(0, 256)).is_some(), n == 512);
        }
    }
    #[test]
    fn dense_calls_sql_columns_and_shell_spacing() {
        assert_eq!(
            Language::Js.find("x", &format!("{} let x", "x();".repeat(600))),
            Some(2405)
        );
        assert_eq!(
            Language::Sql.find("éclair", "CREATE FUNCTION 界.ÉCLAIR()"),
            Some(18)
        );
        assert_eq!(
            Language::Sql.find("f", &format!("CREATE TABLE {}f", "f.".repeat(20000))),
            None
        );
        assert_eq!(Language::Shell.find("fn", "fn ( )"), Some(0));
        assert_eq!(Language::Shell.find("fn", "fn (\t)"), None);
    }
    #[test]
    fn more_languages() {
        use Language::*;
        for (l, s) in [
            (Go, "func (k *Value) print(x int)"),
            (Php, "public function print($arg)"),
            (Ruby, "def self.print"),
            (Rust, "pub(crate) async fn print(x:u8)"),
        ] {
            assert!(l.find("print", s).is_some());
            assert!(l.find("print", "do_print(x)").is_none());
        }
        assert_eq!(Rust.find("雪", "  fn 雪(x: u8)"), Some(5));
    }
}
