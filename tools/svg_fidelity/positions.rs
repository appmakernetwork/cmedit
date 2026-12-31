// Geometry-only check: path length and baseline angle are independent of selected font.
use cmedit::{
    formats::svg,
    vector::{self, Kind, Matrix, Point, font},
};
use std::io::{self, BufRead};
fn first(items: &[vector::Node], base: Matrix) -> Option<Matrix> {
    items.iter().find_map(|node| {
        let m = base * node.m;
        match &node.op {
            Kind::Group(nodes) => first(&nodes.children, m),
            Kind::Fill(..) => Some(m),
            _ => None,
        }
    })
}
fn main() {
    let face = font::bundled("monospace");
    let offset = face.advance(face.glyph('H').unwrap()) * 0.5;
    for l in io::stdin().lock().lines() {
        let s = l.unwrap();
        let scene = svg::parse(s.as_bytes()).unwrap();
        if let Some(m) = first(&scene.nodes, Matrix::ID) {
            let p = m.map(Point::new(offset, 0.));
            println!("{} {} {} {}", p.x, p.y, m.0, m.1)
        } else {
            println!("none")
        }
    }
}
