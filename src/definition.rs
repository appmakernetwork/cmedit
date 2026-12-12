//! Cheap, language-specific declaration shapes. A definition result has to
//! be a complete identifier in declaration context, not just a substring.
use crate::buffer::is_word;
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
        if name.is_empty() || line.len() > 65536 {
            return None;
        }
        let folded;
        let (name, line) = if self == Self::Sql {
            folded = (name.to_ascii_lowercase(), line.to_ascii_lowercase());
            (folded.0.as_str(), folded.1.as_str())
        } else {
            (name, line)
        };
        for (i, _) in line.match_indices(name).take(256) {
            let (pre, post) = (&line[..i], &line[i + name.len()..]);
            if pre.chars().next_back().is_some_and(is_word)
                || post.chars().next().is_some_and(is_word)
            {
                continue;
            }
            if self.declared(name, pre, post) {
                return Some(pre.chars().count());
            }
        }
        None
    }
    fn declared(self, name: &str, pre: &str, post: &str) -> bool {
        let p = pre.trim();
        let t = post.trim_start();
        let last = p.split_whitespace().next_back().unwrap_or("");
        match self {
            Self::Python => matches!(p, "def" | "async def" | "class"),
            Self::Js => {
                let rhs = t
                    .strip_prefix('=')
                    .filter(|r| !r.starts_with(['=', '>']))
                    .or_else(|| t.strip_prefix(':'));
                let method = matches!(p, "" | "async" | "static" | "get" | "set" | "static async")
                    && t.starts_with('(')
                    && t.trim_end().ends_with('{')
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
                        let s = s.trim_start();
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
                let mut words = stem.split_whitespace();
                words.next() == Some("create")
                    && matches!(words.next_back(), Some("function" | "procedure"))
            }
            Self::Haskell => {
                if pre.is_empty() {
                    t.starts_with("::") || post.contains(" = ") || post.trim_end().ends_with(" =")
                } else {
                    matches!(p, "data" | "newtype" | "type" | "class")
                }
            }
            Self::Shell => {
                p.is_empty()
                    && t.strip_prefix('(')
                        .is_some_and(|v| v.trim_start().starts_with(')'))
                    || p == "function" && (t.is_empty() || t.starts_with(['(', '{']))
            }
            Self::Ruby => matches!(p, "def" | "class" | "module") || p.ends_with("def self."),
            Self::Go => matches!(p, "func" | "type") || p.starts_with("func (") && p.ends_with(')'),
        }
    }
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
