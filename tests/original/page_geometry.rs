//! PageStripSpec geometry. The 600px reference viewport ends halfway
//! through a terminal cell. Pass that extent separately from the 16px gap.
use super::{
    Arc, BTreeMap, Grid, Image, Job, Key, Offset, Pages, Plan, Point, Protocol, Rect, Scene, Sheet,
    Source,
};
use crate::{
    original::Checks,
    vector::{Node, Path, font},
};
struct Paper(usize, f32, f32);
impl Source for Paper {
    fn count(&self) -> usize {
        self.0
    }
    fn size(&self, page: usize) -> Option<Rect> {
        (page < self.0).then(|| Rect::new(0., 0., self.1, self.2))
    }
    fn name(&self) -> &'static str {
        "PDF"
    }
    fn render(
        &self,
        n: usize,
        _: &font::Resolver<'_>,
        _: &dyn Fn() -> bool,
    ) -> Result<Scene, &'static str> {
        let r = self.size(n).ok_or("Bad page")?;
        Ok(Scene::new(
            r.w,
            r.h,
            if n == 0 {
                vec![Node::fill(Path::rect(r), [255, 0, 0, 255])]
            } else {
                vec![]
            },
        ))
    }
}
const GRID: Grid = Grid {
    w: 100,
    h: 38,
    cw: 8,
    ch: 16,
};
fn geometry(t: &mut Checks) {
    let mut p = Pages::new(Arc::new(Paper(5, 612., 792.)), 0, false, true, false);
    let offset = |y: f32| Offset {
        y: y / 800.,
        ..Default::default()
    };
    let pieces = |p: &Pages, y: f32| {
        Plan {
            grid: GRID,
            offset: offset(y),
            page: 0,
            protocol: Some(Protocol::Kitty),
        }
        .visible_in(&*p.source, 600.)
    };
    let visible = |p: &Pages, y| {
        pieces(p, y)
            .into_iter()
            .map(|(i, r)| (i + 1, r.y as i32, r.h as i32))
            .collect::<Vec<_>>()
    };
    t.eq(5206, p.offset.width(GRID), 800.);
    t.eq(5207, super::height(&*p.source, 0, 800.), 1035.);
    t.eq(5208, visible(&p, 0.), [(1, 0, 1035)]);
    let shift = |p: &Pages, page: usize, y: f32, dy: f32, limit| {
        let delta = offset(y).shift(GRID, Point::new(0., dy), Point::default(), 1.);
        let (i, o) = delta.normalized_in(p, GRID, page - 1, limit);
        (i + 1, (o.y * 800.).round() as i32)
    };
    let a = shift(&p, 1, 0., 1000., 600.);
    t.eq(5209, a, (1, 1000));
    t.eq(
        5210,
        visible(&p, a.1 as f32),
        [(1, -1000, 1035), (2, 51, 1035)],
    );
    for (id, page, from, by, want) in [
        (5211, 1, 0., 1040., (1, 1040)),
        (5212, 1, 0., 1060., (2, 9)),
        (5213, 2, 9., -20., (1, 1040)),
        (5214, 1, 10., -50., (1, 0)),
        (5215, 5, 1035., 0., (5, 435)),
        (5216, 1, 0., 99999., (5, 435)),
    ] {
        t.eq(id, shift(&p, page, from, by, 600.), want);
    }
    t.eq(5217, shift(&p, 5, 1035., 0., 99999.), (1, 0));
    // The normalized top edge can still belong to the previous page.
    // Use the current-page query used by status and navigation.
    t.eq(
        5218,
        [800., 700.].map(|y| {
            Plan {
                grid: GRID,
                offset: offset(y),
                protocol: None,
                page: 0,
            }
            .current(&*p.source, 600.)
                + 1
        }),
        [2, 1],
    );
    p.index = 2;
    p.offset = offset(500.);
    let (_, _, fraction) = p.offset.scroll_extent(&p, GRID);
    let (page, back) = p.offset.scroll_to(&p, GRID, fraction);
    t.ok(5219, page == 2 && (back.y * 800. - 500.).abs() < 1.);
    p.index = 0;
    for (id, r, want) in [
        (5220, Rect::new(100., 10., 200., 90.), vec![1, 2]),
        (5221, Rect::new(100., 36., 200., 14.), vec![]),
    ] {
        p.pending.clear();
        p.queue_regions(pieces(&p, 1000.), r);
        t.eq(
            id,
            p.pending.iter().map(|r| r.page + 1).collect::<Vec<_>>(),
            want,
        );
    }
    let pt = Point::new(400., 300.);
    let place = pieces(&p, 1000.).into_iter().find(|(_, r)| r.contains(pt));
    t.ok(
        5222,
        place.is_some_and(|(i, r)| {
            let b = p.source.size(i).unwrap();
            let on_page = r.fit(b, "none").map(pt);
            let screen = b.fit(r, "none").map(on_page);
            i == 1 && (screen.x - 400.).abs() < 1e-6 && (screen.y - 300.).abs() < 1e-6
        }),
    );
    let column = |zoom: f32, x: f32| {
        let moved = Offset {
            zoom,
            ..Default::default()
        }
        .shift(GRID, Point::new(x, 0.), Point::default(), 1.);
        Plan {
            grid: GRID,
            offset: moved,
            page: 0,
            protocol: None,
        }
        .visible_in(&*p.source, 600.)[0]
            .1
    };
    t.eq(
        5223,
        (
            column(2., 0.).w - 800.,
            column(2., 300.).x,
            column(2., 5000.).x,
        ),
        (800., -300., -800.),
    );
    t.eq(5224, column(0.5, 0.).x, 200.);
    // A 1x1 cell gives two half-block samples per physical pixel.
    let half = paint(800, 1100, 1, None, 1., 0.);
    t.eq(5225, half.rendered[0].2, 2071);
}
fn paint(
    w: usize,
    height: usize,
    cell: usize,
    protocol: Option<Protocol>,
    zoom: f32,
    pan: f32,
) -> Sheet {
    let grid = Grid {
        w,
        h: height,
        cw: 1,
        ch: cell,
    };
    let offset = Offset {
        x: pan / (w as f32 * zoom),
        y: 0.,
        zoom,
    };
    let plan = Plan {
        grid,
        protocol,
        offset,
        page: 7,
    };
    Job {
        plan,
        source: Arc::new(Paper(8, 612., 792.)),
        scenes: BTreeMap::new(),
        reuse: vec![],
    }
    .paint(&|_, _, _| None, &|| false)
    .unwrap()
    .sheet
}
fn tiles(t: &mut Checks) {
    let kitty = Some(Protocol::Kitty);
    let visible = paint(800, 600, 1, kitty, 1., 0.).rendered;
    t.eq(
        5226,
        visible
            .iter()
            .map(|(k, _, h)| (k.y, *h))
            .collect::<Vec<_>>(),
        [(0, 256), (256, 256), (512, 256)],
    );
    t.ok(
        5227,
        !visible.is_empty()
            && visible
                .iter()
                .all(|(k, w, _)| k.x == 0 && *w == 800 && k.page == 7),
    );
    let heights = |keys: Vec<(Key, usize, usize)>| keys.iter().map(|v| v.2).collect::<Vec<_>>();
    t.eq(
        5228,
        heights(paint(800, 2000, 1, kitty, 1., 0.).rendered),
        [256, 256, 256, 256, 11],
    );
    t.eq(
        5229,
        heights(paint(800, 300, 2, None, 1., 0.).rendered),
        [1035],
    );
    let wide = paint(800, 100, 1, kitty, 2., 300.).rendered;
    t.eq(
        5230,
        wide.iter().map(|(k, w, _)| (k.x, *w)).collect::<Vec<_>>(),
        [(0, 1024), (1024, 576)],
    );
    t.eq(
        5231,
        paint(800, 100, 1, kitty, 2., 0.).rendered,
        wide[..1].to_vec(),
    );
}
fn tiny(desk: Option<crate::vector::Pixel>) -> (Vec<i32>, Image) {
    let plan = Plan {
        grid: Grid {
            w: 8,
            h: 10,
            cw: 1,
            ch: 1,
        },
        protocol: Some(Protocol::Sixel),
        offset: Offset::default(),
        page: 0,
    };
    let source = Arc::new(Paper(2, 8., 2.));
    let tops = plan
        .visible(&*source)
        .iter()
        .map(|(_, r)| r.y as i32)
        .collect();
    // The second scene exceeds this frame's admission budget and has no
    // available bitmap. Keep the first page and the missing band distinct.
    let scenes = BTreeMap::from([(1, (Arc::new(Scene::new(8., 2., vec![])), 97 * 1024 * 1024))]);
    let result = Job {
        plan,
        source,
        scenes,
        reuse: vec![],
    }
    .paint_with_desk(&|_, _, _| None, &|| false, desk)
    .unwrap();
    assert!(result.partial);
    (tops, result.sheet.composite.unwrap())
}
pub(crate) fn run(t: &mut Checks) {
    geometry(t);
    tiles(t);
    // PageStripSpec uses distinct desk and transparent composites.
    let (_, desk) = tiny(Some([1, 2, 3, 255]));
    t.eq(5232, desk.pixels[16], [1, 2, 3, 255]);
    let (tops, img) = tiny(None);
    t.eq(5233, tops, [0, 3]);
    t.eq(5234, img.pixels[9], [255, 0, 0, 255]);
    t.eq(5235, img.pixels[17], [0; 4]);
    t.eq(5236, img.pixels[25], [238, 238, 236, 255]);
    crate::render::original_page_marks::check(t, img);
}

pub(crate) fn whole_page_keys(sheet: &Sheet) -> bool {
    let mut pages = std::collections::BTreeSet::new();
    !sheet.rendered.is_empty()
        && sheet
            .rendered
            .iter()
            .all(|(k, _, _)| k.y == 0 && pages.insert(k.page))
}
