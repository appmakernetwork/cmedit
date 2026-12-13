//! Replay the first declaration selected by the editor on each input line.
use cmedit_rs::definition::Language;
use std::io::{self, BufRead, Write};
use std::path::Path;

fn main() -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (path, rest) = line.split_once('\t').unwrap();
        let (name, source) = rest.split_once('\t').unwrap();
        match Language::from_path(Path::new(path)) {
            Some(lang) => match lang.find(name, source) {
                Some(col) => writeln!(output, "{col}")?,
                None => writeln!(output, "-")?,
            },
            None => writeln!(output, "?")?,
        }
    }
    output.flush()
}
