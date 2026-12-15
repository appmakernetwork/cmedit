//! PageStripSpec. The page fixture and initial window are exactly those
//! of PdfViewSpec. Use the full driver whenever a check requires tiles.
use super::*;
use crate::{
    render::{
        original_frames::pointer as shape, original_page_marks::highlights,
        original_wire::image_placed,
    },
    vector::{
        Point,
        pages::Gesture,
        strip::{Band, Sheet, original_page_geometry::whole_page_keys},
    },
};
fn open_strip(gfx: bool) -> Editor {
    open_n(
        5,
        Config {
            pdf_view: PageMode::Page,
            page_width: true,
            ..Default::default()
        },
        gfx,
    )
}
fn ready(gfx: bool) -> Editor {
    let mut e = open_strip(gfx);
    paint(&mut e);
    e
}
fn paint(e: &mut Editor) {
    super::super::original_svg_view::settle(e, &mut Driver::default())
}
fn sheet(e: &Editor) -> &Sheet {
    pages(e).sheet.as_deref().unwrap()
}
fn row_delta(e: &Editor) -> f32 {
    pages(e).offset.y * 800.
}
fn matches_any(a: &[Band], b: &[Band]) -> bool {
    a.iter().any(|p| b.iter().any(|q| p.key == q.key))
}
fn model(t: &mut Checks) {
    let mut s = open_strip(true);
    t.ok(5241, on(&s) && pages(&s).width);
    t.ok(
        5242,
        parse_request(&s).is_none() && cells(&s).is_none() && s.overlay_image().is_none(),
    );
    t.eq(
        5243,
        request(&s).and_then(|r| r.strip).map(|p| p.page + 1),
        Some(1),
    );
    t.ok(5244, view(&s).scene.is_none() && pages(&s).sheet.is_none());
    paint(&mut s);
    let tiles = sheet(&s).bands.clone();
    t.ok(
        5245,
        request(&s).is_none()
            && !tiles.is_empty()
            && tiles.iter().all(|b| !b.image.pixels.is_empty()),
    );
    t.ok(5246, s.status_right().contains("Width 100%"));
    t.ok(5247, s.vertical_bar(s.layout()).is_some());
    s.update(nav(Nav::Down));
    t.eq(5248, (current(&s), row_delta(&s).round() as usize), (1, 32));
    // The reused tile must actually survive the worker round trip.
    paint(&mut s);
    t.ok(
        5250,
        tiles.iter().any(|a| {
            sheet(&s)
                .bands
                .iter()
                .any(|b| a.key == b.key && Arc::ptr_eq(&a.image, &b.image))
        }),
    );
    let mut multi = open_strip(true);
    keys(&mut multi, std::iter::repeat_n(nav(Nav::PageDown), 3));
    t.ok(5249, current(&multi) >= 2);

    let mut jump = ready(true);
    jump.update(Key::Char(']'));
    t.eq(5251, (current(&jump), pages(&jump).offset.y), (2, 0.));
    jump.update(Key::Char('w'));
    t.ok(
        5259,
        on(&jump) && !pages(&jump).width && current(&jump) == 2,
    );
    t.ok(5260, parse_request(&jump).is_none());
    jump.update(Key::Char('w'));
    t.ok(5261, pages(&jump).width && current(&jump) == 2);
    let mut end = open_strip(true);
    end.update(nav(Nav::End));
    t.eq(5252, current(&end), 5);
    let mut go = open_strip(true);
    goto(&mut go, 4);
    t.eq(5253, current(&go), 4);
    let mut wheel = open_strip(true);
    wheel.update(pointer(10, 10, Button::WheelDown, false, false, false));
    t.ok(5254, (row_delta(&wheel) - 48.).abs() < 0.5);
    let mut zoom = ready(true);
    let tiles = sheet(&zoom).bands.clone();
    zoom.update(Key::Char('+'));
    t.ok(
        5255,
        pages(&zoom).offset.zoom > 1. && zoom.status_right().contains("Width 125%"),
    );
    t.ok(
        5256,
        pages(&zoom)
            .sheet
            .as_ref()
            .is_none_or(|s| !matches_any(&tiles, &s.bands)),
    );
    let pan = pages(&zoom).offset.x;
    zoom.update(nav(Nav::Right));
    t.ok(5257, pages(&zoom).offset.x > pan);
    zoom.update(Key::Char('0'));
    t.eq(5258, pages(&zoom).offset.zoom, 1.);
    let mut bar = open_strip(true);
    let l = bar.layout();
    bar.update(pointer(
        l.cols - 1,
        l.top + l.view.height - 1,
        Button::Left,
        true,
        false,
        false,
    ));
    t.eq(5262, current(&bar), 5);
    let mut c = ready(false);
    t.ok(
        5263,
        !sheet(&c).cells.pixels.is_empty() && c.image_protocol().is_none(),
    );
    t.ok(5264, whole_page_keys(sheet(&c)));
    c.update(nav(Nav::PageDown));
    paint(&mut c);
    let l = c.layout();
    let display = screen(&c);
    let blank = (0..=30).any(|y| {
        (0..10)
            .all(|x| display.cells[(l.top + y) * display.cols + l.left + x] == Default::default())
    });
    t.ok(5265, blank);
}
fn down(x: usize, y: usize) -> Key {
    pointer(x, y, Button::Left, true, false, false)
}
fn drag(x: usize, y: usize) -> Key {
    pointer(x, y, Button::Left, true, true, false)
}
fn release(x: usize, y: usize) -> Key {
    pointer(x, y, Button::Left, false, false, false)
}
fn selection(t: &mut Checks) {
    let mut e = ready(true);
    e.update(Key::Char('s'));
    t.ok(5266, pages(&e).select);
    t.ok(5267, e.status_right().contains("Select"));
    let l = e.layout();
    let (x0, y0, x1, y1) = (l.left + 5, l.top + 3, l.left + 60, l.top + 7);
    keys(&mut e, [down(x0, y0), drag(x1, y1)]);
    t.ok(5268, matches!(pages(&e).gesture, Gesture::Box(..)));
    t.ok(5269, pages(&e).selection.text.contains("This is page 1"));
    t.ok(5270, highlights(&e).1 > 0);
    e.update(release(x1, y1));
    t.ok(
        5271,
        pages(&e).gesture == Gesture::None && !pages(&e).selection.text.is_empty(),
    );
    t.ok(5272, highlights(&e).0 > 0);
    let copied = e.update(Key::Ctrl('c'));
    t.ok(
        5273,
        copied.iter().any(|x| matches!(x, Effect::Copy)) && e.clipboard.contains("This is page 1"),
    );
    t.ok(5274, e.status.contains("Copied"));
    e.update(Key::Esc);
    t.ok(
        5275,
        pages(&e).selection.text.is_empty() && pages(&e).selection.boxes.is_empty(),
    );
    e.update(Key::Ctrl('a'));
    t.ok(
        5276,
        pages(&e).selection.text.contains("Body line 39 of page 1"),
    );

    let mut zoom = ready(true);
    keys(&mut zoom, [down(x0, y0), drag(x1, y1), release(x1, y1)]);
    t.ok(5277, pages(&zoom).offset.zoom > 1.5);
    keys(&mut zoom, [down(10, 10), release(10, 10)]);
    t.eq(5278, pages(&zoom).offset.zoom, 1.);
    let mut fitted = ready(true);
    keys(&mut fitted, [Key::Char('s'), Key::Char('w')]);
    let to = (l.left + 99, l.top + 30);
    keys(
        &mut fitted,
        [
            down(l.left + 1, l.top + 1),
            drag(to.0, to.1),
            release(to.0, to.1),
        ],
    );
    t.ok(5279, pages(&fitted).selection.text.contains("Body line"));
    fitted.update(Key::Char('s'));
    painted(&mut Driver::default(), &mut fitted);
    keys(&mut fitted, [down(5, 5), drag(30, 15)]);
    t.ok(
        5280,
        matches!(pages(&fitted).gesture, Gesture::Box(..)) && image_placed(&fitted),
    );
}
pub(super) fn run(t: &mut Checks) {
    model(t);
    selection(t);
    pointers(t);
    crop_shape(t);
    config(t);
}

