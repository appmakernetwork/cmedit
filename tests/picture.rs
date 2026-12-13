use cmedit_rs::{
    config::Config,
    dialog::Kind,
    editor::{Editor, Effect},
    formats::image::{Image, Mode},
    input::Key,
    picture::{Picture, Point, Shape, Style, Tool, Turn, Work},
    render::Renderer,
};
use std::sync::Arc;

fn pattern(w: usize, h: usize) -> Image {
    Image {
        width: w,
        height: h,
        mode: Mode::Auto,
        kind: "PNG",
        zoom: 0,
        x: 0,
        y: 0,
        pixels: (0..w * h)
            .map(|i| [i as u8, (i >> 3) as u8, (i % 13) as u8, 255])
            .collect(),
    }
}
fn apply(p: &mut Picture, img: &mut Image, work: Work) {
    let product = p
        .plan(1, Arc::new(img.clone()), work)
        .run(|| false)
        .unwrap();
    p.land(img, product);
}
fn shape(tool: Tool, a: (f32, f32), b: (f32, f32)) -> Shape {
    let mut s = Shape::new(tool, Style::default(), Point::new(a.0, a.1));
    s.extend(Point::new(b.0, b.1));
    s
}
#[test]
fn lossless_turns_roundtrip_through_saved_marker_and_redo() {
    for turn in [
        Turn::Right,
        Turn::Left,
        Turn::Horizontal,
        Turn::Vertical,
        Turn::Half,
    ] {
        let mut p = Picture::default();
        let mut img = pattern(6, 9);
        let src = img.clone();
        apply(&mut p, &mut img, Work::Rotate(turn));
        assert!(p.modified());
        assert_ne!(src.pixels, img.pixels);
        let rotated = img.clone();
        p.saved();
        assert_eq!(p.pending_turn(false), Some(turn.inverse()));
        p.undo(&mut img, false);
        assert!(p.modified());
        assert_eq!(img.pixels, src.pixels);
        p.undo(&mut img, true);
        assert_eq!(img.pixels, rotated.pixels);
        assert!(!p.modified());
    }
}
#[test]
fn bounded_history_distinguishes_cheap_turns_and_raster_snapshots() {
    let mut p = Picture::default();
    let mut img = pattern(8, 8);
    for _ in 0..2600 {
        apply(&mut p, &mut img, Work::Rotate(Turn::Right))
    }
    assert_eq!(p.depth(), (2500, 0));
    for i in 1..15 {
        apply(&mut p, &mut img, Work::Resize(8 + i, 8))
    }
    assert_eq!(p.depth(), (3, 0));
    for _ in 0..4 {
        p.undo(&mut img, false);
    }
    assert_eq!(img.width, 19);
    let result = p
        .plan(1, Arc::new(img.clone()), Work::Resize(64000, 64000))
        .run(|| false);
    assert!(result.is_err());
    p.place(shape(Tool::Line, (1., 1.), (6., 6.)));
    assert_eq!(p.depth(), (1, 0));
}
#[test]
fn retouch_patch_and_undo_preserve_distant_layers_and_prior_history() {
    let mut img = pattern(80, 60);
    let src = img.clone();
    let mut p = Picture::default();
    let mut left = shape(Tool::Rect, (5., 10.), (16., 20.));
    left.style.fill = true;
    p.place(left);
    p.place(shape(Tool::Oval, (50., 30.), (66., 48.)));
    let distant = Arc::clone(&p.layers[1]);
    p.queue_stroke(shape(Tool::Pixelate, (2., 8.), (22., 25.)))
        .unwrap();
    apply(&mut p, &mut img, Work::Stroke);
    assert_eq!(p.layers.len(), 1);
    assert!(Arc::ptr_eq(&distant, &p.layers[0]));
    let marked = p.flattened(&img);
    p.undo(&mut img, false);
    assert_eq!(p.layers.len(), 2);
    assert_eq!(img.pixels, src.pixels);
    p.undo(&mut img, true);
    assert_eq!(p.flattened(&img).pixels, marked.pixels);
    p.queue_stroke(shape(Tool::Blur, (2., 8.), (22., 25.)))
        .unwrap();
    apply(&mut p, &mut img, Work::Stroke);
    assert_ne!(p.flattened(&img).pixels, marked.pixels);
    p.undo(&mut img, false);
    assert_eq!(p.flattened(&img).pixels, marked.pixels)
}
#[test]
fn crop_keeps_pixel_centres_and_cancelled_plan_never_changes_state() {
    let mut img = pattern(32, 19);
    let orig = img.clone();
    let mut p = Picture::default();
    p.pick(Tool::Crop);
    p.draft = Some(shape(Tool::Crop, (3., 2.), (22., 17.)));
    assert!(
        p.plan(1, Arc::new(img.clone()), Work::Crop(None))
            .run(|| true)
            .is_err()
    );
    assert_eq!(p.state, 0);
    assert!(p.draft.is_some());
    apply(&mut p, &mut img, Work::Crop(None));
    assert_eq!((img.width, img.height), (19, 15));
    for y in 0..15 {
        assert_eq!(
            &img.pixels[y * 19..y * 19 + 19],
            &orig.pixels[(y + 2) * 32 + 3..(y + 2) * 32 + 22]
        );
    }
    p.undo(&mut img, false);
    assert!(!p.modified());
    assert_eq!(img.pixels, orig.pixels)
}
fn editor() -> Editor {
    let mut e = Editor::new(40, 120, Config::default());
    let d = e.doc_mut();
    d.readonly = true;
    d.path = Some("photo.png".into());
    d.image = Some(pattern(80, 48).into());
    e
}
#[test]
fn pictures_never_reach_the_text_save_or_batch_paths() {
    let mut e = editor();
    e.update(Key::Char('e'));
    assert!(!e.editing_picture());
    assert!(e.request_save(true).is_empty());
    assert_eq!(e.dialog.take().unwrap().kind, Kind::PictureSaveAs);
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.config.readonly = true;
    e.update(Key::Char('e'));
    assert!(!e.editing_picture());
    e.config.readonly = false;
    e.update(Key::Char('e'));
    assert!(e.editing_picture());
    let active = e.doc_mut().picture.as_mut().unwrap();
    active.place(shape(Tool::Line, (2., 5.), (22., 23.)));
    assert!(e.doc().modified());
    assert!(e.save_all(false).is_empty());
    assert!(e.update(Key::Ctrl('q')).is_empty());
    assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::Unsaved);
    assert!(e.submit(0).is_empty());
    assert!(matches!(
        e.dialog.as_ref().unwrap().kind,
        Kind::PictureReplace(..)
    ));
    assert_eq!(e.dialog.as_ref().unwrap().focus, 1);
    assert_eq!(
        e.submit(0),
        [Effect::PictureOut(Some(("photo.png".into(), None)))]
    );
}
#[test]
fn fenced_pointer_modes_and_zero_graphics_fallback() {
    let mut e = editor();
    let mut r = Renderer::default();
    let frame = r.frame(&e);
    assert!(!frame.contains("\x1b_G"));
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.caps.receive("[?1016;2$y");
    e.update(Key::Char('e'));
    assert!(r.frame(&e).contains("\x1b[?1016h\x1b[?1016$p"));
    assert_eq!(e.caps.pixel_mode, Some(false));
    e.update(Key::Reply("[?1016;1$y".into()));
    assert_eq!(e.caps.pixel_mode, Some(true));
    e.update(Key::CtrlShift('s'));
    assert!(r.frame(&e).contains("\x1b[?1016l\x1b[?1016$p"));
    assert_eq!(e.caps.pixel_mode, Some(true));
}

