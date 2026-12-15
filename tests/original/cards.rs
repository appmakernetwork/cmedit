//! Original wordmark and help card, with guard rows and columns around
//! the logical canvas. A write beyond the canvas must be detectable.
use super::{Cell, Screen, about, help};
use crate::{
    dialog::{ABOUT_HEIGHT, ABOUT_LAST, Dialog, Kind, Rect},
    editor::Editor,
    input::{Key, Mods},
    menu::Action,
    original::{
        Checks,
        editor::{editor, keys},
    },
    width::char_width,
};
fn marks(s: &Screen, background: &Cell) -> Vec<(usize, usize, Cell)> {
    s.cells
        .iter()
        .enumerate()
        .filter(|(_, c)| *c != background)
        .map(|(i, c)| (i % s.cols, i / s.cols, c.clone()))
        .collect()
}
fn frame(w: usize, n: u8) -> Vec<(usize, usize, Cell)> {
    let mut s = Screen::default();
    s.reset(ABOUT_HEIGHT + 6, w + 12);
    let bg = s.cells[0].clone();
    about::draw(&mut s, 3, 6, w, n);
    marks(&s, &bg)
}
fn logo(t: &mut Checks) {
    let fits = |w| {
        (0..=ABOUT_LAST + 3).all(|n| {
            frame(w, n)
                .iter()
                .all(|(x, y, _)| (6..6 + w).contains(x) && (3..3 + ABOUT_HEIGHT).contains(y))
        })
    };
    t.ok(3334, fits(51));
    let end = frame(51, ABOUT_LAST);
    t.ok(3335, end == frame(51, ABOUT_LAST + 50));
    let x = || end.iter().map(|p| p.0);
    t.ok(
        3336,
        x().max()
            .zip(x().min())
            .is_some_and(|(hi, lo)| hi - lo >= 30),
    );
    t.ok(3337, fits(20));
    let mut e = editor("");
    e.action(Action::About);
    let d = e.dialog.as_mut().unwrap();
    t.eq(3338, d.about_frame(24), Some(0));
    for _ in 0..ABOUT_LAST + 10 {
        d.advance_about(d.about_frame(24).unwrap());
    }
    t.ok(
        3339,
        d.about_frame(24) == Some(ABOUT_LAST) && !d.advance_about(ABOUT_LAST),
    );
    // The Rust layout reserves rows separately from the message string.
    t.ok(
        3340,
        d.rect(24, 80).h >= ABOUT_HEIGHT + 4 + d.message.lines().count(),
    );
    t.ok(
        3341,
        d.message
            .contains(concat!("CMeDit Rust ", env!("CARGO_PKG_VERSION"))),
    );
}
fn card(w: usize) -> (Vec<(usize, usize, Cell)>, bool) {
    let r = Rect {
        x: 4,
        y: 3,
        w: w + 4,
        h: 29,
    };
    let d = Dialog::help();
    let card = d.card(r, 0);
    let height = card.height;
    let mut s = Screen::default();
    s.reset(r.h + 6, r.w + 40);
    let bg = s.cells[0].clone();
    help::draw(&mut s, r, card, "F9");
    let body = marks(&s, &bg);
    let fits = body
        .iter()
        .all(|(x, y, _)| (6..6 + w).contains(x) && (4..4 + height).contains(y));
    (body, fits)
}
pub(crate) fn run(t: &mut Checks) {
    logo(t);
    themes(t);
    preferences(t);
    let mut e = Editor::new(30, 100, Default::default());
    let f1 = Key::Function(1, Mods::default());
    e.update(f1.clone());
    let d = e.dialog.as_ref().unwrap();
    t.eq(3342, &d.kind, &Kind::Help(0));
    t.eq(3343, d.buttons[d.focus].as_str(), "Close");
    let c = d.card(d.rect(30, 100), 0);
    t.ok(3344, c.height >= c.lines && d.message.is_empty());
    let (cells, fit) = card(71);
    t.ok(3345, !cells.is_empty());
    t.ok(3346, fit);
    t.ok(3347, card(40).1);
    t.ok(3348, cells.iter().all(|(_, _, c)| char_width(c.ch) == 1));
    e.update(Key::Enter);
    t.ok(3349, e.dialog.is_none());
    t.ok(3350, e.doc().path.is_none() && e.doc().buffer.is_empty());
    keys(&mut e, [f1, Key::Tab, Key::Enter]);
    let manual = |e: &Editor| matches!(e.doc().generated, crate::document::Generated::Manual);
    t.ok(3351, manual(&e));
    t.ok(3352, e.doc().readonly);
    let text = e.doc().buffer.text().into_owned();
    t.ok(3353, !text.is_empty());
    t.ok(3354, e.dialog.is_none());
    e.update(Key::Char('x'));
    t.ok(3355, e.doc().buffer.text() == text);
    t.ok(3356, !e.doc().modified());
    e.update(Key::Ctrl('n'));
    e.action(Action::Manual);
    t.eq(3357, e.docs.len(), 2);
    t.ok(3358, manual(&e));
    e.update(Key::Ctrl('w'));
    t.ok(3359, e.recents.is_empty());
    underline(t);
}

