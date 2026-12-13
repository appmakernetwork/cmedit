//! Raw PDF image component adapter for the upstream comparison tool.
use cmedit_rs::formats::pdf::Pdf;
use std::{fs, io::Write, path::Path};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    let out = Path::new(&args[2]);
    let doc = Pdf::open(fs::read(&args[1])?)?;
    doc.visit_images(|key, kind, inv, res| match res {
        Ok(img) => {
            let mut file = fs::File::create(out.join(format!("{key}.{kind}"))).unwrap();
            writeln!(file, "{} {}", img.width, img.height).unwrap();
            file.write_all(img.pixels.as_flattened()).unwrap();
            println!("{key} {kind} ok 0 inv={}", u8::from(inv));
        }
        Err(msg) => println!("{key} {kind} corrupt 0 {msg}"),
    });
    Ok(())
}
