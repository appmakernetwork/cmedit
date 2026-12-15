//! TextOverlaySpec, proportional editing and overlaid diagnostics.
use super::{Key, Kind, Metrics, Painter, SCALE, TextFaces, Theme, pixel, plan};
use crate::{
    buffer::Pos,
    editor::Editor,
    input::Key::{Alt, Char},
    lint::{Diagnostic, Severity, Tool},
    menu::Action,
    original::{
        Checks,
        editor::{keys, screen},
    },
    prose::{
        Options,
        markdown::{self, *},
    },
    render::{
        Renderer,
        original_overlay::kitty::{TEXT, count, document, frame, has_caret, placed},
    },
};
use std::path::Path;

pub(crate) const RICH: &str =
    "Normal **bold** and *italic* with `code` and ~~strike~~ and [link](https://example.com).";
fn markdown_text() -> String {
    format!(
        "# Phase Three Title\n## Section Two\n### Subsection Three\n{RICH}\n> Blockquote line\n- Bullet point\n---\n```haskell\nmain = putStrLn \"hi\"\n```\nAfter fence.\n"
    )
}
pub(crate) fn notes() -> Editor {
    let mut e = document(12, 50, "/tmp/notes.md", &markdown_text());
    e.config.prose = true;
    e
}
fn options() -> Options {
    Options {
        markdown: true,
        code: false,
        hide: false,
        wrap: false,
        tab: 4,
    }
}
fn runs(s: &str, k: Kind) -> Vec<(String, u16)> {
    let chars = s.chars().collect::<Vec<_>>();
    spans(&chars, true, k)
        .into_iter()
        .map(|g| (chars[g.range].iter().collect(), g.style))
        .collect()
}
fn layout(t: &mut Checks) {
    use Kind::*;
    let md = |s: &str| markdown::markdown(Some(Path::new(s)));
    t.ok(
        9935,
        md("README.md")
            && md("/a/b/doc.MARKDOWN")
            && md("test.mdx")
            && !md("Main.hs")
            && !markdown::markdown(None),
    );
    let classify = |s: &str, md, code| markdown::kind(md, code, &s.chars().collect::<Vec<_>>());
    t.ok(
        9936,
        [
            ("# Heading 1", H1),
            ("## Heading 2", H2),
            ("### Heading 3", H3),
            ("#### Heading 4", H4),
            ("> quoted", Quote),
            ("- item", Bullet),
            ("1. ordered", Bullet),
            ("---", Rule),
            ("```haskell", Fence),
        ]
        .into_iter()
        .all(|(s, k)| classify(s, true, false) == k)
            && classify("let x = 1", true, true) == Code
            && classify("# not markdown", false, false) == Normal,
    );
    let e = notes();
    let view = e.prose_view().unwrap();
    t.eq(
        9937,
        [0, 7, 8, 10].map(|n| view.line(n).kind == Code),
        [false, false, true, false],
    );
    let rich = runs(RICH, Normal);
    t.eq(
        9938,
        rich.iter().map(|r| r.0.as_str()).collect::<String>(),
        RICH,
    );
    t.ok(
        9939,
        [
            ("bold", BOLD),
            ("italic", ITALIC),
            ("code", MONO | PILL),
            ("strike", STRIKE),
            ("link", ACCENT | UNDER),
            ("**", DIM),
        ]
        .into_iter()
        .all(|(token, bits)| rich.iter().any(|(s, g)| s == token && g & bits == bits)),
    );
    let m = Metrics::new(10, 20, 5, 800);
    let [h1, h2, h3, body] = [H1, H2, H3, Normal].map(|k| m.line_height(k));
    t.ok(9940, h1 > h2 && h2 > h3 && h3 > body && body >= 20);
    let title = "# Hello World";
    let rows = [title, RICH].map(|s| m.line(&e.faces, s, options()));
    let [heading, rich] = rows
        .each_ref()
        .map(|l| l.rows[0].glyphs.iter().map(|g| g.size).max());
    t.ok(9941, heading > rich && rich.is_some());
    t.ok(
        9942,
        rows.iter().all(|line| {
            let r = &line.rows[0];
            (0..r.end).all(|c| r.x(c) <= r.x(c + 1) && r.column(r.x(c) + SCALE / 20) == c)
        }),
    );

    let mut sample = document(12, 80, "/tmp/notes.md", &format!("{title}\n\n\n{RICH}"));
    sample.config.prose = true;
    sample.config.prose_preview = false;
    let mut v = sample.prose_view().unwrap();
    v.metrics = m;
    let mut draw = plan(&sample, v, Theme::default());
    t.ok(
        9943,
        draw.len() >= 4 && !draw[0].missing && !draw[3].missing,
    );
    let mut head = draw.remove(0).key;
    let other = draw.remove(2).key;
    let row = &rows[0].rows[0];
    head.selection = Some((pixel(row.x(2)), pixel(row.x(7))));
    head.cursor = Some((pixel(row.x(4)), 2));
    let mut p = Painter::default();
    let size = |p: &Painter| p.counts().map(|(_, n)| n).sum::<usize>();
    let a = p.raster(&sample.faces, &head);
    let initial = size(&p);
    let b = p.raster(&sample.faces, &head);
    let warm = size(&p);
    let c = p.raster(&sample.faces, &other);
    let bg = head.theme.rgb(crate::render::Style::Text).1;
    t.ok(
        9944,
        a.pixels.len() == 800 * h1
            && c.pixels.len() == 800 * body
            && [&a, &c].iter().all(|im| {
                im.pixels.iter().all(|px| px[3] == 255) && im.pixels.iter().any(|px| px[..3] != bg)
            })
            && a.pixels == b.pixels,
    );
    t.ok(9945, initial > 0 && warm == initial && size(&p) <= 16 * 256);
}
fn menu(t: &mut Checks) {
    let mut e = notes();
    e.config.prose = false;
    e.config.graphics = false;
    let labels = |e: &Editor| {
        e.menu_items(3)
            .into_iter()
            .filter(|item| item.action == Action::Prose)
            .map(|m| m.label)
            .collect::<Vec<_>>()
    };
    let mut plain = notes();
    plain.caps = Default::default();
    plain.config.prose = false;
    plain.config.graphics = false;
    t.ok(
        9946,
        labels(&e) == ["Prose View: off"] && labels(&plain).is_empty(),
    );
    keys(&mut e, [Alt('v'), Char('v')]);
    let status = screen(&e).line_text(e.rows - 2);
    t.ok(
        9947,
        e.config.prose
            && e.graphics()
            && e.prose_view().is_some()
            && labels(&e) == ["Prose View: on"]
            && status.contains("Prose"),
    );
    let mut e = notes();
    let v = e.prose_view().unwrap();
    let mut opt = options();
    opt.tab = v.options.tab;
    let h = v.metrics.line(&e.faces, "# Phase Three Title", opt);
    let col5 = pixel(h.rows[0].x(5)) as usize + 1;
    let r3 = v.visible().into_iter().find(|i| i.line == 3);
    t.ok(
        9948,
        v.hit(v.left + col5, v.y + 4) == Pos::new(0, 5)
            && r3.is_some_and(|r| {
                v.hit(
                    v.left + v.metrics.gutter + v.metrics.pad + 2,
                    v.y + r.y as usize + 4,
                )
                .line
                    == 3
            }),
    );
    let mut r = Renderer::default();
    let first = frame(&mut r, &e);
    t.ok(
        9949,
        r.strips.active()
            && has_caret(&r.strips)
            && placed(&r.strips, TEXT) >= 4
            && count(&first, "a=t,", TEXT) >= 4,
    );
    t.ok(9950, frame(&mut r, &e).is_empty());
    e.doc_mut().top.line = 1;
    frame(&mut r, &e);
    e.doc_mut().top.line = 0;
    t.ok(9951, !frame(&mut r, &e).contains("a=t,"));
    e.config.prose = false;
    e.config.graphics = false;
    frame(&mut r, &e);
    t.ok(
        9952,
        !r.strips.active() && r.strips.painter.counts().next().is_none(),
    );
}
pub(crate) fn python() -> Editor {
    let mut e = document(20, 64, "/tmp/example.py", "# sample\nWi = missing_name + 1");
    e.config.prose = true;
    e.issues.tools[Tool::Ruff as usize] = Some(true);
    e
}
pub(crate) fn issue(col: usize, severity: Severity) -> Diagnostic {
    Diagnostic {
        pos: Pos::new(1, col),
        severity,
        tool: Tool::Ruff,
        code: "F821".into(),
        message: "Undefined name".into(),
        span: (0, 0),
    }
}
fn lint(t: &mut Checks) {
    use Severity::{Error, Warning};
    let mut e = python();
    let mut r = Renderer::default();
    frame(&mut r, &e);
    let clean = |e: &Editor| {
        plan(e, e.prose_view().unwrap(), Theme::resolve(e))
            .remove(1)
            .key
    };
    let unmarked = clean(&e);
    let requested = crate::app::original_lint::requested(&e);
    e.attach_issues(vec![issue(5, Error)]);
    t.ok(
        9953,
        e.prose_view().is_some()
            && requested
            && matches!(e.issues.attached.as_slice(),[d] if d.severity==Error),
    );
    let err = clean(&e);
    let changed = frame(&mut r, &e);
    let quiet = frame(&mut r, &e);
    let interval = e.issues.attached[0].span;
    e.attach_issues(vec![]);
    let cleared = frame(&mut r, &e);
    t.ok(
        9954,
        count(&changed, "a=t,", TEXT) == 1
            && quiet.is_empty()
            && count(&cleared, "a=t,", TEXT) == 0
            && err.glyphs.iter().map(|g| g.ch).collect::<String>() == "Wi = missing_name + 1"
            && err.issues.len() == 1
            && interval == (5, 17),
    );
    e.attach_issues(vec![issue(5, Warning)]);
    let warn = clean(&e);
    e.attach_issues(vec![issue(5, Warning), issue(8, Error)]);
    let overlap = clean(&e);
    let v = e.prose_view().unwrap();
    let py = v.line(1);
    let at = |k: &Key, col| {
        let x = pixel(py.rows[0].x(col));
        k.issues
            .iter()
            .filter(|&&(_, a, b)| x >= a && x < b)
            .map(|i| i.0)
            .min()
    };
    let raster = |key| Painter::default().raster(&e.faces, key);
    let error_img = raster(&err);
    let warning_img = raster(&warn);
    let gutter = error_img
        .pixels
        .iter()
        .zip(&warning_img.pixels)
        .enumerate()
        .any(|(i, (a, b))| i % error_img.width < err.metrics.gutter && a != b);
    t.ok(
        9955,
        error_img.pixels != raster(&unmarked).pixels
            && error_img.pixels != warning_img.pixels
            && gutter
            && at(&overlap, 6) == at(&warn, 6)
            && at(&overlap, 9) == at(&err, 9)
            && at(&overlap, 17).is_none(),
    );
    e.attach_issues(vec![issue(5, Error)]);
    // Use actual wrapped fragments on either side of the diagnostic.
    let mut left = false;
    let mut middle = false;
    for width in 75..180 {
        let mut v = e.prose_view().unwrap();
        v.metrics.width = width;
        v.options.wrap = true;
        for (it, draw) in v.visible().into_iter().zip(plan(&e, v, Theme::resolve(&e))) {
            if it.line == 1 && it.row().end == 5 {
                left |= draw.key.issues.is_empty();
            }
            if it.line == 1 && (9..17).contains(&it.row().start) {
                middle |= !draw.key.issues.is_empty();
            }
        }
        if left && middle {
            break;
        }
    }
    e.doc_mut().left = 50;
    let offscreen = clean(&e);
    e.attach_issues(vec![]);
    let faces = &e.faces;
    t.ok(
        9956,
        left && middle
            && Painter::default().raster(faces, &offscreen).pixels
                == Painter::default().raster(faces, &clean(&e)).pixels,
    );
}
pub(crate) fn run(t: &mut Checks) {
    layout(t);
    menu(t);
    lint(t);
    preview(t);
    wrap(t);
    scroll(t);
    styles(t);
}