use super::{Style, theme::Theme};
use crate::{config::Config, dialog::THEME_CHOICES, input::Nav, original::editor::screen};

fn themes(t: &mut Checks) {
    let parsed = |s: &str| {
        let mut c = Config::default();
        let w = c.apply(s);
        (c, w)
    };
    let (light, w) = parsed("theme = light");
    t.eq(3568, &light.theme, "light-terminal");
    t.ok(3569, w.is_empty());
    t.ok(3570, Config::default().freeze);
    let off = parsed("freeze-header = off").0;
    t.ok(3571, !off.freeze);
    t.ok(
        3572,
        editor("").config.freeze && !Editor::new(24, 80, off).config.freeze,
    );
    t.ok(3573, !parsed("theme = solarized").1.is_empty());
    let py = |name: &str| {
        let mut e = editor("x = 42");
        e.doc_mut().path = Some("/w/a.py".into());
        e.config.theme = name.into();
        e
    };
    let light_style = Theme::Light(Default::default());
    let number = |t: Theme| t.paint(Style::Number);
    t.ok(3574, number(Theme::default()) != number(light_style));
    t.eq(
        3575,
        number(Theme::resolve(&py(&light.theme))),
        number(light_style),
    );
    let cell = |name: &str| {
        let s = screen(&py(name));
        s.theme.paint(s.cells[s.cols + 4].style)
    };
    t.ok(3576, cell("auto") != cell(&light.theme));
    let picker = || {
        let mut e = py("auto");
        e.update(Key::Alt('v'));
        let m = e.menu.as_mut().unwrap();
        m.selected = m
            .items
            .iter()
            .position(|v| v.action == Action::Theme)
            .unwrap();
        e.update(Key::Enter);
        e
    };
    let mut e = picker();
    t.ok(
        3577,
        e.dialog.as_ref().is_some_and(|d| d.kind == Kind::Theme),
    );
    t.eq(3578, e.dialog.as_ref().map(|d| d.focus), Some(0));
    let right = || Key::Nav(Nav::Right, Mods::default());
    keys(&mut e, [right(), right()]);
    t.ok(
        3579,
        Theme::resolve(&e) == light_style && e.config.theme == "auto",
    );
    e.update(Key::Enter);
    t.eq(3580, e.config.theme.as_str(), "light-terminal");
    t.ok(3581, e.dialog.is_none());
    t.ok(
        3582,
        e.menu_items(3)
            .iter()
            .any(|i| i.action == Action::Theme && i.label.contains("light")),
    );
    let mut e = picker();
    keys(&mut e, [right(), right(), Key::Esc]);
    t.ok(
        3583,
        e.config.theme == "auto" && Theme::resolve(&e) == Theme::default() && e.dialog.is_none(),
    );
    for (id, index, name) in [
        (3584, 7, "auto"),
        (3585, 3, "cherry-blossom"),
        (3598, 4, "flashbang"),
        (3599, 5, "midnight"),
        (3600, 6, "graphite"),
    ] {
        let mut e = picker();
        e.dialog.as_mut().unwrap().focus = index;
        e.update(Key::Enter);
        t.eq(id, e.config.theme.as_str(), name);
    }
    let config = |s: &str| parsed(&format!("theme = {s}")).0.theme;
    for (id, s, name) in [
        (3586, "cherry-blossom", "cherry-blossom"),
        (3587, "cherry", "cherry-blossom"),
        (3590, "flashbang", "flashbang"),
        (3591, "midnight", "midnight"),
        (3592, "dark-terminal", "dark-terminal"),
        (3593, "dark", "dark-terminal"),
        (3601, "graphite", "graphite"),
    ] {
        t.eq(id, config(s), name);
    }
    t.ok(3594, THEME_CHOICES.iter().all(|&s| config(s) == s));
    for (id, s) in [
        (3588, "cherry-blossom"),
        (3595, "flashbang"),
        (3596, "midnight"),
        (3602, "graphite"),
    ] {
        let scr = screen(&py(s));
        t.ok(
            id,
            scr.cells
                .iter()
                .all(|c| scr.theme.paint(c.style).bg & crate::vt::TRUE != 0),
        );
    }
    let keyword = |s: &str| Theme::resolve(&py(s)).paint(Style::Keyword);
    t.ok(3589, keyword("cherry-blossom") != keyword("light-terminal"));
    t.ok(3597, keyword("flashbang") != keyword("midnight"));
    t.ok(3603, keyword("graphite") != keyword("midnight"));
    let bg = |style| Theme::Graphite.rgb(style).1;
    let lum = |[r, g, b]: [u8; 3]| r as f64 * 0.3 + g as f64 * 0.59 + b as f64 * 0.11;
    t.ok(3604, lum(bg(Style::Menu)) < lum(bg(Style::Text)));
    let page = bg(Style::Text);
    t.ok(
        3605,
        page.iter().max().unwrap() - page.iter().min().unwrap() <= 4,
    );
    let d = Dialog::theme("auto");
    let rect = d.rect(24, 80);
    let buttons = d.button_positions(rect);
    let mut rows = buttons.iter().map(|b| b.y).collect::<Vec<_>>();
    rows.dedup();
    t.eq(3606, rows.len(), 2);
    t.ok(3607, rows.len() == 2 && rows[1] == rows[0] + 2);
    t.ok(
        3608,
        buttons.len() == d.buttons.len() && buttons.iter().all(|b| b.w > 0 && b.h == 1),
    );
    t.ok(3609, rect.w <= 78);
}
fn preferences(t: &mut Checks) {
    use crate::{
        editor::Effect,
        settings::{Line, ROWS},
    };
    let base = || {
        let mut e = editor("hello world");
        e.doc_mut().path = Some("/tmp/s.txt".into());
        e
    };
    let open = || {
        let mut e = base();
        e.update(Key::Ctrl(','));
        e
    };
    let mut e = base();
    e.update(Key::Alt('f'));
    let m = e.menu.as_mut().unwrap();
    m.selected = m
        .items
        .iter()
        .position(|it| it.action == Action::Key(Key::Ctrl(',')))
        .unwrap();
    e.update(Key::Enter);
    t.ok(
        3610,
        ROWS.iter()
            .all(|r| r.current(&Config::default()) < r.choices.len()),
    );
    t.ok(3611, e.settings.is_some());
    t.ok(3612, open().settings.is_some());
    e.resize(200, 120);
    let settings = e.settings.as_ref().unwrap();
    let g = settings.layout(200, 120);
    let indices = g
        .visible
        .iter()
        .filter_map(|l| {
            if let Line::Choice(i) = l {
                Some(*i)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let text = crate::original::editor::lines(&e).join("\n");
    t.ok(
        3613,
        indices.iter().copied().eq(0..ROWS.len())
            && text.contains("Save")
            && text.contains("Cancel"),
    );
    let cycle = |index| {
        let mut e = open();
        e.settings.as_mut().unwrap().selected = index;
        e.update(Key::Nav(Nav::Right, Mods::default()));
        e
    };
    let mut e = cycle(5);
    t.ok(
        3614,
        !base().config.numbers && e.config.numbers && e.layout().gutter > 0,
    );
    t.eq(3615, cycle(3).config.theme, "dark-terminal");
    e.update(Key::Esc);
    t.ok(3616, e.settings.is_none() && !e.config.numbers);
    let button = |e: &mut Editor, index| {
        e.settings.as_mut().unwrap().button = Some(index);
        e.update(Key::Enter)
    };
    let mut e = cycle(5);
    button(&mut e, 1);
    t.ok(3617, !e.config.numbers && e.settings.is_none());
    let mut e = cycle(5);
    let fx = button(&mut e, 0);
    t.ok(
        3618,
        fx == [Effect::SaveSettings] && e.settings.as_ref().is_some_and(|s| s.draft.numbers),
    );
    if fx == [Effect::SaveSettings] {
        e.settings_saved(Ok(()))
    }
    t.ok(3619, e.settings.is_none() && e.config.numbers);
    let mut e = base();
    keys(&mut e, [Key::Alt('z'), Key::Ctrl(',')]);
    t.ok(
        3620,
        e.settings
            .as_ref()
            .is_some_and(|s| ROWS[4].current(&s.draft) == 1),
    );
    t.ok(
        3621,
        button(&mut e, 0) == [Effect::SaveSettings]
            && e.settings.as_ref().is_some_and(|s| s.draft.wrap),
    );
}

fn underline(t: &mut Checks) {
    use crate::{
        buffer::Pos,
        lint::{Diagnostic, Severity, Tool},
        vt::{self, Paint},
    };
    let sgr = |on, color| {
        let mut s = String::new();
        Paint {
            flags: vt::CURL,
            ..Default::default()
        }
        .sgr_with(&mut s, on, color);
        s
    };
    let rgb = vt::TRUE | 0xc82828;
    let on = sgr(true, rgb);
    let off = sgr(false, rgb);
    t.ok(3831, on.contains("4:3"));
    t.ok(3832, on.contains("58:"));
    t.ok(3833, off.contains(";4"));
    t.ok(3834, !off.contains("4:3"));
    t.ok(3835, !off.contains("58"));
    t.ok(3836, sgr(true, 2).contains("58:5:1"));
    // The reference passes a colour to the line painter. The Rust painter
    // carries severity, resolving the theme's colour at emission time.
    let row = |s: &str, span| {
        let mut e = editor(s);
        e.attach_issues(vec![Diagnostic {
            pos: Pos::start(0),
            code: String::new(),
            message: String::new(),
            tool: Tool::Ruff,
            severity: Severity::Error,
            span,
        }]);
        e.issues.attached[0].span = span;
        let screen = screen(&e);
        let l = e.layout();
        let start = l.top * screen.cols + l.left;
        (screen.theme, screen.cells[start..start + 4].to_vec())
    };
    let (theme, cs) = row("abcd", (1, 3));
    let curl = |c: &Cell| theme.paint(c.style).flags & vt::CURL != 0;
    let color = |c: &Cell| {
        let mut s = String::new();
        theme.emit(c.style, true, &mut s);
        s.split_once("58:")
            .map(|(_, tail)| tail.trim_end_matches('m').to_string())
    };
    t.ok(3837, curl(&cs[1]));
    t.eq(3838, color(&cs[1]).as_deref(), Some("5:1"));
    t.eq(
        3839,
        theme.paint(cs[1].style).fg,
        theme.paint(cs[0].style).fg,
    );
    t.ok(3840, !curl(&cs[0]));
    t.eq(3841, color(&cs[0]), None);
    let (_, cs) = row("中x", (0, 1));
    for (i, c) in ['中', '\0', 'x'].into_iter().enumerate() {
        t.eq(3842 + i, cs[i].ch, c)
    }
    t.ok(3845, curl(&cs[0]));
    t.ok(3846, curl(&cs[1]));
    t.eq(3847, color(&cs[1]).as_deref(), Some("5:1"));
}