#[test]
fn clone_samples_the_original_once_and_filters_hidden_colour() {
    let mut base = pattern(48, 12);
    let row = 6 * 48;
    base.pixels[row + 2] = [255, 0, 0, 0];
    base.pixels[row + 3] = [0, 0, 255, 255];
    let mut p = Picture::default();
    p.brush = 6;
    p.source = Some(Point::new(3., 6.5));
    let mut stroke = shape(Tool::Clone, (10.5, 6.5), (35.5, 6.5));
    let mut once = base.clone();
    p.queue_stroke(stroke.clone()).unwrap();
    // Later changes to the source and brush do not alter a queued stroke.
    p.brush = 1;
    p.source_offset = None;
    p.source = None;
    apply(&mut p, &mut once, Work::Stroke);
    assert_eq!(once.pixels[row + 10], [0, 0, 255, 128]);
    let mut twice = base.clone();
    stroke.extend(stroke.a());
    p.source = Some(Point::new(3., 6.5));
    p.brush = 6;
    p.queue_stroke(stroke).unwrap();
    apply(&mut p, &mut twice, Work::Stroke);
    assert_eq!(once.pixels, twice.pixels);
    // The source here is under the painted path. It must be immutable.
    let expected = (base.pixels[row + 20][0] as u16 + base.pixels[row + 21][0] as u16).div_ceil(2);
    assert_eq!(once.pixels[row + 28][0], expected as u8);
    p.undo(&mut twice, false);
    assert_eq!(twice.pixels, base.pixels);
    p.undo(&mut twice, true);
    assert_eq!(twice.pixels, once.pixels);
}