fn preview(t: &mut Checks) {
    let h = "# Live Title";
    let r = "Normal **bold** and [site](https://x.test)";
    let syntax = |s, k| {
        runs(s, k)
            .into_iter()
            .filter_map(|(s, flags)| (flags & SYNTAX != 0).then_some(s))
            .collect::<Vec<_>>()
    };
    let rich = syntax(r, Kind::Normal);
    t.ok(
        9978,
        syntax(h, Kind::H1).iter().any(|s| s == "# ")
            && rich.iter().any(|s| s == "**")
            && rich.iter().any(|s| s == "](https://x.test)")
            && syntax("- Bullet stays visible", Kind::Bullet).is_empty(),
    );
    let m = Metrics::new(10, 20, 5, 800);
    let layout = |s, hide| {
        m.line(&TextFaces::default(), s, Options { hide, ..options() })
            .rows
            .remove(0)
    };
    let title = layout(h, true);
    let links = layout(r, true);
    t.ok(
        9979,
        title.right < layout(h, false).right
            && links.right < layout(r, false).right
            && title.x(2) == title.origin
            && title.column(title.origin + SCALE) == 2
            && links.column(links.x(9) + SCALE) == 9,
    );
    let mut e = notes();
    let raw = |e: &Editor, i| {
        e.prose_view().unwrap().line(i).rows[0]
            .glyphs
            .iter()
            .any(|g| g.style & SYNTAX != 0)
    };
    let preview = raw(&e, 0) && !raw(&e, 1);
    e.config.prose_preview = false;
    t.ok(9980, preview && raw(&e, 1));
}

