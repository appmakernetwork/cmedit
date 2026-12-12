//! Character offsets and URI bytes from a single logical line.
use cmedit_rs::link;
use std::{
    io::{self, BufRead},
    path::Path,
};

fn target(uri: &str) -> String {
    format!("{:x}:{uri}", link::id(uri))
}
fn main() {
    for wire in io::stdin().lock().lines().map_while(Result::ok) {
        let text = wire
            .split_ascii_whitespace()
            .map(|n| char::from_u32(n.parse().unwrap()).unwrap())
            .collect::<String>();
        let mut out = link::file_uri(Path::new(&text)).map_or_else(String::new, |s| target(&s));
        for span in link::urls(&text) {
            out.push_str(&format!(
                "|{}:{}:{}",
                span.start,
                span.end,
                target(&span.uri)
            ));
        }
        println!("{out}");
    }
}