#[test]
fn healing_preserves_alpha_and_the_surrounding_gradient() {
    let mut base = pattern(64, 64);
    for (i, px) in base.pixels.iter_mut().enumerate() {
        let (x, y) = ((i % 64) as u8, (i / 64) as u8);
        *px = [48 + x * 2, 89 + y, 126 + x + y, x + y]
    }
    let mut dirty = base.clone();
    for y in 29..36 {
        for x in 29..36 {
            dirty.pixels[y * 64 + x][..3].copy_from_slice(&[239, 1, 240])
        }
    }
    for source in [None, Some(Point::new(12., 16.5))] {
        let mut pic = dirty.clone();
        let mut p = Picture::default();
        p.brush = 16;
        p.source = source;
        p.queue_stroke(shape(Tool::Heal, (32.5, 32.5), (32.5, 32.5)))
            .unwrap();
        apply(&mut p, &mut pic, Work::Stroke);
        for (out, expected) in pic.pixels.iter().zip(&base.pixels) {
            assert_eq!(out[3], expected[3]);
            for c in 0..3 {
                assert!(out[c].abs_diff(expected[c]) <= 2, "{out:?} != {expected:?}")
            }
        }
        p.undo(&mut pic, false);
        assert_eq!(pic.pixels, dirty.pixels);
    }
}

#[test]
fn whole_image_spot_and_cancelled_work_leave_no_history() {
    use std::cell::Cell;
    let mut p = Picture::default();
    p.brush = 32;
    let s = shape(Tool::Heal, (4., 4.), (4., 4.));
    p.queue_stroke(s).unwrap();
    let result = p
        .plan(5, Arc::new(pattern(8, 8)), Work::Stroke)
        .run(|| false);
    assert!(
        result
            .err()
            .unwrap()
            .contains("nothing around it to heal from")
    );
    let mut bad = shape(Tool::Clone, (1., 2.), (3., 4.));
    assert!(p.queue_stroke(bad.clone()).is_err());
    bad.points[1].y = f32::NAN;
    p.source = Some(Point::new(9., 9.));
    assert!(p.queue_stroke(bad).is_err());
    let calls = Cell::new(0);
    let s = shape(Tool::Heal, (40., 40.), (130., 120.));
    p.queue_stroke(s).unwrap();
    let result = p
        .plan(5, Arc::new(pattern(150, 150)), Work::Stroke)
        .run(|| {
            calls.set(calls.get() + 1);
            calls.get() > 260
        });
    assert_eq!(result.err(), Some("Cancelled"));
    assert_eq!(p.source_offset, None);
    assert_eq!(p.source, Some(Point::new(9., 9.)));
    assert_eq!(p.depth(), (0, 0));
    assert!(!p.modified());
}

#[test]
fn rectangular_filters_keep_hidden_colours_out_and_clip_to_the_image() {
    for tool in [Tool::Pixelate, Tool::Blur] {
        let mut img = pattern(3, 2);
        img.pixels[..2].copy_from_slice(&[[97, 250, 1, 0], [1, 47, 200, 255]]);
        let orig = img.clone();
        let mut p = Picture::default();
        p.brush = 1;
        p.queue_stroke(shape(tool, (2., 1.), (-2., -2.))).unwrap();
        apply(&mut p, &mut img, Work::Stroke);
        assert_eq!(img.pixels[..2], [[1, 47, 200, 128]; 2]);
        assert_eq!(img.pixels[2..], orig.pixels[2..]);
        p.undo(&mut img, false);
        assert_eq!(img.pixels, orig.pixels);
    }
}
