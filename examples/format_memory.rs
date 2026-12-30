//! Measure requested heap bytes for an open editor document. Keep the
//! counting allocator out of the timed binaries and all helper threads.
#[path = "../tests/original/allocation.rs"]
mod allocation;

use cmedit::{document::Document, file};
use std::{env, error::Error, hint::black_box, path::Path, thread};

fn open(path: &Path) -> Result<Document, Box<dyn Error>> {
    let mut doc = file::open_view(path, false, false)?;
    if doc.stamp.is_none() {
        return Err("missing fixture".into());
    }
    if path.extension().is_some_and(|ext| ext == "csv") {
        doc.open_table()?;
    }
    Ok(doc)
}

fn main() -> Result<(), Box<dyn Error>> {
    // The allocation probe counts only this thread. One available CPU
    // also selects the serial image decoders in both release builds.
    if thread::available_parallelism()?.get() != 1 {
        return Err("pin format_memory to one CPU".into());
    }
    let path = env::args_os().nth(1).ok_or("expected a file name")?;
    let path = Path::new(&path);
    drop(open(path)?); // Initialise process-wide tables outside the count.
    for _ in 0..3 {
        let (doc, opened) = allocation::measure(|| open(path));
        let doc = doc?;
        let shape = [
            doc.buffer.bytes(),
            doc.buffer.lines(),
            doc.reader.as_ref().map_or(0, |r| r.parts.len()),
            doc.table.as_ref().map_or(0, |t| t.rows()),
            doc.table.as_ref().map_or(0, |t| t.cols()),
            doc.image.as_ref().map_or(0, |i| i.width),
            doc.image.as_ref().map_or(0, |i| i.height),
        ];
        let ((), closed) = allocation::measure(|| drop(black_box(doc)));
        println!(
            "[{}, {}, {}, {shape:?}]",
            opened.allocated,
            opened.net,
            opened.net + closed.net
        );
    }
    Ok(())
}
