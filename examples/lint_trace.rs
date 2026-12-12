//! Compare normalized diagnostic records from the same input lines.
use cmedit_rs::lint::{Diagnostic, TOOLS, parse, parse_errors};
use std::io::{self, BufRead};
fn enc(s: &str) -> String {
    s.chars()
        .map(|c| (c as u32).to_string())
        .collect::<Vec<_>>()
        .join(",")
}
fn entry(path: &str, d: &Diagnostic) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        enc(path),
        d.pos.line,
        d.pos.col,
        d.severity as usize,
        enc(&d.code),
        enc(&d.message)
    )
}
fn main() {
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let mut nums = line.split_whitespace().map(|s| s.parse::<u32>().unwrap());
        let tool = nums.next().unwrap() as usize;
        let s = nums.filter_map(char::from_u32).collect::<String>();
        let rows = if tool == 6 {
            parse_errors(&s)
                .into_iter()
                .map(|p| entry(&p.path.to_string_lossy(), &p.diag))
                .collect::<Vec<_>>()
        } else {
            parse(TOOLS[tool], &s)
                .iter()
                .map(|d| entry("", d))
                .collect()
        };
        println!("{}", rows.join("|"))
    }
}
