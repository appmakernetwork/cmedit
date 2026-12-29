//! DirViewSpec's graphical folder-menu checks. Inspect both the RGBA
//! images before transport and the placements surviving real frame diffs.
use super::{Editor, Image, Label, Plan, Rect, Style, Theme, menu_fits, plan, strips};
use crate::{
    folder::original_dir_sort::{entry, folder, right},
    input::{Key, Nav},
    original::{
        Checks,
        dir_view::{explorer, on_file, shown},
        editor::{lines, screen},
        folder_pixels::{FOLDER, kitty, places, unplaced},
        panel::{NONE, press},
    },
    picture::font::{Align, Font},
    render::{
        Renderer,
        glyphs::Painter,
        original_frames::tiles,
        original_overlay::kitty::{count, frame},
        tiles::label_width,
    },
    vt::Vt,
};
fn glyphs(p: &Painter) -> usize {
    p.counts().map(|(_, n)| n).sum()
}
fn labels(t: &mut Checks) {
    let e = shown();
    let name = "Documents";
    let width = |dir| label_width(&e, &entry(name, dir, 0)).unwrap() * 16.;
    let regular = Font::fine(false);
    let mut prev = None;
    let mut plain = 0.;
    for c in name.chars() {
        let (kern, w) = regular.advance(prev, c, 16., true);
        prev = Some(c);
        plain += kern + w;
    }
    t.ok(
        9016,
        width(true) > width(false) && (width(false) - plain).abs() < 0.001,
    );
    let draw = |p: &mut Painter, w: usize, h: usize, size: f32, s: &str| {
        let mut image = strips::empty(w, h);
        p.label(
            &mut image,
            Rect { x: 0, y: 0, w, h },
            s,
            Label {
                size,
                align: Align::Center,
                bold: false,
                color: [216, 216, 216, 255],
            },
        );
        image.pixels
    };
    let a = |p: &mut Painter| draw(p, 128, 16, 13., "EditorState.hs");
    let b = |p: &mut Painter| draw(p, 192, 24, 19., "Makefile");
    let mut painter = Painter::default();
    let first = a(&mut painter);
    let initial = glyphs(&painter);
    let again = a(&mut painter);
    let cached = glyphs(&painter);
    let other = b(&mut painter);
    let last = glyphs(&painter);
    t.eq(
        9044,
        [
            first == a(&mut Painter::default()),
            again == first,
            other == b(&mut Painter::default()),
            initial > 0,
            cached == initial,
            last > 0 && last < initial,
        ],
        [true; 6],
    );
}
fn colors(t: &mut Checks) {
    let mut e = on_file();
    e.config.theme = "auto".into();
    let original = plan(&e).unwrap().theme;
    e.caps.receive("]4;4;rgb:8181/a2a2/bebe\x1b\\");
    let p = plan(&e).unwrap().theme;
    let mut vt = Vt::new(2, 8, 0);
    vt.feed(b"\x1b[34ma\x1b[38;5;4mb\x1b[37mc");
    let row = vt.view(0, 0);
    let fg = |theme: Theme, i: usize| theme.rgb(Style::Terminal(row[i].paint)).0;
    let blue = [0x81, 0xa2, 0xbe];
    t.eq(
        9036,
        [fg(p, 0), fg(p, 1), fg(original, 0), fg(p, 2)],
        [blue, blue, [0, 0, 238], [229; 3]],
    );
    t.eq(
        9037,
        [
            p.rgb(Style::MenuSelected).1,
            original.rgb(Style::MenuSelected).1,
        ],
        [blue, [0, 0, 238]],
    );
    e.config.theme = "flashbang".into();
    let light = plan(&e).unwrap().theme;
    e.config.theme = "midnight".into();
    t.ok(
        9048,
        plan(&e).unwrap().theme.rgb(Style::MenuItem).1 != light.rgb(Style::MenuItem).1,
    );
}
fn dimensions(t: &mut Checks) {
    let mut e = on_file();
    kitty(&mut e);
    e.caps.force_cell((2000, 2000));
    t.ok(
        9032,
        plan(&e).is_none()
            && e.caps.pixels().is_some()
            && e.menu.as_ref().is_some_and(|m| m.open)
            && lines(&e).iter().any(|s| s.contains("Duplicate")),
    );
    let n = usize::MAX;
    e.caps.force_cell((n, n));
    t.ok(
        9033,
        plan(&e).is_none()
            && !crate::formats::image::fits_pixels(4 * 1024 * 1024, n / 2, 4)
            && !menu_fits(n / 2, 4),
    );
    t.ok(
        9053,
        !menu_fits(0, 20) && !menu_fits(4096, 4096) && !menu_fits(n / 2, 4),
    );
}
fn rendered(r: &mut Renderer, e: &Editor) -> (Plan, Image) {
    r.frame(e);
    let p = r.folder_menu.old.unwrap();
    let cells = r.folder_menu.cells.as_deref().unwrap();
    let image = p.menu_image(e, &mut r.strips, cells);
    (p, image)
}
fn rgba(t: &mut Checks) {
    let mut e = on_file();
    kitty(&mut e);
    let mut r = Renderer::default();
    let (p, a) = rendered(&mut r, &e);
    let rect = e.menu.as_ref().unwrap().rect(e.rows, e.cols).0;
    t.ok(
        9046,
        p.rect == rect
            && a.width == rect.w * 10
            && a.height == rect.h * 20
            && r.folder_menu.kitty(),
    );
    let old = r.folder_menu.cells.clone();
    e.update(Key::Nav(Nav::Down, NONE));
    let (q, b) = rendered(&mut r, &e);
    let fresh = rendered(&mut Renderer::default(), &e).1;
    t.ok(
        9047,
        p == q && old != r.folder_menu.cells && b.pixels == fresh.pixels,
    );
    t.ok(
        9050,
        a.pixels.len() == a.width * a.height
            && b.pixels.len() == a.width * a.height
            && a.pixels != b.pixels,
    );
    t.eq(
        9051,
        (
            a.pixels[0][3] < 255,
            a.pixels[a.width * (a.height / 2) + a.width / 2][3],
        ),
        (true, 255),
    );
    let mut s = on_file();
    s.config.theme = "auto".into();
    s.caps.receive("]11;#0c2238\x1b\\");
    let (plan, c) = rendered(&mut Renderer::default(), &s);
    t.ok(
        9049,
        plan.protocol == crate::caps::Protocol::Sixel
            && plan.theme.rgb(Style::Text).1 == [12, 34, 56],
    );
    t.ok(
        9052,
        c.pixels.len() == a.width * a.height && c.pixels[0][3] == 255,
    );
}
fn damage(t: &mut Checks) {
    let mut e = on_file();
    let a = screen(&e);
    e.status = "changed status".into();
    let b = screen(&e);
    let area = Rect {
        x: 2,
        y: 2,
        w: 10,
        h: 5,
    };
    let status = Rect {
        x: 0,
        y: e.rows - 2,
        w: 20,
        h: 1,
    };
    t.ok(
        9038,
        !b.changed(&a, area) && b.changed(&a, status) && !b.can_diff(&Default::default()),
    );
    let mut r = Renderer::default();
    let rect = plan(&e).unwrap().rect;
    let first = r.frame(&e).matches("\x1bP").count();
    t.ok(9039, first > 1 && r.folder_menu.sixel());
    t.ok(9040, !r.frame(&e).contains("\x1bP"));
    // Damage a cell under the panel while keeping selection and
    // menu content identical. A Sixel terminal loses that patch.
    r.previous.put(rect.y, rect.x, '?', Style::Notice);
    let expected = format!("\x1b[{};{}H\x1bP", rect.y + 1, rect.x + 1);
    let wire = r.frame(&e);
    t.ok(9041, wire.contains(&expected));
    let n = glyphs(&r.strips.painter);
    t.ok(
        9042,
        r.folder_menu.cells.as_ref().is_some_and(|v| !v.is_empty()) && (1..=240).contains(&n),
    );
    e.menu = None;
    e.doc_mut().folder = None;
    r.invalidate();
    let erased = r.frame(&e);
    let clear = erased.contains("\x1b[2J") && !erased.contains("\x1bP");
    t.ok(
        9043,
        r.folder_menu.old.is_none()
            && r.folder_menu.cells.as_ref().is_none_or(Vec::is_empty)
            && glyphs(&r.strips.painter) == 0,
    );
    t.ok(9045, first > 1 && clear && !r.folder_menu.sixel());
}
pub(crate) fn run(t: &mut Checks) {
    dimensions(t);
    labels(t);
    colors(t);
    rgba(t);
    damage(t);
    occlusion(t);
}

