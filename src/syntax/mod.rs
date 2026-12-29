//! Linear syntax scanner. Runs use exclusive character end positions so the
//! renderer can consume them without allocating an entry per character.
mod code;
mod data;
mod markup;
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
    Csv,
    Archive,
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
            "csv" | "tsv" => Csv,
            "zip" | "jar" | "war" | "ear" | "apk" | "aar" | "ipa" | "xpi" | "crx" | "vsix"
            | "docx" | "xlsx" | "pptx" | "docm" | "xlsm" | "pptm" | "odt" | "ods" | "odp"
            | "odg" | "epub" | "whl" | "egg" | "nupkg" | "kmz" | "cbz" | "usdz" => Archive,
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
            Haskell if w.starts_with(crate::characters::is_upper) => Type,
            Haskell if has(HSBUILTINS) => Builtin,
            Python if has(PYKEYWORDS) => Keyword,
            Python if has(PYBUILTINS) => Builtin,
            Js if has(JSKEYWORDS) => Keyword,
            Js if has(JSTYPES) => Type,
            Js if has(JSCONSTS) => Builtin,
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
            Rust | Cpp if matches!(w, "self" | "true" | "false" | "null") => Builtin,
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
    Function,
    Tag,
    Attr,
    Heading,
    Emph,
    Strong,
    Code,
    Link,
    Punct,
    Property,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Normal,
    Block(usize),
    Triple(char),
    Fence,
    Tag,
    Quoted(char),
    Template,
    JinjaComment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub end: usize,
    pub token: Token,
}

pub const LINE_LIMIT: usize = 20000;

fn push(runs: &mut Vec<Run>, end: usize, token: Token) {
    if end == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.token == token
    {
        last.end = end;
    } else {
        runs.push(Run { end, token })
    }
}

// Steps consume bytes at scalar boundaries. Only this driver converts the
// consumed prefix to characters. Never measure the untouched tail per step.
type Step = (usize, Token, State);

fn span(s: &str, pred: impl Fn(char) -> bool) -> usize {
    s.find(|ch| !pred(ch)).unwrap_or(s.len())
}
use crate::characters::is_alpha as alpha;
fn ident_start(c: char) -> bool {
    c == '_' || alpha(c)
}
use crate::characters::is_word as ident;

fn through(s: &str, start: usize, closing: &str, token: Token, open: State) -> Step {
    match s[start..].find(closing) {
        Some(n) => (start + n + closing.len(), token, State::Normal),
        None => (s.len(), token, open),
    }
}

fn quoted(s: &str, offset: usize, q: char, escape: bool) -> Step {
    let mut chars = s[offset..].char_indices();
    while let Some((i, c)) = chars.next() {
        if escape && c == '\\' {
            chars.next();
        } else if c == q {
            return (offset + i + c.len_utf8(), Token::Str, State::Normal);
        }
    }
    (
        s.len(),
        Token::Str,
        if q == '`' {
            State::Template
        } else {
            State::Quoted(q)
        },
    )
}

pub fn lex(lang: Lang, mut state: State, mut s: &str, runs: &mut Vec<Run>) -> State {
    use Lang::*;
    runs.clear();
    if lang == Plain || s.len() > LINE_LIMIT && s.chars().take(LINE_LIMIT + 1).count() > LINE_LIMIT
    {
        return state;
    }
    match lang {
        Markdown => return markup::markdown(s, state, runs),
        Rtf => return data::rtf(s, runs),
        Archive => return data::archive(s, runs),
        Csv => state = State::Normal,
        _ => (),
    }
    let mut col = 0;
    while let Some(c) = s.chars().next() {
        let (n, token, next) = match lang {
            Html | Ftl | Jinja => markup::tags(lang, state, s, c),
            Css | Json | Yaml | Toml | Ini | Csv => data::step(lang, state, s, c),
            _ => code::step(lang, state, s, c),
        };
        debug_assert!(n > 0 && s.is_char_boundary(n), "{lang:?} {s:?} at {n}");
        col += if n == 1 { 1 } else { s[..n].chars().count() };
        push(runs, col, token);
        s = &s[n..];
        state = next;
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

    #[test]
    fn every_run_is_nonempty_merged_and_counts_scalars() {
        use Lang::*;
        for lang in [
            Sql, Python, Markdown, Html, Js, Css, Shell, Json, Yaml, Toml, Ini, Ftl, Jinja,
            Haskell, Csv, Rtf, Archive, Rust, Cpp,
        ] {
            let mut state = State::Normal;
            let mut runs = vec![];
            for line in [
                r#"var α = beta + 12; // tail"#,
                "# header **bold** `code`",
                r"{\rtf1\b bold} 12,34",
                "├─ file.txt  12  50%",
                "界🍐a\u{301}",
                "",
                "'\\'x",
            ] {
                state = lex(lang, state, line, &mut runs);
                assert_eq!(runs.last().map_or(0, |r| r.end), line.chars().count());
                assert!(runs.first().is_none_or(|r| r.end > 0));
                assert!(
                    runs.windows(2)
                        .all(|r| r[0].token != r[1].token && r[0].end < r[1].end),
                    "{lang:?} {line}"
                );
            }
        }
    }
    #[test]
    fn long_lines_keep_the_incoming_state() {
        let mut runs = vec![];
        let state = lex(Lang::Sql, State::Normal, "/*", &mut runs);
        assert_eq!(state, State::Block(1));
        assert_eq!(
            lex(
                Lang::Sql,
                state,
                &("*/".to_owned() + &"界".repeat(LINE_LIMIT)),
                &mut runs
            ),
            state
        );
        assert!(runs.is_empty());
        assert_eq!(
            lex(Lang::Sql, state, "end */ select", &mut runs),
            State::Normal
        );
        assert_eq!(runs.last().unwrap().token, Token::Keyword);
    }

    #[test]
    fn continuation_and_ambiguous_delimiters() {
        use Lang::*;
        use State::*;
        let mut runs = Vec::new();
        for (lang, opening, state, ending, last) in [
            (
                Python,
                "rf\"\"\"open",
                Triple('"'),
                "done\"\"\" + len",
                Token::Builtin,
            ),
            (
                Sql,
                "SELECT 'it''s",
                Quoted('\''),
                " OK' FROM",
                Token::Keyword,
            ),
            (Js, "`escaped \\`", Template, "done`; true", Token::Builtin),
            (
                Jinja,
                "{# hello",
                JinjaComment,
                " #} {{ var }}",
                Token::Type,
            ),
            (Html, "<b class", Tag, "='x'>", Token::Tag),
            (Markdown, " ~~~", Fence, "```", Token::Code),
        ] {
            assert_eq!(lex(lang, Normal, opening, &mut runs), state);
            assert_eq!(lex(lang, state, ending, &mut runs), Normal);
            assert_eq!(runs.last().unwrap().token, last);
        }
        for (lang, text) in [
            (Markdown, "[".repeat(LINE_LIMIT)),
            (Html, "&".repeat(LINE_LIMIT)),
            (Haskell, "-".repeat(LINE_LIMIT - 1) + ">"),
        ] {
            lex(lang, Normal, &text, &mut runs);
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].end, LINE_LIMIT);
        }
    }
}
