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
fn freehand_threshold_and_badge_sequence_survive_duplicate_input() {
    let mut pen = Shape::new(Tool::Pen, Style::default(), Point::default());
    for x in [0.1, 0.49, 0.5, 0.5, 0.8, 1.] {
        pen.extend(Point::new(x, 0.));
    }
    assert_eq!(
        pen.points,
        [Point::default(), Point::new(0.5, 0.), Point::new(1., 0.)]
    );
    let mut p = Picture::default();
    let mut number = Shape::new(Tool::Number, Style::default(), Point::default());
    for (value, next) in [(4, 5), (4, 5), (2, 5), (u32::MAX, u32::MAX)] {
        number.text = value.to_string();
        p.place(number.clone());
        assert_eq!(p.number, next);
    }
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
fn picture_menu_offers_transforms_only_on_an_editable_canvas() {
    use cmedit_rs::{menu::Action as Command, picture::Action};
    let mut e = editor();
    let original = e.doc().image.as_ref().unwrap().pixels.clone();
    let offered = |e: &Editor, a| {
        e.menu_items(1)
            .iter()
            .any(|it| it.action == Command::Picture(a))
    };
    assert!(!offered(&e, Action::Edit));
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    assert!(offered(&e, Action::Edit));
    assert!(!offered(&e, Action::Resize));
    e.update(Key::Alt('e'));
    e.update(Key::Char('i'));
    assert!(e.editing_picture());
    for turn in [
        Turn::Left,
        Turn::Right,
        Turn::Half,
        Turn::Horizontal,
        Turn::Vertical,
    ] {
        assert!(offered(&e, Action::Turn(turn)));
    }
    assert!(offered(&e, Action::Resize));
    e.update(Key::Alt('e'));
    e.update(Key::Char('o'));
    assert!(e.doc().picture.as_ref().unwrap().cropping);
    // A pending frame counts towards the close prompt but has not
    // changed any pixels or made an undo step. Escape discards it.
    assert_eq!(e.doc().picture.as_ref().unwrap().depth(), (0, 0));
    e.update(Key::Esc);
    assert!(!e.doc().picture.as_ref().unwrap().cropping);
    assert_eq!(e.doc().image.as_ref().unwrap().pixels, original);
    assert!(!e.doc().modified());
}

#[test]
fn swatch_hotkeys_do_not_recolour_the_other_slot_or_type_into_a_label() {
    use cmedit_rs::input::{Button, Mouse};
    use cmedit_rs::picture::Action;
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.update(Key::Char('e'));
    let area = e.tools_rect().unwrap();
    let secondary = e
        .doc()
        .picture
        .as_ref()
        .unwrap()
        .controls(area)
        .into_iter()
        .find(|c| c.action == Action::Slot(true))
        .unwrap()
        .rect;
    let click = |x, y| {
        Key::CellMouse(Mouse {
            x,
            y,
            button: Button::Left,
            pressed: true,
            drag: false,
            clicks: 1,
            mods: Default::default(),
        })
    };
    e.update(click(secondary.x, secondary.y));
    e.update(Key::Char('5'));
    e.update(Key::Char('#'));
    assert_eq!(e.dialog.as_ref().unwrap().value(0), "#1e88e5");
    e.update(Key::Paste("abc".into()));
    e.update(Key::Enter);
    let p = e.doc().picture.as_ref().unwrap();
    assert_eq!(p.secondary, [0xaa, 0xbb, 0xcc, 0xff]);
    assert_eq!(p.style.color, Style::default().color);
    assert_eq!(p.depth(), (0, 0));
    e.update(Key::Tab);
    e.update(Key::Char('t'));
    e.update(click(e.cols / 2, e.rows / 2));
    for c in "cC1#j".chars() {
        e.update(Key::Char(c));
    }
    let p = e.doc().picture.as_ref().unwrap();
    assert_eq!(p.text.as_ref().unwrap().text, "cC1#j");
    assert_eq!(p.style.color, Style::default().color);
    assert!(e.dialog.is_none());
}

#[test]
fn picture_toolbar_stays_inside_the_view_at_every_width() {
    use cmedit_rs::picture::Action;
    use cmedit_rs::width;
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.update(Key::Char('e'));
    e.update(Key::Tab);
    e.doc_mut().picture.as_mut().unwrap().style.color = [16, 192, 176, 255];
    for columns in 9..=188 {
        e.resize(24, columns);
        let bar = e.picture_bar();
        if columns == 120 || columns == 161 {
            assert!(bar.iter().any(|(_, label, a)| *a == Action::Color
                && label.starts_with("‹#")
                && label.ends_with('›')));
        }
        let (x, label, action) = bar.last().unwrap();
        assert_eq!(*action, Action::Done);
        assert_eq!(x + width::cells(label), e.layout().view.width);
        assert!(
            bar.windows(2)
                .all(|w| w[0].0 + width::cells(&w[0].1) <= w[1].0)
        );
    }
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
    assert!(r.frame(&e).contains("\x1b[?1016l\x1b[?1006h\x1b[?1016$p"));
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

#[test]
fn retouch_merges_only_painted_overlaps_and_keeps_z_order() {
    let mut base = pattern(155, 120);
    let mut p = Picture::default();
    let filled = |left, right, color| {
        let mut s = shape(Tool::Rect, (left, 55.), (right, 80.));
        s.style.fill = true;
        s.style.color = color;
        s
    };
    p.place(filled(30., 56., [117, 10, 205, 255]));
    p.place(filled(47., 83., [18, 176, 201, 161]));
    p.place(filled(71., 104., [28, 117, 150, 207]));
    // Its bounding box covers the others but the outline never touches.
    p.place(shape(Tool::Rect, (5., 10.), (145., 110.)));
    // This one overlaps a merged drawing from above, so it stays editable.
    p.place(filled(22., 41., [50, 115, 89, 255]));
    let original = p.layers.clone();
    let before = p.flattened(&base);
    let mut expected = before.clone();
    let stroke = shape(Tool::Blur, (94., 61.), (100., 69.));
    let mut plain = Picture::default();
    plain.queue_stroke(stroke.clone()).unwrap();
    apply(&mut plain, &mut expected, Work::Stroke);
    p.queue_stroke(stroke).unwrap();
    apply(&mut p, &mut base, Work::Stroke);
    assert_eq!(p.layers.len(), 2);
    assert!(Arc::ptr_eq(&p.layers[0], &original[3]));
    assert!(Arc::ptr_eq(&p.layers[1], &original[4]));
    assert_eq!(p.flattened(&base).pixels, expected.pixels);
    p.undo(&mut base, false);
    assert_eq!(p.layers.len(), original.len());
    assert!(
        p.layers
            .iter()
            .zip(original.iter())
            .all(|(a, b)| Arc::ptr_eq(a, b))
    );
    assert_eq!(p.flattened(&base).pixels, before.pixels);
    p.undo(&mut base, true);
    assert_eq!(p.flattened(&base).pixels, expected.pixels);
}

#[test]
fn sampling_vectors_matches_a_fully_composited_image_for_every_tool() {
    let mut p = Picture::default();
    let mut img = pattern(171, 125);
    for (i, c) in img.pixels.iter_mut().enumerate() {
        c[3] = (i % 256) as u8;
    }
    let mut source = shape(Tool::Oval, (7.1, 42.8), (31.7, 76.4));
    source.style.fill = true;
    source.style.color = [21, 191, 210, 136];
    p.place(source);
    let distant = p.layers[0].clone();
    let mut arrow = shape(Tool::Arrow, (108., 48.), (140.8, 82.3));
    arrow.style.color = [245, 60, 117, 220];
    p.place(arrow);
    p.place(shape(Tool::Rect, (2., 2.), (168., 119.)));
    let before = p.flattened(&img);
    for (tool, offset) in [
        (Tool::Clone, Some((-102.375, 1.5))),
        (Tool::Clone, Some((-5.125, 0.25))),
        (Tool::Clone, Some((3., 0.))),
        (Tool::Heal, Some((-102.375, 1.5))),
        (Tool::Heal, None),
        (Tool::Blur, None),
        (Tool::Pixelate, None),
    ] {
        let mut plain = Picture::default();
        let mut expected = before.clone();
        let stroke = shape(tool, (113.5, 58.25), (125.75, 70.5));
        for e in [&mut plain, &mut p] {
            e.source = offset.map(|(dx, dy)| Point::new(stroke.a().x + dx, stroke.a().y + dy));
            e.source_offset = None;
            e.brush = 17;
            e.queue_stroke(stroke.clone()).unwrap();
        }
        apply(&mut plain, &mut expected, Work::Stroke);
        apply(&mut p, &mut img, Work::Stroke);
        assert_eq!(p.layers.len(), 2, "{tool:?}");
        assert!(Arc::ptr_eq(&p.layers[0], &distant));
        let out = p.flattened(&img);
        let diff = out
            .pixels
            .iter()
            .zip(&expected.pixels)
            .position(|(a, b)| a != b);
        assert_eq!(diff, None, "{tool:?} {offset:?}");
        p.undo(&mut img, false);
        assert_eq!(p.flattened(&img).pixels, before.pixels);
    }
}

#[test]
fn small_retouched_drawings_do_not_consume_crop_snapshots() {
    let mut img = pattern(500, 240);
    let original = img.clone();
    let mut p = Picture::default();
    for i in 0..12 {
        let x = 40. + i as f32 * 36.;
        p.place(shape(Tool::Pen, (x, 75.), (x, 76.)));
        p.queue_stroke(shape(Tool::Pixelate, (x - 2., 73.), (x + 2., 78.)))
            .unwrap();
        apply(&mut p, &mut img, Work::Stroke);
    }
    assert_eq!(p.depth(), (24, 0));
    for _ in 0..24 {
        p.undo(&mut img, false);
    }
    assert!(p.layers.is_empty());
    assert_eq!(img.pixels, original.pixels);
    assert!(!p.modified());
}

#[test]
fn larger_windows_keep_picture_editing_with_a_bounded_kitty_placement() {
    for (rows, cols) in [(64, 230), (98, 380)] {
        let mut e = editor();
        e.resize(rows, cols);
        e.caps.receive("[6;22;10t");
        e.caps.receive("[?1;4c");
        assert!(e.image_protocol().is_none(), "sixel needs a 1:1 raster");
        e.caps.receive("_Gi=31;OK");
        assert!(e.image_protocol().is_some());
        e.config.graphics = true;
        e.update(Key::Char('e'));
        assert!(e.editing_picture() && e.tools_rect().is_some());
        let mut renderer = Renderer::default();
        let frame = renderer.frame(&e);
        assert!(frame.contains("a=T,f=32,i=1,q=2,s=80,v=44,c=8,r=2,"));
        assert!(frame.contains("i=99998,p=1"));
        e.resize(240, 512);
        assert!(e.image_protocol().is_none(), "oversized screen");
    }
}

#[test]
fn graphical_menus_and_save_cards_cover_the_tools_and_leave_the_picture_resident() {
    let mut e = editor();
    e.config.graphics = true;
    for reply in ["_Gi=31;OK", "[6;22;10t", "[?1016;2$y"] {
        e.update(Key::Reply(reply.into()));
    }
    let mut r = Renderer::default();
    e.update(Key::Char('e'));
    let start = r.frame(&e);
    assert!(start.contains("i=99998,p=1") && start.contains("z=10"));
    e.update(Key::Reply("[?1016;1$y".into()));
    e.update(Key::Alt('f'));
    let menu = r.frame(&e);
    assert!(menu.contains("i=239") && menu.contains("z=11\x1b\\"));
    assert!(menu.contains("\x1b[?1016l\x1b[?1006h\x1b[?1016$p"));
    assert!(!menu.contains("d=A") && !menu.contains("i=99998"));
    e.update(Key::Reply("[?1016;2$y".into()));
    e.update(Key::Esc);
    let close = r.frame(&e);
    assert!(close.contains("\x1b[?1016h"));
    assert!(!close.contains("a=t,") && !close.contains("d=A"));
    e.update(Key::CtrlShift('s'));
    let card = r.frame(&e);
    assert!(card.contains("z=12\x1b\\"));
    assert!(card.contains("\x1b[?1016l\x1b[?1006h\x1b[?1016$p"));
    assert!(!card.contains("d=A") && !card.contains("i=99998"));
}

#[test]
fn reset_crop_does_not_consume_history_and_failed_resize_keeps_the_dialog() {
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    for c in "ex".chars() {
        e.update(Key::Char(c));
    }
    assert!(!e.doc().modified());
    e.update(Key::Char(']'));
    assert!(e.doc().modified());
    e.update(Key::Backspace);
    assert!(!e.doc().modified());
    assert!(e.update(Key::Enter).is_empty());
    let pic = e.doc().picture.as_ref().unwrap();
    assert!(!pic.cropping && pic.editing);
    assert_eq!(pic.depth(), (0, 0));
    e.action(cmedit_rs::menu::Action::Picture(
        cmedit_rs::picture::Action::Resize,
    ));
    for c in "999".chars() {
        e.update(Key::Char(c));
    }
    assert!(e.update(Key::Enter).is_empty());
    assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::PictureResize);
    assert!(e.status.contains("Cannot upscale"));
}

#[test]
fn rotating_a_crop_preserves_every_toolbar_hit_box() {
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    for c in "ex".chars() {
        e.update(Key::Char(c));
    }
    let layout = |e: &Editor| {
        e.picture_bar()
            .into_iter()
            .map(|(x, s, a)| (x, s.chars().count(), a))
            .collect::<Vec<_>>()
    };
    for cols in [31, 44, 60, 80, 120] {
        e.resize(24, cols);
        e.update(Key::Backspace);
        let initial = layout(&e);
        for _ in 0..12 {
            e.update(Key::Char('['));
        }
        assert_eq!(layout(&e), initial);
        assert!(initial.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
        assert!(initial.iter().all(|(x, width, _)| x + width <= cols));
    }
}

#[test]
fn preparing_a_patch_does_not_consume_it_or_mutate_the_live_frame() {
    let mut image = pattern(1001, 1000);
    let mut p = Picture::default();
    let original = image.pixels.clone();
    p.queue_stroke(shape(Tool::Pixelate, (8., 8.), (58., 80.)))
        .unwrap();
    apply(&mut p, &mut image, Work::Stroke);
    assert_ne!(image.pixels, original);
    let changed = image.pixels.clone();
    let plan = p.plan(1, Arc::new(image.clone()), Work::Patch(false));
    assert!(plan.run(|| true).is_err());
    assert_eq!(p.depth(), (1, 0));
    assert_eq!(image.pixels, changed);
    apply(&mut p, &mut image, Work::Patch(false));
    assert_eq!(image.pixels, original);
    apply(&mut p, &mut image, Work::Patch(true));
    assert_eq!(image.pixels, changed);
}

#[test]
fn text_outline_is_an_even_stroke_under_every_letter() {
    // A Black outline at 25% of an 80 px "oo" is a 20 px stroke along
    // each contour, so it reaches 10 px beyond the letters in every
    // direction. Four shifted copies reached only 7 px on the diagonals
    // and the second letter's copies covered the first letter's fill.
    let (w, h) = (200, 140);
    let red = [255, 0, 0, 255];
    let draw = |outline| {
        let mut img = Image {
            width: w,
            height: h,
            mode: Mode::Auto,
            kind: "PNG",
            zoom: 0,
            x: 0,
            y: 0,
            pixels: vec![[255; 4]; w * h],
        };
        let mut s = Shape::new(
            Tool::Text,
            Style {
                color: red,
                size: 80.,
                outline,
                stroke: 25,
                ..Default::default()
            },
            Point::new(30., 20.),
        );
        s.text = "oo".into();
        cmedit_rs::picture::paint::Canvas::new(&mut img).shape(&s, None);
        img.pixels
    };
    let (plain, outlined) = (draw(0), draw(2));
    let at = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
    let edge: Vec<_> = (0..w * h)
        .filter(|&i| plain[i] != [255; 4])
        .map(at)
        .collect();
    let near = |i: usize| {
        let (x, y) = at(i);
        edge.iter()
            .map(|&(ex, ey)| (x - ex).hypot(y - ey))
            .fold(f32::MAX, f32::min)
    };
    let mut reach = 0f32;
    for i in 0..w * h {
        if plain[i] == red {
            assert_eq!(outlined[i], red, "fill covered at {:?}", at(i));
        }
        if plain[i] != [255; 4] {
            continue;
        }
        let d = near(i);
        if outlined[i] != [255; 4] {
            reach = reach.max(d);
        }
        if d < 8.5 {
            assert_eq!(
                outlined[i],
                [0, 0, 0, 255],
                "gap at {:?}, {d} px out",
                at(i)
            );
        }
    }
    assert!((9.5..11.5).contains(&reach), "outline reaches {reach} px");
}

#[test]
fn number_badges_contrast_with_their_disc_and_ignore_the_text_outline() {
    let draw = |color, outline, badge_outline| {
        let mut img = Image {
            width: 100,
            height: 100,
            mode: Mode::Auto,
            kind: "PNG",
            zoom: 0,
            x: 0,
            y: 0,
            pixels: vec![[128, 128, 128, 255]; 100 * 100],
        };
        let mut s = Shape::new(
            Tool::Number,
            Style {
                color,
                width: 8.,
                outline,
                badge_outline,
                ..Default::default()
            },
            Point::new(50., 50.),
        );
        s.text = "12".into();
        cmedit_rs::picture::paint::Canvas::new(&mut img).shape(&s, None);
        img.pixels
    };
    let white = [255; 4];
    let plain = draw(white, 0, 0);
    // The text tool's Black outline is not drawn around the digits.
    assert_eq!(draw(white, 2, 0), plain);
    // On a white disc the digits are black, near the centre.
    let dark = |px: &[[u8; 4]]| {
        (35..65)
            .flat_map(|y| (35..65).map(move |x| (x, y)))
            .filter(|&(x, y)| px[y * 100 + x] == [0, 0, 0, 255])
            .count()
    };
    assert!(dark(&plain) > 40, "{} black digit pixels", dark(&plain));
    // White digits on purple get their own outline when asked.
    let purple = [0x8e, 0x24, 0xaa, 255];
    assert_eq!(dark(&draw(purple, 0, 0)), 0);
    assert!(dark(&draw(purple, 0, 2)) > 20);
}

#[test]
fn the_number_card_sets_the_next_number_and_its_own_outline() {
    use cmedit_rs::input::{Button, Mouse};
    use cmedit_rs::picture::{Action, palette::Card};
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.update(Key::Char('e'));
    let click = |e: &mut Editor, action| {
        let area = e.tools_rect().unwrap();
        let p = e.doc().picture.as_ref().unwrap();
        let r = p
            .controls(area)
            .into_iter()
            .find(|c| c.action == action)
            .unwrap_or_else(|| panic!("no {action:?} control"))
            .rect;
        e.update(Key::CellMouse(Mouse {
            x: r.x,
            y: r.y,
            button: Button::Left,
            pressed: true,
            drag: false,
            clicks: 1,
            mods: Default::default(),
        }));
    };
    fn pic(e: &Editor) -> &Picture {
        e.doc().picture.as_ref().unwrap()
    }
    e.doc_mut().picture.as_mut().unwrap().style.outline = 2;
    click(&mut e, Action::Pick(Tool::Number));
    assert_eq!(
        (pic(&e).tool, pic(&e).panel.card),
        (Tool::Number, Card::Closed)
    );
    click(&mut e, Action::Pick(Tool::Number));
    assert_eq!(pic(&e).panel.card, Card::Number);
    click(&mut e, Action::Number(1));
    click(&mut e, Action::Number(1));
    assert_eq!(pic(&e).number, 3);
    click(&mut e, Action::NextNumber);
    assert_eq!(e.dialog.as_ref().unwrap().value(0), "3");
    e.update(Key::Paste("0".into()));
    e.update(Key::Enter);
    assert_eq!(
        e.dialog.as_ref().unwrap().note,
        "Enter a whole number from 1 to 99999"
    );
    e.update(Key::Paste("7".into()));
    e.update(Key::Enter);
    assert!(e.dialog.is_none());
    assert_eq!(pic(&e).number, 7);
    click(&mut e, Action::BadgeOutline(3));
    click(&mut e, Action::BadgeStroke(1));
    let style = pic(&e).style;
    assert_eq!((style.outline, style.stroke), (2, 10));
    assert_eq!((style.badge_outline, style.badge_stroke), (3, 12));
    // The card stays on the number tool, so a click on the image places 7.
    e.update(Key::CellMouse(Mouse {
        x: e.cols / 2,
        y: e.rows / 2,
        button: Button::Left,
        pressed: true,
        drag: false,
        clicks: 1,
        mods: Default::default(),
    }));
    let p = pic(&e);
    let badge = p
        .layers
        .last()
        .unwrap_or_else(|| panic!("no badge: {}", e.status));
    assert_eq!((badge.tool, badge.text.as_str()), (Tool::Number, "7"));
    assert_eq!(badge.style.badge_outline, 3);
    assert_eq!(p.number, 8);
    click(&mut e, Action::ResetNumber);
    let p = pic(&e);
    assert_eq!(
        (p.number, p.style.badge_outline, p.style.badge_stroke),
        (8, 0, 10)
    );
}

#[test]
fn the_number_tool_previews_its_stamp_and_resizes_with_the_wheel() {
    use cmedit_rs::input::{Button, Mouse};
    let mut e = editor();
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    e.update(Key::Char('e'));
    e.update(Key::Char('n'));
    let at = |button, pressed| {
        Key::CellMouse(Mouse {
            x: e.cols / 2,
            y: e.rows / 2,
            button,
            pressed,
            drag: false,
            clicks: 0,
            mods: Default::default(),
        })
    };
    let (motion, wheel) = (at(Button::None, false), at(Button::WheelUp, true));
    let pic = |e: &Editor| e.doc().picture.as_ref().unwrap().style.width;
    e.update(motion);
    assert!(e.doc().picture.as_ref().unwrap().hover.is_some());
    let before = pic(&e);
    e.update(wheel);
    assert!(pic(&e) > before, "the wheel scrolled instead of resizing");
    assert!(e.doc().picture.as_ref().unwrap().hover.is_some());
}
