//! Repeatable, display-independent stroke measurement. Time includes queue,
//! immutable worker, publication and history. Excludes image setup and hash.
use cmedit_rs::{
    formats::image::{Image, Mode},
    picture::{Picture, Point, Shape, Style, Tool, Work},
};
use std::{sync::Arc, time::Instant};

fn main() {
    let scenario = std::env::args().nth(1).unwrap_or_else(|| "dots".into());
    let (w, h) = (4000, 3000);
    let mut base = Arc::new(Image {
        width: w,
        height: h,
        mode: Mode::Auto,
        kind: "RGBA",
        zoom: 0,
        x: 0,
        y: 0,
        pixels: (0..w * h)
            .map(|i| [(i % w) as u8, (i / w) as u8, (i % 239) as u8, 255])
            .collect(),
    });
    let mut p = Picture::default();
    p.brush = 36;
    p.source = Some(Point::new(246.5, 220.5));
    let point = |index: usize| Point::new((1000 + 120 * index) as f32 + 0.5, 1500.5);
    let work = 12;
    match scenario.as_str() {
        "dots" => {
            for i in 0..work {
                let style = Style {
                    width: 8.,
                    ..Default::default()
                };
                p.place(Shape::new(Tool::Pen, style, point(i)));
            }
        }
        "outlines" => {
            for i in 0..8 {
                let a = 10. + i as f32 * 20.;
                let mut s = Shape::new(Tool::Rect, Style::default(), Point::new(a, a));
                s.extend(Point::new(w as f32 - a, h as f32 - a));
                p.place(s);
            }
        }
        "plain" => {}
        _ => panic!("expected dots, outlines or plain"),
    }
    let mut elapsed = vec![];
    for i in 0..work {
        let s = Shape::new(Tool::Clone, p.style, point(i));
        let start = Instant::now();
        p.queue_stroke(s).unwrap();
        let result = p.plan(1, base.clone(), Work::Stroke).run(|| false).unwrap();
        p.land(Arc::make_mut(&mut base), result);
        elapsed.push(start.elapsed().as_nanos() as u64);
    }
    let hash = base
        .pixels
        .as_flattened()
        .iter()
        .fold(14695981039346656037_u64, |h, b| {
            (h ^ *b as u64).wrapping_mul(1099511628211)
        });
    let total = elapsed.iter().sum::<u64>() as f64 * 1e-6;
    elapsed.sort_unstable();
    let median = (elapsed[5] + elapsed[6]) as f64 * 0.5e-6;
    println!(
        "{scenario} 12MP {work} strokes {total:.3}ms median {median:.3}ms steps {} vectors {} base {hash}",
        p.depth().0,
        p.layers.len()
    );
}
