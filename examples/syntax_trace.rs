//! Differential lexer replay. Blank lines start a fresh document.
use cmedit_rs::syntax::{Lang, State, lex};
use std::{
    fmt::Write,
    io::{self, BufRead},
    path::Path,
};

fn main() {
    let mut state = State::Normal;
    let mut runs = Vec::new();
    let mut out = String::new();
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut parts = line.split_whitespace();
        let Some(ext) = parts.next() else {
            state = State::Normal;
            continue;
        };
        let lang = Lang::path(Some(Path::new(&format!("x.{ext}"))));
        let text: String = parts
            .map(|c| char::from_u32(c.parse().unwrap()).unwrap())
            .collect();
        state = lex(lang, state, &text, &mut runs);
        out.clear();
        write!(out, "{state:?}").unwrap();
        for run in &runs {
            write!(out, " {}{:?}", run.end, run.token).unwrap();
        }
        println!("{out}");
    }
}
