//! Headless trace of displayed glyph boxes. Accepts only local fixtures.
//! Set DOCX_PNG to write the rendered pages for visual comparisons.
use cmedit_rs::{
    formats::{
        docx::{Book, Placement},
        image::Encoding,
    },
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
    if std::env::var_os("DOCX_LAYOUT_ONLY").is_some() {
        println!(
            "{stem}\t{}\t{elapsed:.3}\t{}",
            book.count(),
            book.retained()
        );
        return Ok(());
    }
    let dest = output.join(stem.as_ref());
    let images = std::env::var_os("DOCX_PNG").is_some();
    let validate = std::env::var_os("DOCX_VALIDATE_ONLY").is_some();
    if images {
        fs::create_dir_all(&dest)?
    }
    let mut words = BufWriter::new(File::create(dest.with_extension("tsv"))?);
    let mut selection = BufWriter::new(File::create(dest.with_extension("glyphs"))?);
    let mut copied = BufWriter::new(File::create(dest.with_extension("copy"))?);
    let mut glyphs = 0usize;
    for i in 0..book.count() {
        if validate {
            glyphs += book.render(i, &fonts::resolve, &|| false)?.glyphs.len();
            continue;
        }
        let mut placed = Vec::new();
        let page = book.render_page(
            i,
            &fonts::resolve,
            &|| false,
            Some(&mut |item| placed.push(item)),
        )?;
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
        if images || std::env::var_os("DOCX_COPY").is_some() {
            for (j, (x, y, u, v)) in [
                (0., 0., 1., 1.),
                (0., 0., 0.5, 1.),
                (0.5, 0., 1., 1.),
                (0., 0., 1., 0.25),
                (0.18, 0.32, 0.85, 0.72),
                (0.05, 0.88, 0.95, 1.),
            ]
            .into_iter()
            .enumerate()
            {
                let a = Rect::new(
                    x * page.width,
                    y * page.height,
                    (u - x) * page.width,
                    (v - y) * page.height,
                );
                let (text, boxes) = vector::selection::text_in(&page.glyphs, a);
                write!(copied, "{}\t{j}\t", i + 1)?;
                for (k, c) in text.chars().enumerate() {
                    if k > 0 {
                        write!(copied, ",")?
                    }
                    write!(copied, "{}", c as u32)?;
                }
                write!(copied, "\t")?;
                for (k, b) in boxes.iter().enumerate() {
                    if k > 0 {
                        write!(copied, ",")?;
                    }
                    write!(
                        copied,
                        "{:.3},{:.3},{:.3},{:.3}",
                        b.x,
                        b.y,
                        b.right(),
                        b.bottom()
                    )?;
                }
                writeln!(copied)?;
            }
        }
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
            let dir = g.direction();
            write!(selection, "{}\t{dir}\t", i + 1)?;
            for (i, c) in g.text.chars().enumerate() {
                if i > 0 {
                    write!(selection, ",")?;
                }
                write!(selection, "{}", c as u32)?;
            }
            writeln!(
                selection,
                "\t{:.3}\t{:.3}\t{:.3}\t{:.3}",
                r.x,
                r.right(),
                r.y,
                r.bottom()
            )?;
        }
        // Match DocLayoutCheck's word definition independently of the
        // selection trace. Leaders count as printed text. A subscript
        // belongs to its line, and turned words use their rotated line band.
        let mut previous: Option<Placement> = None;
        for g in placed {
            let horizontal = g.axis.x > 0. && g.axis.y.abs() < 0.0001;
            let r = if horizontal { g.font_box } else { g.line_box };
            if g.ch.is_whitespace() {
                emit(&mut word, bounds)?;
                previous = None;
                continue;
            }
            if let Some(last) = previous {
                let a = last.line_box;
                let b = g.line_box;
                let along = if g.axis.x.abs() >= g.axis.y.abs() {
                    if g.axis.x >= 0. {
                        b.x - a.right()
                    } else {
                        a.x - b.right()
                    }
                } else if g.axis.y >= 0. {
                    b.y - a.bottom()
                } else {
                    a.y - b.bottom()
                };
                let same_band = if g.axis.x.abs() >= g.axis.y.abs() {
                    (b.y - a.y).abs() < 0.001 && (b.h - a.h).abs() < 0.001
                } else {
                    (b.x - a.x).abs() < 0.001 && (b.w - a.w).abs() < 0.001
                };
                if g.axis != last.axis
                    || !same_band
                    || along > last.size * 0.02
                    || along < -last.size
                {
                    emit(&mut word, bounds)?;
                }
            }
            bounds = if word.is_empty() { r } else { bounds.union(r) };
            word.push(g.ch);
            previous = Some(g);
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
    selection.flush()?;
    copied.flush()?;
    words.flush()?;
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
