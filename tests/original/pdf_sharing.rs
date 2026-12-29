//! PdfViewSpec.sharingTests. The original has separate estimated drawing
//! cost and storage. Rust meters actual work and estimates retained bytes.
use super::{Kind, Matrix, Node, Path, Point, Scene, raster};
use crate::original::{Checks, image_view::blank};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn tree(depth: usize, shared: bool) -> Arc<[Node]> {
    if depth == 0 {
        let path = Path::polygon(
            &[Point::new(0., 0.), Point::new(1., 0.), Point::new(0., 1.)],
            true,
        );
        return Arc::new([Node::fill(path, [0, 0, 0, 255])]);
    }
    let a = tree(depth - 1, shared);
    let b = if shared {
        a.clone()
    } else {
        tree(depth - 1, false)
    };
    Arc::new([Node::group(a), Node::group(b)])
}
fn scene(depth: usize, shared: bool) -> Scene {
    Scene {
        nodes: tree(depth, shared),
        width: 10.,
        height: 10.,
        ..Default::default()
    }
}
pub(crate) fn run(t: &mut Checks) {
    let bomb = scene(40, true);
    let start = Instant::now();
    let measured = bomb.retained_bytes();
    let timely = start.elapsed() < Duration::from_secs(5);
    let limited =
        raster::render_limited(&bomb, 10, 10, Matrix::ID, [0; 4], &|| false, 10_000_000).unwrap();
    t.eq(
        4994,
        (timely, limited.exhausted, measured < 100000),
        (true, true, true),
    );

    let small = scene(6, true);
    let plain = scene(6, false);
    let cost = raster::original_limits::draw_cost;
    t.eq(
        4995,
        (
            cost(&small) == cost(&plain),
            small.retained_bytes() < plain.retained_bytes(),
        ),
        (true, true),
    );

    let img = Arc::new(blank(100, 100, "test"));
    let many = |shared: bool| {
        Scene::new(
            10.,
            10.,
            (0..50)
                .map(|_| {
                    let p = if shared {
                        img.clone()
                    } else {
                        Arc::new((*img).clone())
                    };
                    Node::new(Kind::Image(p, true))
                })
                .collect(),
        )
    };
    t.eq(
        4996,
        (
            many(true).retained_bytes() < 80000,
            many(false).retained_bytes() >= 2_000_000,
        ),
        (true, true),
    );
    // A group whose child list is its containing list. The immutable
    // production graph cannot own this edge, so supply it at traversal.
    let cycle = Scene::new(1., 1., vec![Node::group(vec![])]);
    let start = Instant::now();
    let bytes = cycle.measure_with(|_| &cycle.nodes);
    t.ok(4997, bytes > 0 && start.elapsed() < Duration::from_secs(5));
}
