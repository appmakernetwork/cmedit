//! PdfViewSpec review fixtures. Exercise the real scheduling decision and
//! cache admission with measured costs, without allocating a 1.6 GB image.
use super::*;
use crate::{
    app::original_discovery::arrive,
    formats::{deflate::Packed, image::Mode},
    original::image_view::blank,
    render::{
        Renderer,
        original_frames::{has_placement, strip_active},
        original_wire::image_placed,
    },
    vector::Node,
};
fn third() -> Editor {
    let mut p = driven();
    goto(&mut p, 3);
    drive(&mut p);
    painted(&mut Driver::default(), &mut p);
    p
}
fn prefetch(
    e: &mut Editor,
    mut reply: impl FnMut(&Editor, usize) -> Result<Cached, &'static str>,
) -> Vec<usize> {
    let mut asked = vec![];
    let mut d = Driver::default();
    for _ in 0..10 {
        let Some(r) = request(e) else { break };
        let Some(i) = r.ahead else { break };
        asked.push(i + 1);
        let answer = reply(e, i + 1).map(|c| Product::Ahead(Box::new(c)));
        d.accept(e, r, answer);
    }
    asked
}
fn light(e: &Editor, n: usize) -> Cached {
    let s = rendered(e, n);
    let bytes = s.retained_bytes();
    cached(Arc::new(s), bytes)
}
fn photo(side: usize) -> Scene {
    let mut image = blank(1, 1, "test");
    image.width = side;
    image.height = side;
    Scene::new(
        612.,
        792.,
        vec![Node::new(Kind::Image(Arc::new(image), true))],
    )
}
fn neighbors(t: &mut Checks) {
    let mut heavy = third();
    t.ok(
        4966,
        current(&heavy) == 3 && parse_request(&heavy).is_none(),
    );
    // Give the worker reply its reference byte charge, independently of
    // the separate retained-size assertion below.
    let side = 1 + (160_000_000f64 / 8. + 1.).sqrt().floor() as usize;
    let asked = prefetch(&mut heavy, |_, _| {
        Ok(cached(Arc::new(photo(side)), side * side * 4 + 64))
    });
    t.ok(4967, asked.len() <= 2 && ahead(&heavy).is_none());
    t.eq(4968, pool(&heavy), [4]);
    let mut huge = third();
    let giant = Arc::new(photo(20000));
    let asked = prefetch(&mut huge, |_, _| {
        Ok(cached(giant.clone(), 4 * 20000 * 20000 + 64))
    });
    t.eq(
        4969,
        (asked, pool(&huge), ahead(&huge)),
        (vec![4, 2], vec![], None),
    );
    t.ok(4970, giant.retained_bytes() >= 4 * 20000 * 20000);
    let cover = || pdf::read(&pdf_source(3, true, true)).unwrap();
    let explicit = with_reader(
        Config {
            pdf_view: PageMode::Page,
            ..Default::default()
        },
        true,
        cover(),
    );
    t.eq(4971, current(&explicit), 1);
    let mut auto = with_reader(Config::default(), false, cover());
    caps(&mut auto);
    t.ok(4972, on(&auto) && current(&auto) == 1);
    let mut normal = third();
    let asked = prefetch(&mut normal, |e, i| Ok(light(e, i)));
    t.eq(4973, asked, [4, 2]);
    t.eq(4974, pool(&normal).len(), 2);
    heavy.update(nav(Nav::PageDown));
    t.ok(
        4975,
        current(&heavy) == 4 && pages(&heavy).prefetched.is_none(),
    );
    let mut failed = third();
    let asked = prefetch(&mut failed, |e, i| {
        if i == 4 {
            Err("broken page")
        } else {
            Ok(light(e, i))
        }
    });
    t.eq(4976, (asked, ahead(&failed)), (vec![4, 2], None));
    failed.update(nav(Nav::PageDown));
    t.ok(
        4977,
        current(&failed) == 4
            && view(&failed).error == Some("broken page")
            && failed.status.contains("broken page"),
    );
    t.ok(4978, parse_request(&failed).is_none());
    let mut current_failed = page();
    goto(&mut current_failed, 3);
    let req = parse_request(&current_failed).unwrap();
    Driver::default().accept(&mut current_failed, req, Err("bad"));
    t.ok(
        4979,
        parse_request(&current_failed).is_none() && ahead(&current_failed).is_none(),
    );
}
fn placement(t: &mut Checks) {
    // Drive two consecutive renderer frames. Look at the resident
    // placement after the second frame, including refusal and failure.
    for (id, want) in [(4980, true), (4981, false), (4982, false), (4983, false)] {
        let mut e = driven();
        let mut d = Driver::default();
        painted(&mut d, &mut e);
        let mut renderer = Renderer::default();
        renderer.frame(&e);
        assert!(has_placement(&renderer));
        if id == 4983 {
            load(&mut e, "/tmp/a.txt", "x");
        } else if id == 4982 {
            e.update(nav(Nav::PageDown));
            let r = parse_request(&e).unwrap();
            d.accept(&mut e, r, Err("bad"));
        } else {
            e.update(Key::Char('+'));
            complete(&mut d, &mut e);
            let r = request(&e).unwrap();
            assert!(r.raster.is_some_and(|r| r.pixels));
            if id == 4981 {
                d.accept(&mut e, r, Err("refused"))
            }
        }
        renderer.frame(&e);
        t.eq(id, has_placement(&renderer), want);
    }
}
fn reviews(t: &mut Checks) {
    let short = || {
        with_reader(
            Config {
                pdf_view: PageMode::Page,
                ..Default::default()
            },
            true,
            pdf::read(&pdf_source(8, true, false)).unwrap(),
        )
    };
    let roundtrip: Vec<_> = (1..=8)
        .map(|i| {
            let mut e = short();
            goto(&mut e, i);
            keys(&mut e, [ALT, ALT]);
            current(&e)
        })
        .collect();
    t.eq(4984, roundtrip, [1, 2, 3, 4, 5, 6, 7, 8]);
    let mut f = short();
    goto(&mut f, 6);
    keys(&mut f, [Key::Ctrl('f'), Key::Esc, ALT]);
    t.eq(4985, current(&f), 6);
    let mut fontless = page();
    let req = parse_request(&fontless).unwrap();
    let result = product(rendered(&fontless, 1));
    arrive(&mut fontless);
    let mut d = Driver::default();
    d.accept(&mut fontless, req, Ok(result));
    t.eq(
        4986,
        (
            view(&fontless).scene.is_some(),
            parse_request(&fontless).is_some(),
        ),
        (true, true),
    );
    let mut neighbor = driven();
    arrive(&mut neighbor);
    painted(&mut d, &mut neighbor);
    let r = request(&neighbor).unwrap();
    let next_scene = light(&neighbor, 2);
    d.accept(&mut neighbor, r, Ok(Product::Ahead(Box::new(next_scene))));
    t.ok(4987, pool(&neighbor).is_empty());

    let mut e = driven();
    painted(&mut d, &mut e);
    d.serial = 100;
    let next = complete(&mut d, &mut e);
    let cached = pages(&e).cache.get(&1).unwrap();
    let native = cached.scene.view_box();
    let fit = cached.pixels.as_ref().map(|p| {
        let k = p.target;
        let region =
            Rect::new(0., 0., k.width as f32, k.height as f32).map(k.transform.inverse().unwrap());
        (
            p.serial,
            (region.w - native.w).abs() < 0.001
                && (region.h - native.h).abs() < 0.001
                && region.x == 0.
                && region.y == 0.,
        )
    });
    t.eq(
        4988,
        (next.ahead, native, fit),
        (Some(1), Rect::new(0., 0., 612., 792.), Some((102, true))),
    );
    e.update(Key::Char('+'));
    t.ok(
        4989,
        ahead(&e).is_none() && target(&e, true) != cached_target(&e, 1),
    );
    base64(t);
    let mut e = driven();
    let req = cells(&e).unwrap();
    let k = req.raster.unwrap();
    let mut result =
        vector::render(scene(&e), k.width, k.height, k.transform, [0; 4], &|| false).unwrap();
    result.skipped = 1;
    result.exhausted = true;
    let warning = result.warning().unwrap_or_default();
    t.eq(
        4991,
        (
            warning.matches("Partial").count(),
            warning.contains("image not drawn"),
        ),
        (1, true),
    );
    result.exhausted = false;
    d.accept(&mut e, req, Ok(Product::Surface(result, Packed::Untried)));
    t.ok(4992, e.status.contains("image not drawn"));
    t.ok(4993, e.status_right().contains("image not drawn"));
}
fn cached_target(e: &Editor, index: usize) -> vector::view::Target {
    pages(e).cache[&index].pixels.as_ref().unwrap().target
}
fn base64(t: &mut Checks) {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut failed = vec![];
    for k in 0usize..=40 {
        let data: Vec<u8> = (0..k).map(|i| (i * 37 + k * 11) as u8).collect();
        let mut bytes = Vec::new();
        for part in data.chunks(3) {
            let n =
                part.iter().fold(0usize, |n, &b| n * 256 + b as usize) << (8 * (3 - part.len()));
            for (i, div) in [262144, 4096, 64, 1].into_iter().enumerate() {
                bytes.push(if i > part.len() {
                    b'='
                } else {
                    ALPHABET[n / div % 64]
                })
            }
        }
        let mut actual = String::new();
        crate::encoding::base64(&data, &mut actual);
        if actual.as_bytes() != bytes {
            failed.push(k)
        }
    }
    t.eq(4990, failed, Vec::<usize>::new());
}
fn picture_modes(t: &mut Checks) {
    use Mode::*;
    let mut p = driven();
    let mut d = Driver::default();
    painted(&mut d, &mut p);
    t.ok(4998, view(&p).mode == Auto && image_placed(&p));
    p.update(Key::Char('a'));
    t.eq(
        4999,
        (view(&p).mode, image_placed(&p), p.status.as_str()),
        (Ascii, false, "Page view: ASCII"),
    );
    p.update(nav(Nav::PageDown));
    drive(&mut p);
    painted(&mut d, &mut p);
    t.eq(
        5000,
        (current(&p), view(&p).mode, image_placed(&p)),
        (2, Ascii, false),
    );
    p.update(Key::Char('a'));
    let color = (view(&p).mode, image_placed(&p));
    p.update(Key::Char('a'));
    painted(&mut d, &mut p);
    t.eq(
        5001,
        (color, view(&p).mode, image_placed(&p)),
        ((Colour, false), Auto, true),
    );
    let mut s = driven();
    keys(&mut s, [Key::Char('a'), Key::Char('w')]);
    complete(&mut d, &mut s);
    t.eq(
        5002,
        (pages(&s).width, view(&s).mode, strip_active(&s)),
        (true, Ascii, false),
    );
    s.update(Key::Char('a'));
    let msg = s.status.clone();
    let color = view(&s).mode;
    s.update(Key::Char('a'));
    t.eq(
        5003,
        (color, msg.as_str(), view(&s).mode, strip_active(&s)),
        (Colour, "Page view: colour (half-block)", Auto, true),
    );
    keys(&mut s, [Key::Char('a'), Key::Char('a'), Key::Char('w')]);
    t.eq(5004, (pages(&s).width, view(&s).mode), (false, Colour));
    let mut n = opened(PageMode::Page, false);
    drive(&mut n);
    let mut views = vec![];
    for _ in 0..4 {
        views.push(view(&n).mode.label(n.image_protocol().is_some()));
        n.update(Key::Char('a'));
    }
    t.eq(5005, views, ["colour", "ASCII", "colour", "ASCII"]);
}
pub(super) fn run(t: &mut Checks) {
    neighbors(t);
    placement(t);
    reviews(t);
    picture_modes(t);
}