fn wrap(t: &mut Checks) {
    use crate::{
        input::{Key, Nav},
        original::panel::NONE,
    };
    let para = "This is a long proportional Markdown paragraph with **bold words** and `inlineCode` that must wrap cleanly across multiple visual rows without breaking words.";
    let narrow = Metrics::new(10, 20, 4, 280);
    let line = narrow.line(
        &TextFaces::default(),
        para,
        Options {
            wrap: true,
            ..options()
        },
    );
    let n = para.chars().count();
    t.ok(
        9981,
        line.rows.len() >= 3
            && line.rows[0].start == 0
            && line.rows.last().unwrap().end == n
            && line.rows.windows(2).all(|r| r[0].end == r[1].start)
            && line.row_at(0) == 0
            && {
                let row = &line.rows[1];
                let mid = row.start + 3.min((row.end - row.start).saturating_sub(1));
                line.row_at(mid) == 1 && row.column(row.x(mid) + SCALE / 2) == mid
            },
    );
    let mut e = document(
        18,
        32,
        "/tmp/notes.md",
        &format!("# Title\n{para}\nAfter paragraph.\n"),
    );
    e.config.prose = true;
    e.config.wrap = true;
    e.doc_mut().cursor = Pos::start(1);
    let v = e.prose_view().unwrap();
    let rows = v
        .visible()
        .into_iter()
        .filter(|r| r.line == 1)
        .collect::<Vec<_>>();
    t.ok(
        9982,
        rows.len() >= 2
            && rows[0].index == 0
            && !rows[0].last()
            && rows.last().unwrap().last()
            && {
                let hit = v.hit(
                    v.left + v.metrics.gutter + v.metrics.pad + 12,
                    v.y + rows[1].y as usize + 4,
                );
                hit.line == 1 && (rows[1].row().start..=rows[1].row().end).contains(&hit.col)
            },
    );
    e.update(Key::Nav(Nav::Down, NONE));
    t.ok(9983, e.doc().cursor.line == 1 && e.doc().cursor.col > 0);
    e.doc_mut().select(Pos::new(1, 5), Pos::new(1, n - 5));
    let v = e.prose_view().unwrap();
    let first = rows[0].row();
    let last = rows.last().unwrap().row();
    let selected = v
        .visible()
        .into_iter()
        .zip(plan(&e, v, Theme::resolve(&e)))
        .filter_map(|(it, s)| (it.line == 1).then_some(s.key.selection))
        .collect::<Vec<_>>();
    t.ok(
        9984,
        selected.first() == Some(&Some((pixel(first.x(5)), pixel(first.x(first.end)))))
            && selected.last() == Some(&Some((pixel(last.x(last.start)), pixel(last.x(n - 5))))),
    );
    let mut e = document(18, 32, "/tmp/notes.md", &format!("{para}\n"));
    e.config.prose = true;
    let raster = |pan| {
        let mut v = e.prose_view().unwrap();
        v.metrics = narrow;
        v.pan = pan;
        let key = plan(&e, v, Theme::resolve(&e)).remove(0).key;
        Painter::default().raster(v.faces, &key).pixels
    };
    let normal = raster(0);
    let shifted = raster(8);
    e.update(Key::Nav(Nav::End, NONE));
    let v = e.prose_view().unwrap();
    let hit = v.hit(v.left + v.metrics.gutter + v.metrics.pad + 4, v.y + 4);
    let moved = e.doc().left > 0 && hit.line == 0 && hit.col > 5;
    e.update(Key::Nav(Nav::Home, NONE));
    t.ok(
        9985,
        moved && e.doc().left == 0 && shifted.len() == normal.len() && shifted != normal,
    );
}
fn scroll(t: &mut Checks) {
    let headings = (1..=30)
        .map(|n| format!("# Heading {n}\n"))
        .collect::<String>();
    let tall = || {
        let mut e = document(12, 60, "/tmp/notes.md", &headings);
        e.config.prose = true;
        e
    };
    let mut e = tall();
    let h = e.prose_view().unwrap().metrics.line_height(Kind::H1);
    let mid = h - 4;
    let pos = [mid as isize, 4, -(h as isize)].map(|by| {
        e.scroll_text_pixels(by);
        (e.doc().top.line, e.doc().scroll_px)
    });
    t.eq(9986, pos, [(0, mid), (1, 0), (0, 0)]);
    let mut e = tall();
    e.doc_mut().cursor = Pos::start(8);
    e.ensure_visible();
    let v = e.prose_view().unwrap();
    t.ok(
        9987,
        v.top > 0
            && v.visible().iter().any(|item| {
                item.line == 8 && item.y + item.layout.height as isize <= v.height as isize
            }),
    );
    let mut e = tall();
    let thumb = |e: &Editor| {
        e.vertical_bar(e.layout())
            .map(|bar| bar.pixel_thumb(e, 10, 20).0)
    };
    let start = thumb(&e);
    e.scroll_text_pixels((h * 5) as isize);
    t.ok(9988, start.zip(thumb(&e)).is_some_and(|(a, b)| b > a));
}
fn styles(t: &mut Checks) {
    use crate::vector::font::text::embedded;
    let m = Metrics::new(10, 20, 5, 800);
    let rich = "Reg **Bold** *Ital* ***Both***";
    let head = "# Real Bold Heading";
    let mut e = document(14, 80, "/tmp/n.md", &format!("{rich}\n{head}"));
    e.config.prose = true;
    e.config.prose_preview = false;
    let mut view = e.prose_view().unwrap();
    view.metrics = m;
    let first = view.line(0);
    let row = &first.rows[0];
    let heading = view.line(1);
    let mut p = Painter::default();
    for strip in plan(&e, view, Theme::default()) {
        p.raster(&e.faces, &strip.key);
    }
    let styles = [0, 6, 14, 23].map(|i| row.glyphs.iter().find(|g| g.col == i).map(|g| g.face));
    t.ok(
        9989,
        styles == [Some(0), Some(1), Some(2), Some(3)]
            && p.counts().all(|(k, _)| !k.slant)
            && heading.rows[0]
                .glyphs
                .iter()
                .find(|g| g.col == 2)
                .is_some_and(|g| g.face == 1)
            && row.column(row.x(23) + SCALE) == 23,
    );
    let mut e = document(14, 80, "/tmp/n.md", "Fallback check");
    e.config.prose = true;
    e.faces.fallback.push(embedded(4).clone());
    e.faces.version = 42;
    let mut view = e.prose_view().unwrap();
    view.metrics = m;
    let k = plan(&e, view, Theme::default()).remove(0).key;
    let mut p = Painter::default();
    let image = p.raster(view.faces, &k);
    t.ok(
        9990,
        std::sync::Arc::ptr_eq(view.faces.face(9), embedded(4))
            && view.faces.version == 42
            && image.pixels.len() == m.width * m.line_height(Kind::Normal)
            && p.counts().any(|(_, n)| n > 0),
    );
}
