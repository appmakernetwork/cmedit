//! Replay workspace file filters and directory pruning against a relative path.
use cmedit_rs::{
    search_panel::{Query, glob},
    workspace,
};
use std::io::{self, BufRead, Write};
use std::path::Path;

fn main() -> io::Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut parts = line.split('\t');
        let [pat, inc, exc, path] = std::array::from_fn(|_| parts.next().unwrap());
        let query = Query {
            root: "/project".into(),
            include: inc.replace('\x1e', "\n"),
            exclude: exc.replace('\x1e', "\n"),
            ..Default::default()
        };
        let base = path.rsplit('/').next().unwrap();
        let relative = query.root.join(path.trim_start_matches('/'));
        let results = [
            glob(pat, path),
            query.includes(&relative),
            query.scope().pruned(base),
            workspace::binary_extension(Path::new(base)),
        ];
        for value in results {
            write!(output, "{}", u8::from(value))?;
        }
        writeln!(output)?;
    }
    output.flush()
}
