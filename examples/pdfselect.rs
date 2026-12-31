//! Emit page selection data for the differential test in tools/pdf_selection.py.
use cmedit::{
    formats::pdf::Pdf,
    platform::fonts,
    vector::{Rect, selection},
};
use std::{
    fs,
    io::{self, BufRead},
};

fn codes(text: &str) -> String {
    text.chars()
        .map(|c| (c as u32).to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn coords(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.right(), r.bottom()]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for job in io::stdin().lock().lines() {
        let job = job?;
        let mut fields = job.split_whitespace();
        let path = fields.next().ok_or("missing PDF path")?;
        let pdf = Pdf::open(fs::read(path)?)?;
        let page = fonts::render_page(&pdf, 0, &|| false)?;
        println!("P\t{path}");
        for g in page.glyphs.iter() {
            let [x, y, u, v] = coords(g.bounds);
            println!(
                "G\t{}\t{}\t{x} {y} {u} {v} {} {}",
                g.direction(),
                codes(&g.text),
                g.baseline,
                g.axis.length()
            );
        }
        let query = fields
            .map(str::parse::<f32>)
            .collect::<Result<Vec<_>, _>>()?;
        let (regions, rest) = query.as_chunks::<4>();
        if !rest.is_empty() {
            return Err("incomplete PDF rectangle".into());
        }
        for &[x, y, u, v] in regions {
            let region = Rect::new(x.min(u), y.min(v), (u - x).abs(), (v - y).abs());
            let (text, boxes) = selection::text_in(&page.glyphs, region);
            let rects = boxes
                .into_iter()
                .flat_map(coords)
                .map(|v| v.to_string())
                .collect::<Vec<_>>();
            println!("S\t{}\t{}", codes(&text), rects.join(" "));
        }
    }
    Ok(())
}
