//! Compare the regex engine directly, before workspace result filtering.
use cmedit_rs::regex::Regex;
use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut out = io::BufWriter::new(io::stdout().lock());
    for input in io::stdin().lock().lines() {
        let input = input?;
        let mut wire = input.split_ascii_whitespace();
        let case = wire.next() == Some("1");
        let mut read = || {
            wire.by_ref()
                .take_while(|&s| s != "-1")
                .map(|s| char::from_u32(s.parse().unwrap()).unwrap())
                .collect::<String>()
        };
        let (pattern, template, line) = (read(), read(), read());
        let Ok(re) = Regex::compile(&pattern, case) else {
            writeln!(out, "invalid")?;
            continue;
        };
        for (i, (start, len)) in re.matches(&line, usize::MAX).iter().enumerate() {
            if i > 0 {
                write!(out, ";")?
            }
            write!(out, "{start},{len}")?;
        }
        let (n, result) = re.replace(&line, &template).unwrap();
        write!(out, "|{n}|")?;
        for (i, c) in result.chars().enumerate() {
            if i > 0 {
                write!(out, ",")?
            }
            write!(out, "{}", c as u32)?;
        }
        writeln!(out)?;
    }
    Ok(())
}