fn pointers(t: &mut Checks) {
    let mut e = ready(true);
    let l = e.layout();
    let (x, y) = (l.left + 20, l.top + 10);
    let hover = |e: &mut Editor, ctrl| {
        e.update(pointer(x, y, Button::None, true, true, ctrl));
        shape(e)
    };
    t.eq(5281, hover(&mut e, false), "crosshair");
    e.update(Key::Char('s'));
    t.eq(5282, hover(&mut e, false), "text");
    e.update(Key::Char('s'));
    let mut f = ready(true);
    f.update(Key::Char('w'));
    let initial = hover(&mut f, false);
    f.update(Key::Char('s'));
    t.eq(5283, [initial, hover(&mut f, false)], ["crosshair", "text"]);
    f.update(Key::Char('s'));
    t.eq(5284, hover(&mut e, true), "grab");
    t.eq(5285, hover(&mut f, true), "crosshair");
    e.update(pointer(x, y, Button::Left, true, false, true));
    t.ok(
        5286,
        matches!(pages(&e).gesture, Gesture::Pan(_)) && shape(&e) == "grabbing",
    );
    e.update(pointer(x, y - 3, Button::Left, true, true, true));
    t.ok(5287, current(&e) == 1 && (row_delta(&e) - 48.).abs() < 0.5);
    t.ok(
        5288,
        !matches!(pages(&e).gesture, Gesture::Box(..))
            && pages(&e).selection.boxes.is_empty()
            && pages(&e).offset.zoom == 1.,
    );
    e.update(pointer(x, y - 3, Button::Left, false, false, true));
    t.ok(5289, pages(&e).gesture == Gesture::None);
    f.update(Key::Char('+'));
    let before = crop(&f);
    keys(
        &mut f,
        [
            pointer(x, y, Button::Middle, true, false, false),
            pointer(x, y - 5, Button::Middle, true, true, false),
        ],
    );
    t.ok(5290, crop(&f).y > before.y);
    hover(&mut f, false);
    t.ok(5291, pages(&f).gesture == Gesture::None);
}
fn crop_shape(t: &mut Checks) {
    let mut e = ready(true);
    e.update(Key::Char('w'));
    let l = e.layout();
    let grid = e.vector_grid();
    let full = view(&e).page_rect(grid).unwrap();
    let extent = scene(&e).view_box();
    let a = (l.left + 48, l.top + 5);
    let b = (l.left + 52, l.top + 30);
    keys(&mut e, [down(a.0, a.1), drag(b.0, b.1)]);
    let box_ = match pages(&e).gesture {
        Gesture::Box(p, q) => Rect::points([p, q]).unwrap().map(full.fit(extent, "none")),
        _ => panic!("expected drag box"),
    };
    e.update(release(b.0, b.1));
    let c = crop(&e);
    let ratio = l.view.width as f32 / (2. * l.view.height as f32);
    t.ok(
        5292,
        (c.w / c.h - ratio).abs() / ratio < 0.05 || (c.w - extent.w).abs() < 0.001,
    );
    // The old integer crop allowed one virtual unit of vertical slop.
    let unit = extent.w.max(extent.h) / (1 << 24) as f32;
    let upper = Point::new(box_.x, box_.y + unit);
    t.ok(
        5293,
        c.x <= upper.x
            && c.right() >= box_.right()
            && c.y <= upper.y
            && c.bottom() >= box_.bottom() - unit,
    );
    let (origin, size) = view(&e).geometry(grid).unwrap().viewport();
    let inside = |x: f32, full: f32, shown: usize| {
        if full <= shown as f32 {
            x == (full - shown as f32) * 0.5
        } else {
            x >= 0. && x <= full - shown as f32
        }
    };
    t.ok(
        5294,
        inside(origin.x, size.x, grid.w * grid.cw) && inside(origin.y, size.y, grid.h * grid.ch),
    );
}
fn config(t: &mut Checks) {
    let width = parse_cfg("pdf-fit", "width").0;
    t.ok(5295, width.page_width);
    t.ok(5296, parse_cfg("pdf-drag", "select").0.page_select);
    t.eq(5297, parse_cfg("pdf-fit", "both").1.len(), 1);
    let def = Config::default();
    t.ok(5298, !def.page_width && !def.page_select);
    t.ok(5299, reread(&width).page_width);
    t.ok(
        5300,
        options("pdf-fit")[1].page_width && options("pdf-drag")[1].page_select,
    );
}
