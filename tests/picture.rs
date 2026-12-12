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
    p.strokes
        .push_back(shape(Tool::Pixelate, (2., 8.), (22., 25.)));
    apply(&mut p, &mut img, Work::Stroke);
    assert_eq!(p.layers.len(), 1);
    assert!(Arc::ptr_eq(&distant, &p.layers[0]));
    let marked = p.flattened(&img);
    p.undo(&mut img, false);
    assert_eq!(p.layers.len(), 2);
    assert_eq!(img.pixels, src.pixels);
    p.undo(&mut img, true);
    assert_eq!(p.flattened(&img).pixels, marked.pixels);
    p.strokes.push_back(shape(Tool::Blur, (2., 8.), (22., 25.)));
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
