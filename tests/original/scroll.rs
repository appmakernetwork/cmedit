//! Spec.hs scroll geometry, horizontal wheel reports and hit testing.
//! Target positions follow the Haskell suite's independent integer formula.
use super::{Editor, mouse::Drag, scroll::Bar};
use crate::{
    config::Config,
    csv::{Cell, Table},
    input::{Button, Decoder, Key, Mods, Mouse, Nav},
    original::{
        Checks,
        editor::{editor, load, screen},
    },
};
fn csv(text: &str) -> Editor {
    let mut e = editor("");
    load(&mut e, "/tmp/w.csv", text);
    e
}
fn table(e: &Editor) -> &Table {
    e.doc().table.as_ref().unwrap()
}
fn grid(e: &mut Editor) -> &mut Table {
    e.doc_mut().table.as_mut().unwrap()
}
fn xy(t: &Table) -> (usize, usize) {
    (t.left, t.x_off)
}
fn mouse(x: usize, y: usize, pressed: bool, drag: bool) -> Mouse {
    Mouse {
        x,
        y,
        pressed,
        drag,
        button: Button::Left,
        clicks: 1,
        mods: Mods::default(),
    }
}
fn click(e: &mut Editor, x: usize, y: usize, press: bool, drag: bool) {
    e.update(Key::Mouse(mouse(x, y, press, drag)));
}
fn captured(e: &Editor) -> bool {
    matches!(e.drag, Drag::Scroll(_))
}
fn hbar(e: &Editor) -> Option<Bar> {
    e.horizontal_bar(e.layout(), None)
}
fn vbar(e: &Editor) -> Option<Bar> {
    e.vertical_bar(e.layout())
}
fn wheel(t: &mut Checks) {
    use Button::*;
    for (id, k, button) in [(3622, 66, WheelLeft), (3623, 67, WheelRight)] {
        let keys = Decoder::default().feed(format!("\x1b[<{k};5;5M").as_bytes(), false);
        t.ok(id, matches!(&keys[..],[Key::Mouse(m)] if m.button==button));
    }
    let wheel = |button, shift| {
        Key::Mouse(Mouse {
            button,
            mods: Mods {
                shift,
                ..Default::default()
            },
            ..mouse(40, 10, true, false)
        })
    };
    let wide = || editor(&vec!["x".repeat(300); 5].join("\n"));
    let mut e = wide();
    e.update(wheel(WheelDown, true));
    t.eq(3624, e.doc().left, 6);
    t.ok(3625, e.doc().cursor.col >= 6);
    e.update(wheel(WheelUp, true));
    t.eq(3626, e.doc().left, 0);
    let mut e = wide();
    e.update(wheel(WheelDown, false));
    t.eq(3627, e.doc().top.line, 3);
    let mut e = wide();
    e.update(wheel(WheelRight, false));
    t.eq(3628, e.doc().left, 6);
    let mut e = wide();
    e.config.wrap = true;
    e.update(wheel(WheelRight, false));
    t.eq(3629, e.doc().left, 0);
    let mut e = csv("a,b,c\n1,2,3");
    e.update(wheel(WheelDown, true));
    t.eq(3630, table(&e).current.col, 1);
    e.update(wheel(WheelLeft, false));
    t.eq(3631, table(&e).current.col, 0);
}
fn big() -> Editor {
    editor(
        &(1..=300)
            .map(|i| format!("l{i}"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}
fn vertical(t: &mut Checks) {
    t.ok(3632, vbar(&editor("hi")).is_none());
    let mut e = big();
    let bar = vbar(&e).unwrap();
    t.eq(3633, bar.rect.x, 79);
    t.eq(3634, (bar.rect.y, bar.rect.h), (1, 20));
    t.eq(3635, (bar.total, bar.offset), (300, 0));
    let (top, n) = bar.thumb();
    t.ok(3636, top == 0 && (1..20).contains(&n));
    let s = screen(&e);
    let track = (1..=20)
        .map(|i| s.cells[i * s.cols + 79].ch)
        .collect::<String>();
    t.ok(3641, track.contains('█') && track.contains('│'));
    click(&mut e, 79, 20, true, false);
    t.ok(3637, e.doc().top.line > 200);
    t.ok(3638, captured(&e));
    click(&mut e, 79, 1, true, true);
    t.eq(3639, e.doc().top.line, 0);
    click(&mut e, 79, 1, false, false);
    t.ok(3640, !captured(&e));
    let mut e = csv(&(1..=200).fold("h1,h2".to_string(), |mut s, i| {
        s.push_str(&format!("\n{i},{i}"));
        s
    }));
    t.ok(3642, vbar(&e).is_some());
    click(&mut e, 79, 20, true, false);
    t.ok(3643, table(&e).current.row > 100);
}
const SMALL: &str = "a,bb,ccc\ndddd,e,f";
fn offsets(t: &mut Checks) {
    let mut e = csv(SMALL);
    let g = grid(&mut e);
    g.user_widths.insert(1, 20);
    let widths = [g.width(0), g.width(1), g.width(2)];
    let starts = [0, widths[0] + 1, widths[0] + widths[1] + 2];
    let total = starts[2] + widths[2] + 1;
    let expected = |x: usize| {
        (0..3)
            .find(|&i| x >= starts[i] && x <= starts[i] + widths[i])
            .map_or((2, 0), |i| (i, x - starts[i]))
    };
    t.ok(
        3644,
        (0..=total + 3).all(|x| {
            g.pan_to(x);
            xy(g) == expected(x)
        }),
    );
    g.pan_to(0);
    t.eq(3645, xy(g), (0, 0));
    // Rust clamps before pan_to, while translating the captured pointer.
    // Start well into the track and drag 40 cells left of its origin.
    let mut shifted = csv(SMALL);
    shifted.resize(24, 64);
    shifted.listed(
        crate::browser::Target::Explorer,
        "/tmp".into(),
        vec![],
        true,
    );
    shifted.explorer.width = 40;
    grid(&mut shifted).user_widths.insert(1, 20);
    grid(&mut shifted).pan_to(10);
    let bar = hbar(&shifted).unwrap();
    let x = bar.rect.x;
    let y = bar.rect.y;
    click(&mut shifted, x + bar.thumb().0, y, true, false);
    let grabbed = captured(&shifted);
    click(&mut shifted, x - 40, y, true, true);
    t.eq(3646, (grabbed, xy(table(&shifted))), (true, (0, 0)));
    t.ok(
        3647,
        (0..=total + 3).all(|x| {
            g.pan_to(x);
            g.x_off <= widths[g.left]
        }),
    );
    t.ok(
        3648,
        (0..total).all(|x| {
            g.pan_to(x);
            starts[g.left] + g.x_off == x
        }),
    );
    for (id, left, off, want) in [(3649, 1, 3, (1, 3)), (3650, 0, 5, (2, 0))] {
        let mut e = csv(SMALL);
        let g = grid(&mut e);
        g.current = Cell::new(1, 2);
        g.left = left;
        g.x_off = off;
        g.ensure_visible(6 + g.gutter(), 5, false);
        t.eq(id, xy(g), want);
    }
}
fn target(bar: Bar, rel: usize) -> usize {
    let w = bar.rect.w;
    let n = bar.total;
    let thumb = (w * w / n.max(1)).clamp(1, w);
    let max = n.saturating_sub(w);
    (rel * max / (w - thumb).max(1)).min(max)
}
fn horizontal(t: &mut Checks) {
    let mut short = editor("hi\nbye");
    t.ok(3651, hbar(&short).is_none());
    let mut e = editor(&"\t".repeat(30));
    let l = e.layout();
    let b = hbar(&e).unwrap();
    t.eq(3652, b.rect.y, l.terminal_top - 1);
    t.eq(3653, b.rect.x, l.left);
    t.eq(3654, b.rect.w, l.cols - 1 - b.rect.x);
    t.eq(3655, b.total, 120);
    t.eq(3656, b.offset, 0);
    short.doc_mut().left = 5;
    t.ok(3657, hbar(&short).is_some());
    t.eq(3658, hbar(&short).map(|b| b.offset), Some(5));
    e.config.vertical_bar = false;
    t.eq(3659, hbar(&e).map(|b| b.rect.w), Some(b.rect.w + 1));
    let mut e = csv(SMALL);
    grid(&mut e).user_widths.insert(1, 20);
    grid(&mut e).pan_to(10);
    let l = e.layout();
    let b = hbar(&e);
    let g = table(&e);
    t.eq(3660, b.map(|b| b.rect.y), Some(l.terminal_top - 1));
    t.eq(3661, b.map(|b| b.rect.x), Some(l.left + g.gutter()));
    t.eq(
        3662,
        b.map(|b| b.rect.w),
        Some(l.cols - 1 - l.left - g.gutter()),
    );
    t.eq(
        3663,
        b.map(|b| b.total),
        Some((0..g.cols()).map(|i| g.width(i) + 1).sum()),
    );
    t.eq(3664, b.map(|b| b.offset), Some(10));

    let mut e = editor(&"x".repeat(300));
    let b = hbar(&e).unwrap();
    let (x, y) = (b.rect.x, b.rect.y);
    let line = screen(&e).line_text(y);
    t.ok(3671, line.contains('█') && line.contains('─'));
    click(&mut e, x + 40, y, true, false);
    let first = e.doc().left;
    t.eq(3665, first, target(b, 40));
    t.ok(3666, captured(&e));
    click(&mut e, x + 60, y, true, true);
    t.eq(3667, e.doc().left, target(b, 60));
    t.ok(3668, e.doc().left != first);
    click(&mut e, x + 60, y, false, false);
    t.ok(3669, !captured(&e));
    t.eq(3670, e.doc().left, target(b, 60));

    let wide = format!("{}\n1,2,3", ["A", "B", "C"].map(|s| s.repeat(34)).join(","));
    let mut e = csv(&wide);
    let b = hbar(&e).unwrap();
    let (x, y) = (b.rect.x, b.rect.y);
    let offset = |n| {
        let mut v = csv(&wide);
        grid(&mut v).pan_to(target(b, n));
        xy(table(&v))
    };
    click(&mut e, x + 5, y, true, false);
    t.ok(3672, captured(&e));
    t.eq(3673, xy(table(&e)), offset(5));
    let g = table(&e);
    t.ok(3674, g.x_off > 0);
    let col = g.columns(e.layout().view.width)[0];
    t.eq(
        3675,
        col.x as isize - col.skip as isize,
        g.gutter() as isize - g.x_off as isize,
    );
    click(&mut e, x + 60, y, true, true);
    t.eq(3676, xy(table(&e)), offset(60));
    click(&mut e, x + 60, y, false, false);
    t.ok(3677, !captured(&e));
}
fn settings(t: &mut Checks) {
    let mut e = editor("");
    let on = e.layout();
    t.ok(3678, on.hbar);
    e.config.horizontal_bar = false;
    let off = e.layout();
    t.ok(3679, !off.hbar);
    t.eq(3680, off.view.height, on.view.height + 1);
    let mut e = editor("");
    e.config.wrap = true;
    t.ok(3681, !e.layout().hbar);
    let mut e = csv("a,b\n1,2");
    e.config.wrap = true;
    t.ok(3682, e.layout().hbar);
    let mut e = editor("");
    e.config.vertical_bar = false;
    t.ok(3683, !e.layout().vbar);
    let mut b = big();
    b.config.vertical_bar = false;
    t.ok(3684, vbar(&b).is_none());
    t.eq(3685, e.layout().view.width, on.view.width + 1);
    let toggle = |e: &mut Editor, i| {
        e.settings.as_mut().unwrap().selected = i;
        e.update(Key::Nav(Nav::Right, Mods::default()));
    };
    let mut e = editor("");
    load(&mut e, "/tmp/hb.txt", "hello");
    e.update(Key::Ctrl(','));
    toggle(&mut e, 7);
    let v = e.config.vertical_bar;
    t.ok(3686, !v);
    t.ok(3689, !e.layout().vbar);
    toggle(&mut e, 7);
    t.ok(3687, e.config.vertical_bar);
    toggle(&mut e, 7);
    toggle(&mut e, 8);
    t.ok(3688, !e.config.horizontal_bar);
    t.ok(3690, !e.layout().hbar);
    t.ok(3691, !v && !e.config.horizontal_bar);
    e.update(Key::Esc);
    t.ok(
        3692,
        e.settings.is_none() && e.config.vertical_bar && e.config.horizontal_bar,
    );
    let mut c = Config::default();
    let w = c.apply("scrollbar-vertical = off\nscrollbar-horizontal = off\n");
    t.ok(3693, !c.vertical_bar);
    t.ok(3694, !c.horizontal_bar);
    t.ok(3695, w.is_empty());
    let both = Config {
        vertical_bar: false,
        horizontal_bar: false,
        ..Default::default()
    };
    let mut c = Config::default();
    c.apply(&crate::settings::rewrite("", &both));
    t.eq(3696, c, both);
}
pub(crate) fn run(t: &mut Checks) {
    wheel(t);
    vertical(t);
    offsets(t);
    horizontal(t);
    settings(t);
    sorts(t);
}

fn sorts(t: &mut Checks) {
    let sort = |e: &mut Editor| {
        e.update(Key::Alt('s'));
    };
    let col = |e: &Editor, c| {
        (0..table(e).rows())
            .map(|r| table(e).value(&e.doc().buffer, Cell::new(r, c)))
            .collect::<Vec<_>>()
    };
    let base = || {
        let mut e = csv("name,n\nbravo,2\nalpha,10\ncharlie,9");
        e.update(Key::Nav(Nav::Right, Mods::default()));
        e
    };
    let mut e = base();
    t.ok(3697, e.config.freeze);
    sort(&mut e);
    t.eq(3698, col(&e, 1), ["n", "2", "9", "10"]);
    t.ok(3699, e.doc().modified());
    sort(&mut e);
    t.eq(3700, col(&e, 1), ["n", "10", "9", "2"]);
    let mut e = base();
    grid(&mut e).current = Cell::new(2, 1);
    sort(&mut e);
    t.eq(3701, table(&e).current.row, 3);
    let mut e = base();
    sort(&mut e);
    e.update(Key::Ctrl('z'));
    t.eq(3702, col(&e, 0), ["name", "bravo", "alpha", "charlie"]);
    let mut e = editor("x");
    sort(&mut e);
    t.ok(3704, e.status.contains("table view"));
    let iso = "h\n2024-01-15\n2023-12-01\n2024-02-01";
    for (id, text, want) in [
        (3703, "h\nBeta\n\nalpha", "h\nalpha\nBeta\n"),
        (
            3705,
            "h\n\"1,000\"\n500\n\"2,500\"\n50",
            "h\n50\n500\n1,000\n2,500",
        ),
        (3706, "h\n$100\n\"$1,000\"\n\n$50", "h\n$50\n$100\n$1,000\n"),
        (3707, "h\n50%\n5%\n12.5%", "h\n5%\n12.5%\n50%"),
        (3708, iso, "h\n2023-12-01\n2024-01-15\n2024-02-01"),
        (
            3709,
            "h\n15/01/2024\n01/12/2023\n01/02/2024",
            "h\n01/12/2023\n15/01/2024\n01/02/2024",
        ),
        (
            3710,
            "h\n01/13/2024\n12/01/2023\n02/01/2024",
            "h\n12/01/2023\n01/13/2024\n02/01/2024",
        ),
        (
            3711,
            "h\n2:30 PM\n9:00 AM\n11:59 PM",
            "h\n9:00 AM\n2:30 PM\n11:59 PM",
        ),
        (
            3712,
            "h\n2024-01-15T10:00:00\n2024-01-15T09:59:59\n2024-01-14T23:00:00",
            "h\n2024-01-14T23:00:00\n2024-01-15T09:59:59\n2024-01-15T10:00:00",
        ),
        (
            3713,
            "h\nnot a date\n2024-02-01\n2024-01-15",
            "h\n2024-01-15\n2024-02-01\nnot a date",
        ),
        (3714, iso, "h\n2024-02-01\n2024-01-15\n2023-12-01"),
    ] {
        let mut e = csv(text);
        sort(&mut e);
        if id == 3714 {
            sort(&mut e)
        }
        t.eq(id, col(&e, 0), want.split('\n').collect::<Vec<_>>());
    }
}
