//! Linear syntax scanner. Runs use exclusive character end positions so the
//! renderer can consume them without allocating an entry per character.
mod words;
use std::path::Path;
use words::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    Plain,
    Sql,
    Python,
    Markdown,
    Html,
    Js,
    Css,
    Shell,
    Json,
    Yaml,
    Toml,
    Ini,
    Ftl,
    Jinja,
    Haskell,
    Rust,
    Cpp,
    Rtf,
}
impl Lang {
    pub fn path(p: Option<&Path>) -> Self {
        use Lang::*;
        let ext = p
            .and_then(Path::extension)
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        match ext.to_ascii_lowercase().as_str() {
            "sql" => Sql,
            "py" | "pyw" => Python,
            "md" | "markdown" => Markdown,
            "html" | "htm" | "xml" | "svg" => Html,
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => Js,
            "css" | "scss" | "less" => Css,
            "sh" | "bash" | "zsh" => Shell,
            "json" | "jsonc" => Json,
            "yaml" | "yml" => Yaml,
            "toml" => Toml,
            "ini" | "cfg" | "conf" => Ini,
            "ftl" => Ftl,
            "jinja" | "jinja2" | "j2" => Jinja,
            "hs" => Haskell,
            "rs" => Rust,
            "c" | "h" | "cc" | "cpp" | "hpp" | "java" | "go" | "cs" => Cpp,
            "rtf" => Rtf,
            _ => Plain,
        }
    }
    pub fn line_comment(self) -> Option<&'static str> {
        use Lang::*;
        match self {
            Python | Shell | Yaml | Toml | Ini => Some("#"),
            Haskell | Sql => Some("--"),
            Js | Json | Rust | Cpp => Some("//"),
            _ => None,
        }
    }
    pub fn block_comment(self) -> Option<(&'static str, &'static str)> {
        use Lang::*;
        match self {
            Css | Js | Rust | Cpp | Json | Sql => Some(("/*", "*/")),
            Html | Markdown => Some(("<!--", "-->")),
            Ftl => Some(("<#--", "-->")),
            Jinja => Some(("{#", "#}")),
            Haskell => Some(("{-", "-}")),
            _ => None,
        }
    }

    fn word(self, w: &str) -> Token {
        use Lang::*;
        use Token::*;
        let has = |words: &[&str]| words.binary_search(&w).is_ok();
        match self {
            Haskell if has(HSKEYWORDS) => Keyword,
            Haskell if has(HSBUILTINS) => Builtin,
            Haskell if w.starts_with(char::is_uppercase) => Type,
            Python if has(PYKEYWORDS) => Keyword,
            Python if has(PYBUILTINS) => Builtin,
            Js if has(JSKEYWORDS) => Keyword,
            Js if has(JSTYPES) => Type,
            Js | Json if has(JSCONSTS) => Builtin,
            Shell if has(SHKEYWORDS) => Keyword,
            Shell if has(SHBUILTINS) => Builtin,
            Sql => {
                let lower = w.to_ascii_lowercase();
                if SQLKEYWORDS.binary_search(&lower.as_str()).is_ok() {
                    Keyword
                } else if SQLTYPES.binary_search(&lower.as_str()).is_ok() {
                    Type
                } else {
                    Text
                }
            }
            Rust | Cpp
                if matches!(
                    w,
                    "fn" | "pub"
                        | "struct"
                        | "impl"
                        | "void"
                        | "let"
                        | "mut"
                        | "use"
                        | "mod"
                        | "return"
                        | "if"
                        | "else"
                        | "for"
                        | "in"
                        | "while"
                        | "loop"
                        | "match"
                        | "break"
                        | "continue"
                        | "const"
                        | "class"
                        | "enum"
                        | "static"
                        | "trait"
                        | "where"
                        | "dyn"
                        | "type"
                        | "async"
                        | "await"
                        | "unsafe"
                        | "extern"
                        | "ref"
                        | "move"
                        | "case"
                        | "switch"
                        | "default"
                        | "namespace"
                        | "new"
                        | "package"
                        | "import"
                        | "from"
                        | "as"
                ) =>
            {
                Keyword
            }
            Rust | Cpp
                if w.starts_with(char::is_uppercase)
                    || matches!(
                        w,
                        "int"
                            | "long"
                            | "bool"
                            | "char"
                            | "float"
                            | "double"
                            | "usize"
                            | "isize"
                            | "u8"
                            | "u16"
                            | "u32"
                            | "u64"
                            | "i32"
                            | "i64"
                            | "str"
                    ) =>
            {
                Type
            }
            Rust | Cpp | Toml | Yaml if matches!(w, "self" | "true" | "false" | "null") => Builtin,
            _ => Text,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Token {
    #[default]
    Text,
    Keyword,
    Type,
    Builtin,
    Number,
    Str,
    Comment,
    Decorator,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    Block(usize),
    Triple(char),
    Fence,
    Tag,
}

#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub end: usize,
    pub token: Token,
}

pub const LINE_LIMIT: usize = 20000;

fn push(runs: &mut Vec<Run>, end: usize, token: Token) {
    if let Some(last) = runs.last_mut()
        && last.token == token
    {
        last.end = end;
    } else {
        runs.push(Run { end, token })
    }
}

pub fn lex(lang: Lang, mut state: State, mut s: &str, runs: &mut Vec<Run>) -> State {
    use Lang::*;
    use State::*;
    use Token::*;
    runs.clear();
    if lang == Plain || s.len() > LINE_LIMIT && s.chars().count() > LINE_LIMIT {
        return state;
    }
    if lang == Markdown {
        let stripped = s.trim_start();
        if stripped.starts_with("```") || stripped.starts_with("~~~") {
            push(runs, s.chars().count(), Keyword);
            return if state == Fence { Normal } else { Fence };
        }
        if state == Fence {
            push(runs, s.chars().count(), Str);
            return state;
        }
        if stripped.starts_with('#') {
            push(runs, s.chars().count(), Keyword);
            return state;
        }
        if stripped.starts_with('>') {
            push(runs, s.chars().count(), Comment);
            return state;
        }
    }
    let mut col = 0;
    let (op, cl) = lang.block_comment().unwrap_or(("", ""));
    while !s.is_empty() {
        let c = s.chars().next().unwrap();
        let one = c.len_utf8();
        let (n, token) = match state {
            Block(depth) if !cl.is_empty() && s.starts_with(cl) => {
                state = if depth == 1 { Normal } else { Block(depth - 1) };
                (cl.len(), Comment)
            }
            Block(depth) if matches!(lang, Haskell | Rust) && s.starts_with(op) => {
                state = Block(depth + 1);
                (op.len(), Comment)
            }
            Block(_) => (one, Comment),
            Triple(q) => {
                let term = match q {
                    '\'' => "'''",
                    '"' => "\"\"\"",
                    _ => "`",
                };
                if let Some(i) = s.find(term) {
                    state = Normal;
                    (i + term.len(), Str)
                } else {
                    (s.len(), Str)
                }
            }
            _ if lang == Haskell && s.starts_with("{-#") => {
                (s.find("#-}").map_or(s.len(), |i| i + 3), Decorator)
            }
            _ if !op.is_empty() && s.starts_with(op) => {
                state = Block(1);
                (op.len(), Comment)
            }
            _ if lang.line_comment().is_some_and(|p| s.starts_with(p))
                && !(lang == Haskell
                    && s.trim_start_matches('-')
                        .starts_with(|ch| ":!#$%&*+./<=>?@\\^|~".contains(ch))) =>
            {
                (s.len(), Comment)
            }
            _ if lang == Ini && c == ';' => (s.len(), Comment),
            _ if lang == Python && (s.starts_with("'''") || s.starts_with("\"\"\"")) => {
                state = Triple(c);
                (3, Str)
            }
            _ if lang == Js && c == '`' => {
                state = Triple(c);
                (1, Str)
            }
            _ if matches!(c, '\'' | '"' | '`')
                && (!matches!(lang, Html | Markdown) || state == Tag || c == '`') =>
            {
                let mut escaped = false;
                let mut end = s.len();
                for (i, ch) in s[one..].char_indices() {
                    if escaped {
                        escaped = false
                    } else if ch == '\\' {
                        escaped = true
                    } else if ch == c {
                        end = one + i + one;
                        break;
                    }
                }
                (end, Str)
            }
            _ if matches!(lang, Html | Jinja | Ftl) && c == '<' => {
                state = Tag;
                (1, Keyword)
            }
            Tag if c == '>' => {
                state = Normal;
                (1, Keyword)
            }
            Tag => (one, Type),
            _ if lang == Rtf && c == '\\' => {
                let end = s[1..].bytes().take_while(u8::is_ascii_alphabetic).count() + 1;
                (end, Keyword)
            }
            _ if c.is_ascii_digit() => {
                let size = s
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
                    .count();
                (size, Number)
            }
            _ if c.is_alphabetic() || c == '_' => {
                let len = s
                    .find(|x: char| {
                        !(x.is_alphanumeric() || x == '_' || (lang == Haskell && x == '\''))
                    })
                    .unwrap_or(s.len());
                let token = if matches!(lang, Yaml | Toml | Ini | Css)
                    && s[len..].starts_with([':', '='])
                {
                    Keyword
                } else {
                    lang.word(&s[..len])
                };
                (len, token)
            }
            _ if c == '@' && matches!(lang, Python | Js | Css) => (1, Decorator),
            _ => (one, Text),
        };
        debug_assert!(n > 0 && s.is_char_boundary(n));
        col += s[..n].chars().count();
        push(runs, col, token);
        s = &s[n..];
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_haskell() {
        use Token::*;
        let mut runs = Vec::new();
        for (s, col, tk) in [
            ("module Main where", 0, Keyword),
            ("data Foo = Bar", 5, Type),
            ("map f xs", 0, Builtin),
            ("x = 1 -- note", 6, Comment),
            ("a --> b", 2, Text),
            ("s = \"hi\"", 4, Str),
            ("c = 'x'", 4, Str),
            ("foldl' f", 5, Builtin),
            ("{-# LANGUAGE OverloadedStrings #-}", 0, Decorator),
        ] {
            lex(Lang::Haskell, State::Normal, s, &mut runs);
            assert_eq!(runs.iter().find(|r| r.end > col).unwrap().token, tk, "{s}");
        }
        let st = lex(Lang::Haskell, State::Normal, "{- outer {- inner", &mut runs);
        assert_eq!(st, State::Block(2));
        assert_eq!(
            lex(Lang::Haskell, st, "still -} closed -} x", &mut runs),
            State::Normal
        );
        assert_eq!(runs.last().unwrap().token, Text);
    }
}
