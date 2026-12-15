//! Exercise the production layer allocator with explicit room and fuel.
//! Rust stores RGBA8, so charge four bytes per live pixel. The additional
//! 12 KB for resampling is independent of the canvas representation.
use super::{Context, Output, blank, layer_room};
use crate::{
    original::Checks,
    vector::{Brush, Group, Kind, Matrix, Node, Path, Pixel, Point, Rect, Scene, render},
};
const PIXEL: usize = size_of::<Pixel>();
const BLACK: Pixel = [0, 0, 0, 255];
const RED: Pixel = [255, 0, 0, 255];

struct Usage {
    spent: u64,
    out: Output,
    peak: usize,
    commands: usize,
}
fn draw(w: usize, h: usize, items: &[Node], extra: usize, fuel: u64) -> Usage {
    let mut image = blank(w, h, [0; 4]);
    let room = extra / PIXEL;
    let mut cx = Context {
        stop: &|| false,
        room,
        remaining: room,
        fuel,
        skipped: 0,
        commands: 0,
        scan: Default::default(),
        glyphs: Default::default(),
    };
    let exhausted = !cx.draw(&mut image, items, Matrix::ID, 0);
    Usage {
        spent: fuel - cx.fuel,
        out: Output {
            image,
            exhausted,
            skipped: cx.skipped,
        },
        peak: (w * h + room - cx.remaining) * PIXEL,
        commands: cx.commands,
    }
}
fn tiles(n: usize) -> Vec<Node> {
    (0..n)
        .map(|_| {
            Node::fill(
                square(40.),
                Brush::Pattern {
                    transform: Matrix::ID,
                    tile: Rect::new(0., 0., 9., 9.),
                    items: [Node::fill(
                        Path::ellipse(Point::new(4.5, 4.5), 3., 3.),
                        [0, 0, 255, 255],
                    )]
                    .into(),
                },
            )
        })
        .collect()
}
fn square(w: f32) -> Path {
    Path::rect(Rect::new(0., 0., w, w))
}
fn masked(child: Node, mask: Node) -> Node {
    Node::new(Kind::Group(Group {
        children: [child].into(),
        mask: Some(([mask].into(), false)),
        ..Default::default()
    }))
}
pub(in crate::vector) fn run(t: &mut Checks) {
    super::glyph::original_keys::run(t);
    let mut items = tiles(40);
    items.push(masked(
        Node::fill(square(40.), RED),
        masked(
            Node::fill(square(30.), BLACK),
            Node::fill(square(40.), BLACK),
        ),
    ));
    let canvas = 40 * 40 * PIXEL;
    let usage = draw(40, 40, &items, 200000 - canvas, 120000000);
    t.ok(
        4246,
        (canvas..=200000).contains(&usage.peak) && usage.peak > canvas,
    );
    let usage = draw(40, 40, &tiles(400), 400000 - canvas, 120000000);
    t.ok(
        4247,
        usage.peak <= 400000
            && usage.out.skipped == 0
            && usage.out.image.pixels[4 * 40 + 4][3] == 255,
    );
    let group = Node::group([
        Node::fill(square(40.), BLACK),
        Node::fill(Path::rect(Rect::new(1., 1., 5., 5.)), BLACK),
    ])
    .alpha(0.5);
    let r = draw(40, 40, &vec![group; 600], 0, 400000);
    t.eq(4248, (r.out.skipped > 0, r.out.exhausted), (true, true));
    let too_big = render(
        &Scene::new(1., 1., vec![]),
        5000,
        4000,
        Matrix::ID,
        [0; 4],
        &|| false,
    )
    .is_err();
    let cap = |side| (side * side + layer_room(side, side)) * PIXEL;
    t.eq(
        4249,
        (too_big, [100, 1000, 4000].map(cap)),
        (true, [16 * 1024 * 1024, 48_000_000, 512 * 1024 * 1024]),
    );
    let mut checker = blank(1200, 900, BLACK);
    for (i, p) in checker.pixels.iter_mut().enumerate() {
        if (i + i / 1200) % 2 == 0 {
            *p = [255; 4];
        }
    }
    let big = Node::image(checker.into(), Rect::new(0., 0., 40., 30.));
    let r = draw(40, 30, &[big], 12000, 120000000);
    t.ok(
        4252,
        r.out.skipped == 0
            && r.peak <= 40 * 30 * PIXEL + 12000
            && [(0, 0), (20, 15), (39, 29)].iter().all(|&(x, y)| {
                let c = r.out.image.pixels[y * 40 + x];
                c[0].abs_diff(128) <= 1 && c[3] == 255
            }),
    );
    let grey = Node::image(
        blank(400, 400, [90, 90, 90, 255]).into(),
        Rect::new(0., 0., 20., 20.),
    );
    let dropped = draw(20, 20, &[grey], 0, 120000000);
    t.eq(
        4253,
        (
            dropped.out.skipped,
            dropped
                .out
                .warning()
                .is_some_and(|s| s.contains("not drawn")),
        ),
        (1, true),
    );
    let items = (0..100)
        .map(|i| {
            Node::fill(
                Path::rect(Rect::new((i % 10 * 4) as f32, (i / 10 * 4) as f32, 4., 4.)),
                BLACK,
            )
        })
        .collect::<Vec<_>>();
    let low = draw(40, 40, &items, layer_room(40, 40) * PIXEL, 600);
    let high = draw(40, 40, &items, layer_room(40, 40) * PIXEL, 120000000);
    let ink = low
        .out
        .image
        .pixels
        .iter()
        .map(|p| u32::from(p[3]))
        .sum::<u32>();
    t.ok(
        4265,
        low.out.exhausted
            && ink > 0
            && ink < 1600 * 255
            && !high.out.exhausted
            && low.commands < 100,
    );
}

pub(in crate::vector) fn draw_cost(sc: &Scene) -> u64 {
    draw(10, 10, &sc.nodes, 4 * 1024 * 1024, 10_000_000).spent
}
