//! Picture menus, animation scheduling and the normal raster view.
use super::{
    Checks, Scratch,
    editor::{editor, load, screen},
    tree::panel,
};
use crate::{
    dialog::Rect,
    editor::{Editor, Playback},
    formats::image::{self, Image, Mode},
    input::{Button, Key, Mods, Mouse, Nav},
    menu::Action,
};

pub(crate) fn blank(w: usize, h: usize, kind: &'static str) -> Image {
    Image {
        width: w,
        height: h,
        kind,
        pixels: vec![[0; 4]; w * h],
        x: 0,
        y: 0,
        zoom: 0,
        mode: Mode::Auto,
    }
}
const BMP: &[u8] = include_bytes!("../fixtures/images/rgb.bmp");
fn bmp() -> Image {
    image::read(BMP).unwrap()
}
fn still(img: Image) -> Editor {
    let mut e = editor("");
    e.doc_mut().path = Some("/w/pic.bmp".into());
    e.doc_mut().load_frames(vec![(img, 0)]);
    e.doc_mut().readonly = true;
    e
}
pub(crate) fn kitty(e: &mut Editor, name: &str) {
    for reply in ["[6;16;8t", "_Gi=31;OK", &format!("P>|{name}")] {
        e.caps.receive(reply)
    }
}
fn overlay(e: &Editor) -> bool {
    e.overlay_protocol(e.doc().image.as_ref().unwrap())
        .is_some()
}
fn animation(t: &mut Checks) {
    let tmp = Scratch::new();
    crate::render::original_frames::grid(t, bmp());
    let path = tmp.file("pic.bmp", BMP);
    let mut e = panel();
    crate::app::load(&mut e, &path);
    t.ok(514, e.doc().image.is_some() && e.explorer.focused);
    let mut e = editor("");
    crate::app::load(&mut e, &path);
    t.ok(515, e.doc().image.is_some() && !e.explorer.focused);
    t.ok(516, !overlay(&e));
    kitty(&mut e, "ghostty 1.1.3");
    t.ok(517, overlay(&e));
    let mut side = panel();
    side.doc_mut().load_frames(vec![(bmp(), 0)]);
    kitty(&mut side, "ghostty 1.1.3");
    t.ok(518, side.explorer.focused && overlay(&side));
    e.panel.visible = true;
    t.ok(519, !overlay(&e));
    let anim = |delay| {
        let mut e = editor("");
        e.doc_mut().path = Some("/w/anim.gif".into());
        e.doc_mut().load_frames(vec![(bmp(), 500), (bmp(), delay)]);
        e.doc_mut().readonly = true;
        e
    };
    let delay = |e: &Editor| e.image_timer().map(|(_, _, ms)| ms * 1000);
    let index = |e: &Editor| e.doc().playing().map(|v| v.index());
    let tick = |e: &mut Editor| {
        if let Some(timer) = e.image_timer() {
            e.tick_image(timer);
        }
    };
    let crop = |e: &mut Editor| {
        // Inject the explicit source crop used in the reference animation test.
        e.doc_mut().track_photo((2, 2), 1).unwrap();
        e.doc_mut().photo.as_mut().unwrap().crop = Some(Rect {
            x: 0,
            y: 0,
            w: 1,
            h: 1,
        });
    };
    t.eq(520, delay(&still(bmp())), None);
    let mut a = anim(100);
    t.eq(521, delay(&a), Some(500000));
    let mut small = anim(5);
    tick(&mut a);
    tick(&mut small);
    t.eq(522, [delay(&a), delay(&small)], [Some(100000), Some(50000)]);
    let mut k = anim(100);
    kitty(&mut k, "kitty(0.32.2)");
    t.ok(
        523,
        delay(&k).is_none() && k.playback() == Some(Playback::Terminal),
    );
    k.tick_image((k.doc().id, 0, 500));
    t.eq(532, index(&k), Some(0));
    crop(&mut k);
    t.ok(
        524,
        delay(&k).is_none() && k.playback() != Some(Playback::Terminal),
    );
    let mut s = anim(100);
    s.caps.receive("[6;16;8t");
    s.caps.receive("[?1;2;4c");
    t.ok(
        525,
        matches!(s.playback(),Some(Playback::Repaint(ms)) if ms>=100)
            && s.image_protocol().is_some(),
    );
    let mut g = anim(100);
    kitty(&mut g, "WezTerm");
    t.ok(
        526,
        delay(&g) == Some(500000) && matches!(g.playback(), Some(Playback::Swap(_))),
    );
    kitty(&mut small, "WezTerm");
    t.eq(527, delay(&small), Some(50000));
    let mut z = anim(100);
    kitty(&mut z, "WezTerm");
    crop(&mut z);
    t.eq(528, delay(&z), None);
    tick(&mut g);
    t.eq(529, index(&g), Some(1));
    t.eq(
        530,
        [
            "kitty(0.32.2)",
            "KiTTY(0.40.0)",
            "ghostty 1.1.3",
            "WezTerm 20240203-110809-5046fc22",
            "Konsole 24.08.0",
        ]
        .map(|name| {
            let mut e = anim(100);
            kitty(&mut e, name);
            e.caps.kitty_animation()
        }),
        [true, true, false, false, false],
    );
    let mut a = anim(100);
    let i = index(&a);
    tick(&mut a);
    let j = index(&a);
    tick(&mut a);
    t.eq(531, [i, j, index(&a)], [Some(0), Some(1), Some(0)]);
    t.ok(533, screen(&still(bmp())).cursor.is_none());
    let mut txt = editor("");
    load(&mut txt, "t.txt", "hi");
    t.ok(534, screen(&txt).cursor.is_some());
}
fn menus(t: &mut Checks) {
    let mut e = still(bmp());
    let items = e.menu_items(2);
    let has = |k| {
        let a = Action::Key(k);
        items.iter().any(|it| it.action == a)
    };
    let m = Mods::default();
    t.ok(
        3242,
        ![
            Key::Ctrl('f'),
            Key::Ctrl('r'),
            Key::Ctrl('g'),
            Key::Function(3, m),
            Key::Function(3, Mods { shift: true, ..m }),
        ]
        .into_iter()
        .any(has),
    );
    t.ok(3243, has(Key::Function(4, m)) && has(Key::Function(6, m)));
    let alt = Mods { alt: true, ..m };
    let actions = items
        .iter()
        .filter(|i| i.selectable())
        .map(|i| i.action.clone())
        .collect::<Vec<_>>();
    t.eq(
        3244,
        actions,
        [
            Key::Function(4, m),
            Key::Function(6, m),
            Key::Nav(Nav::Left, alt),
            Key::Nav(Nav::Right, alt),
        ]
        .map(Action::Key),
    );
    e.update(Key::Ctrl('f'));
    t.ok(3245, e.dialog.is_none() && !e.panel.visible);
    let mut e = still(bmp());
    e.update(Key::Ctrl('g'));
    t.ok(3246, e.dialog.is_none());
    let mut e = editor("");
    load(&mut e, "/x.txt", "hi");
    let items = e.menu_items(2);
    t.ok(
        3247,
        ['f', 'g']
            .iter()
            .all(|&c| items.iter().any(|i| i.action == Action::Key(Key::Ctrl(c)))),
    )
}
fn mouse(e: &mut Editor, x: usize, y: usize, button: Button, pressed: bool, drag: bool) {
    e.update(Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed,
        drag,
        clicks: 1,
        mods: Mods::default(),
    }));
}
fn wheel(e: &mut Editor, n: usize, up: bool) {
    let l = e.layout();
    for _ in 0..n {
        mouse(
            e,
            l.left + 20,
            l.top + 5,
            if up {
                Button::WheelUp
            } else {
                Button::WheelDown
            },
            true,
            false,
        )
    }
}
fn zoomed(e: &Editor) -> bool {
    e.doc().photo.as_ref().is_some_and(|p| p.crop.is_some())
        || e.doc().image.as_ref().unwrap().zoom != 0
}
// Derive original-pixel coordinates from the cell renderer's placement.
fn pointer(e: &Editor) -> (f64, f64, f64) {
    let v = e.layout().view;
    if let Some(photo) = &e.doc().photo {
        // Like render::image::draw, measure the zoomed source interval
        // in cells horizontally and half-blocks vertically.
        let fit = photo.cell_fit((v.width, v.height), None);
        let src = photo.source();
        return (
            src.x as f64 + (20.5 - fit.x as f64) * src.w as f64 / fit.w as f64,
            src.y as f64 + (11. - fit.y as f64) * src.h as f64 / fit.h as f64,
            src.w as f64,
        );
    }
    let img = e.doc().image.as_ref().unwrap();
    let g = img.geometry(v.width, v.height);
    let x = 20.5 + g.left as f64 - (v.width.saturating_sub(g.width) / 2) as f64;
    let y = 5.5 + g.top as f64 - (v.height.saturating_sub(g.height) / 2) as f64;
    (
        x * img.width as f64 / g.width as f64,
        y * img.height as f64 / g.height as f64,
        (v.width.min(g.width) * img.width) as f64 / g.width as f64,
    )
}
fn zoom(t: &mut Checks) {
    let mut tiny = still(blank(30, 20, "PNG"));
    for (x, y, pressed, drag) in [
        (75, 18, true, false),
        (78, 21, true, true),
        (78, 21, false, false),
    ] {
        mouse(&mut tiny, x, y, Button::Left, pressed, drag)
    }
    let v = tiny.layout().view;
    let img = tiny.doc().image.as_ref().unwrap();
    let g = img.geometry(v.width, v.height);
    t.ok(
        3190,
        g.left + g.width.min(v.width) <= g.width && g.top + g.height.min(v.height) <= g.height,
    );
    t.ok(3191, !screen(&tiny).cells.is_empty());

    let big = || still(blank(800, 600, "PNG"));
    let mut e = big();
    let (_, y0, _) = pointer(&e);
    let close = |a: f64, b: f64| (a - b).abs() <= 2.5;
    wheel(&mut e, 1, true);
    let (x1, y1, w1) = pointer(&e);
    t.ok(3248, zoomed(&e));
    t.ok(3249, close(y0, y1));
    t.ok(
        3250,
        zoomed(&e) && w1 == 800. && e.doc().image.as_ref().unwrap().x == 0,
    );
    wheel(&mut e, 1, true);
    let (x2, _, _) = pointer(&e);
    wheel(&mut e, 1, true);
    let (x3, y3, w3) = pointer(&e);
    t.ok(3254, zoomed(&e) && w3 < w1);
    wheel(&mut e, 2, true);
    let (x5, y5, _) = pointer(&e);
    t.ok(3251, close(x2, x3) && close(x2, x5));
    t.ok(3252, close(y0, y3) && close(y0, y5));
    t.ok(3253, (0.0..=800.0).contains(&x1));
    wheel(&mut e, 55, true);
    t.ok(
        3255,
        zoomed(&e) && pointer(&e).2 >= 4. && e.status == "Maximum zoom",
    );
    let mut e = big();
    wheel(&mut e, 3, true);
    wheel(&mut e, 3, false);
    t.ok(3256, !zoomed(&e));
    let mut e = big();
    wheel(&mut e, 1, false);
    t.ok(3257, !zoomed(&e));
    let mut e = big();
    wheel(&mut e, 3, true);
    let l = e.layout();
    for pressed in [true, false] {
        mouse(&mut e, l.left + 3, l.top + 3, Button::Left, pressed, false)
    }
    t.ok(3258, !zoomed(&e));
    let mut e = still(blank(40, 30, "PNG"));
    e.caps.receive("[6;20;10t");
    wheel(&mut e, 1, true);
    t.ok(3259, zoomed(&e) && pointer(&e).2 == 40.);
    wheel(&mut e, 1, false);
    t.ok(3260, !zoomed(&e));
    let mut e = big();
    mouse(&mut e, 0, 0, Button::WheelUp, true, false);
    t.ok(3261, !zoomed(&e));
}
pub(super) fn run(t: &mut Checks) {
    animation(t);
    menus(t);
    zoom(t)
}