fn occlusion(t: &mut Checks) {
    fn start(kit: bool) -> Editor {
        let mut e = explorer(shown());
        if kit {
            kitty(&mut e)
        }
        e.explorer.focused = false;
        e.update(Key::Mouse(press(4, 6, 1)));
        e
    }
    let mut e = start(true);
    let grid = e.grid().unwrap();
    let mut renderer = Renderer::default();
    let all = places(&frame(&mut renderer, &e), FOLDER);
    right(&mut e, 18, 6);
    let menu = e.menu.as_ref().unwrap().rect(e.rows, e.cols).0;
    let rect = |i| grid.rect(0, i).unwrap();
    let overlaps = |r: Rect| {
        r.x < menu.x + menu.w && menu.x < r.x + r.w && r.y < menu.y + menu.h && menu.y < r.y + r.h
    };
    let (covered, free): (Vec<_>, Vec<_>) = (0..folder(&e).entries.len())
        .filter(|&i| grid.rect(0, i).is_some())
        .partition(|&i| overlaps(rect(i)));
    let visible = tiles(&e);
    t.ok(
        9054,
        plan(&e).is_none() && !covered.is_empty() && !free.is_empty() && !visible.is_empty(),
    );
    let cells = screen(&e);
    let chars = |r: Rect| {
        (r.y..r.y + r.h)
            .flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)))
            .map(|(x, y)| cells.cells[y * cells.cols + x].ch)
            .collect::<String>()
    };
    let glyph = |i| chars(grid.icon(rect(i)).unwrap()).contains(['▰', '■', '▲']);
    t.eq(
        9055,
        (
            free.iter()
                .all(|&i| !glyph(i) && !chars(rect(i)).contains(&folder(&e).entries[i].name)),
            covered.iter().any(|&i| glyph(i)),
        ),
        (true, true),
    );
    let opened = frame(&mut renderer, &e);
    let slot = |i: usize| i as u32 + 1;
    let has = |i| all.iter().any(|p| p.slot == slot(i));
    t.ok(
        9056,
        !all.is_empty() && covered.iter().chain(&free).all(|&i| has(i)),
    );
    let stays = |i| {
        all.iter()
            .any(|p| p.slot == slot(i) && !unplaced(&opened, p))
    };
    let retained =
        |wire: &str| count(wire, "a=t,", FOLDER) == 0 && count(wire, "a=d,d=I,", FOLDER) == 0;
    let removed = |i| {
        all.iter()
            .filter(|p| p.slot == slot(i) || p.slot == slot(i) + 100000)
            .all(|p| unplaced(&opened, p))
    };
    t.eq(
        9057,
        [
            !opened.is_empty(),
            covered.iter().all(|&i| removed(i)),
            free.iter().all(|&i| stays(i)),
            retained(&opened),
        ],
        [true; 4],
    );
    e.update(Key::Esc);
    let closed = frame(&mut renderer, &e);
    let again = places(&closed, FOLDER);
    t.ok(
        9058,
        !again.is_empty()
            && covered
                .iter()
                .chain(&free)
                .all(|&i| stays(i) || again.iter().any(|p| p.slot == slot(i)))
            && retained(&closed),
    );
    let mut e = start(false);
    let mut six = Renderer::default();
    let before = tiles(&e);
    six.frame(&e);
    right(&mut e, 18, 6);
    let placed = tiles(&e);
    let damage = six.frame(&e).contains("\x1b[2J");
    let still = |i| placed.iter().any(|(k, is_label, _)| !is_label && *k == i);
    t.eq(
        9059,
        [
            covered
                .iter()
                .chain(&free)
                .all(|&i| before.iter().any(|(k, label, _)| !label && *k == i)),
            covered.iter().all(|&i| !still(i)),
            free.iter().all(|&i| still(i)),
            damage,
        ],
        [true; 4],
    );
    e.update(Key::Esc);
    t.ok(9060, six.frame(&e).contains("\x1bP") && tiles(&e) == before);
}

#[test]
fn changed_cell_below_last_tile_repairs_only_the_sixel_popup() {
    let e = on_file();
    let rect = plan(&e).unwrap().rect;
    let mut r = Renderer::default();
    let header = format!("\x1b[{};{}H\x1bP", rect.y + 1, rect.x + 1);
    assert!(r.frame(&e).contains(&header));
    let (x, y) = (rect.x + 1, rect.y + rect.h - 2);
    assert!(!tiles(&e).iter().any(|(_, _, area)| area.contains(x, y)));
    r.previous.put(y, x, '?', Style::Notice);
    let wire = r.frame(&e);
    assert!(
        wire.contains(&header),
        "the overwritten menu patch must be restored"
    );
    assert_eq!(wire.matches("\x1bP").count(), 1);
    assert!(!r.frame(&e).contains("\x1bP"));
    r.previous.put(0, 0, '?', Style::Notice);
    assert!(!r.frame(&e).contains("\x1bP"));
}
