//! Headless trace of displayed glyph boxes. Accepts only local fixtures.
//! Set DOCX_PNG to write the rendered pages for visual comparisons.
use cmedit_rs::{
    formats::{docx::Book, image::Encoding},
    platform::fonts,
    vector::{self, Matrix, Rect, pages::Source},
};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};
fn run(path: &Path, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let stem = path.file_stem().unwrap().to_string_lossy();
    let start = Instant::now();
    let book = Book::open(File::open(path)?, &fonts::resolve, &|| false)?;
    let elapsed = start.elapsed().as_secs_f64() * 1e3;
    let dest = output.join(stem.as_ref());
    let images = std::env::var_os("DOCX_PNG").is_some();
    if images {
        fs::create_dir_all(&dest)?
    }
    let mut words = BufWriter::new(File::create(dest.with_extension("tsv"))?);
    let mut glyphs = 0usize;
    for i in 0..book.count() {
        let page = book.render(i, &fonts::resolve, &|| false)?;
        writeln!(
            words,
            "@\t{}\t{:.3}\t{:.3}\t{}",
            i + 1,
            page.width,
            page.height,
            book.line(i)
        )?;
        for (j, r) in book.equations(i).enumerate() {
            writeln!(
                words,
                "@eq\t{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}",
                i + 1,
                j + 1,
                r.x,
                r.y,
                r.right(),
                r.bottom()
            )?;
        }
        glyphs += page.glyphs.len();
        let mut word = String::new();
        let mut bounds = Rect::default();
        let mut emit = |s: &mut String, r: Rect| -> std::io::Result<()> {
            if !s.is_empty() {
                writeln!(
                    words,
                    "{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}",
                    i + 1,
                    r.x,
                    r.right(),
                    r.y,
                    r.bottom(),
                    s
                )?;
                s.clear()
            }
            Ok(())
        };
        for g in page.glyphs.iter() {
            let r = g.bounds;
            if g.text.trim().is_empty() {
                emit(&mut word, bounds)?;
                continue;
            }
            if !word.is_empty()
                && ((r.x - bounds.right()).abs() > r.h * 0.02 || (r.y - bounds.y).abs() > r.h * 0.2)
            {
                emit(&mut word, bounds)?
            }
            bounds = if word.is_empty() { r } else { bounds.union(r) };
            word.push_str(&g.text);
        }
        emit(&mut word, bounds)?;
        if images {
            let k = 96. / 72.;
            let picture = vector::render(
                &page,
                (page.width * k - 0.001).ceil() as usize,
                (page.height * k - 0.001).ceil() as usize,
                Matrix::scale(k, k),
                [255; 4],
                &|| false,
            )?;
            let mut file = BufWriter::new(File::create(dest.join(format!("page-{}.png", i + 1)))?);
            Encoding::Png.write(&picture.image, &mut file, || false)?;
        }
    }
    println!(
        "{stem}\t{}\t{glyphs}\t{elapsed:.2}\t{}\t{}",
        book.count(),
        book.retained(),
        book.warnings.join(", ")
    );
    Ok(())
}
fn main() {
    let mut args = std::env::args_os().skip(1);
    let output = args.next().expect("docxcheck output inputs...");
    fs::create_dir_all(&output).unwrap();
    for file in args {
        if let Err(err) = run(Path::new(&file), Path::new(&output)) {
            println!(
                "{}\tERROR\t{err}",
                Path::new(&file).file_stem().unwrap().to_string_lossy()
            )
        }
    }
}
