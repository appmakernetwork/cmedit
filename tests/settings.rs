//! Exercise the Settings sheet as a user would, including mouse hit testing
//! through the editor's modal dispatcher.
use cmedit_rs::{
    config::Config,
    editor::{Editor, Effect, hint_positions},
    input::{Button, Key, Mods, Mouse, Nav},
    render::{Screen, Style, draw},
    settings::ROWS,
};

fn row(key: &str) -> usize {
    ROWS.iter().position(|r| r.key == key).unwrap()
}

fn nav(n: Nav) -> Key {
    Key::Nav(n, Mods::default())
}

fn activate() -> Key {
    Key::Nav(
        Nav::Down,
        Mods {
            alt: true,
            ..Default::default()
        },
    )
}

fn mouse(x: usize, y: usize, button: Button) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed: true,
        drag: false,
        mods: Mods::default(),
        clicks: 1,
    })
}

fn open(rows: usize, cols: usize) -> Editor {
    let mut e = Editor::new(rows, cols, Config::default());
    e.update(Key::Ctrl(','));
    assert!(e.settings.is_some());
    e
}

#[test]
#[ignore = "make parity-menu compiles the original settingsSpec"]
fn settings_spec() {
    let reference = std::process::Command::new("target/hs-oracle")
        .arg("settings")
        .output()
        .unwrap();
    assert!(reference.status.success());
    let expected = String::from_utf8(reference.stdout).unwrap();
    assert_eq!(expected.lines().count(), 41);
    // These Rust preferences are also editable in the Advanced section.
    let extra = [
        "paged-view",
        "lint-local",
        "text-render",
        "text-font",
        "prose-mode",
        "prose-live-preview",
        "debug-stats",
    ];
    let mut actual = String::new();
    for r in ROWS.iter().filter(|r| !extra.contains(&r.key)) {
        actual.push_str(&format!(
            "{}\t{}\t{}",
            r.section().unwrap_or_default(),
            r.label,
            r.current(&Config::default())
        ));
        for i in 0..r.choices.len() {
            actual.push('\t');
            actual.push_str(r.display(i));
        }
        actual.push('\n');
    }
    assert_eq!(actual, expected);
}

#[test]
fn sections_values_and_dropdown_share_one_focus() {
    let mut e = open(39, 106);
    let mut s = Screen::default();
    draw(&e, &mut s);
    let st = e.settings.as_ref().unwrap();
    let g = st.layout(e.rows, e.cols);
    let tab = g.control(st, 0).unwrap();
    let theme = g.control(st, row("theme")).unwrap();
    assert!(s.line_text(tab.y - 1).contains("Editing"));
    assert!(s.line_text(theme.y - 1).contains("Display"));
    assert!(s.line_text(theme.y).contains("‹ auto ›"));
    assert_eq!(s.cells[theme.y * s.cols + theme.x].style, Style::Panel);
    assert_eq!(s.cells[tab.y * s.cols + tab.x].style, Style::Focus);
    // Clicking the label only focuses. A chevron steps without opening a list.
    e.update(mouse(g.area.x + 5, theme.y, Button::Left));
    assert_eq!(e.settings.as_ref().unwrap().selected, row("theme"));
    assert_eq!(e.config.theme, "auto");
    e.update(mouse(theme.x, theme.y, Button::Left));
    assert_eq!(e.config.theme, "graphite");
    e.update(mouse(theme.x + theme.w - 1, theme.y, Button::Left));
    assert_eq!(e.config.theme, "auto");
    e.update(mouse(theme.x + 2, theme.y, Button::Left));
    let st = e.settings.as_ref().unwrap();
    let (a, first) = g.dropdown(st, st.popup.unwrap()).unwrap();
    assert_eq!(first, 0);
    assert_eq!(a.y, theme.y + 1);
    e.update(mouse(a.x + 1, a.y, Button::WheelUp));
    assert_eq!(e.settings.as_ref().unwrap().popup, Some(6));
    assert_eq!(e.config.theme, "auto");
    e.update(Key::Esc);
    assert!(e.settings.as_ref().unwrap().popup.is_none());
    e.update(activate());
    let mut drag = mouse(a.x + 1, a.y + 5, Button::Left);
    if let Key::Mouse(m) = &mut drag {
        m.drag = true;
    }
    e.update(drag);
    assert_eq!(e.settings.as_ref().unwrap().popup, Some(0));
    e.update(mouse(a.x + 1, a.y + 5, Button::Left));
    assert_eq!(e.config.theme, "midnight");
    assert!(e.settings.as_ref().unwrap().popup.is_none());
    e.update(Key::Esc);
    assert_eq!(e.config, Config::default());
}

#[test]
fn mixed_dialog_choices_use_cell_widths_for_clicks_and_keyboard_focus() {
    use cmedit_rs::dialog::{Choice, Dialog, Kind};
    let mut e = Editor::new(20, 90, Config::default());
    let c = Choice {
        label: "字形",
        values: &["大", "中", "small"],
        index: 0,
        section: Some("Shape"),
        hint: "Character size",
    };
    e.dialog = Some(
        Dialog::new(Kind::Message, "View", "Settings", &["OK"])
            .field("Name", "one\ntwo")
            .check("Wrap", true)
            .choice(c),
    );
    let mut s = Screen::default();
    draw(&e, &mut s);
    let y = (0..s.rows)
        .find(|&y| s.line_text(y).contains("字形"))
        .unwrap();
    let arrow = |ch| {
        (0..s.cols)
            .find(|&x| s.cells[y * s.cols + x].ch == ch)
            .unwrap()
    };
    let (left, right) = (arrow('‹'), arrow('›'));
    e.update(mouse(left, y, Button::Left));
    let d = e.dialog.as_ref().unwrap();
    assert_eq!(d.focused_choice(), Some(0));
    assert_eq!(d.choices[0].value(), "small");
    e.update(mouse(right, y, Button::Left));
    e.update(Key::Enter);
    draw(&e, &mut s);
    assert!(s.line_text(y).contains("中") && s.line_text(y + 1).contains("Character size"));
    e.update(Key::BackTab);
    e.update(Key::Char(' '));
    assert!(!e.dialog.as_ref().unwrap().checks[0].1);
    e.update(Key::Tab);
    e.update(Key::Tab);
    e.update(Key::Enter);
    assert!(e.dialog.is_none());
}

#[test]
fn choice_enter_cycles_and_tab_reaches_save_and_cancel() {
    let mut e = open(16, 58);
    assert!(e.update(Key::Enter).is_empty());
    assert_eq!(e.config.tab_width, 5);
    e.update(Key::Tab);
    e.update(Key::Enter);
    assert!(e.config.spaces);
    e.update(Key::BackTab);
    e.update(Key::BackTab);
    assert_eq!(e.settings.as_ref().unwrap().button, Some(1));
    e.update(Key::Enter);
    assert!(e.settings.is_none());
    assert_eq!(e.config, Config::default());
    e.update(Key::Ctrl(','));
    e.update(Key::Enter);
    e.update(nav(Nav::End));
    e.update(nav(Nav::Down));
    let mut s = Screen::default();
    draw(&e, &mut s);
    let y = (1..s.rows - 1)
        .find(|&y| s.line_text(y).contains("Cancel"))
        .unwrap();
    assert!(s.line_text(y).contains("Save"));
    assert!(matches!(&e.update(Key::Enter)[..], [Effect::SaveSettings]));
    e.settings_saved(Err("Read-only directory".into()));
    draw(&e, &mut s);
    assert!((0..s.rows).any(|y| s.line_text(y).contains("Read-only directory")));
    let x = s.line_text(y).find("Save").unwrap();
    let x = s.line_text(y)[..x].chars().count();
    assert!(matches!(
        &e.update(mouse(x, y, Button::Left))[..],
        [Effect::SaveSettings]
    ));
    e.settings_saved(Ok(()));
    assert!(e.settings.is_none());
    assert_eq!(e.config.tab_width, 5);
}

#[test]
fn cancelled_changes_cannot_enable_workspace_tools_or_clear_a_session_override() {
    let mut e = open(24, 80);
    e.follow_override = Some(true);
    for key in [
        "folder-follow-terminal",
        "lint-local",
        "auto-reload",
        "journal",
    ] {
        e.settings.as_mut().unwrap().selected = row(key);
        e.update(Key::Enter);
    }
    assert_eq!(e.config, Config::default());
    assert!(e.settings.as_ref().unwrap().draft.lint_local);
    let x = hint_positions(&e).find(|(_, k, _)| k == "Esc").unwrap().0;
    e.update(mouse(x, e.rows - 1, Button::Left));
    assert_eq!(e.config, Config::default());
    assert_eq!(e.follow_override, Some(true));
    assert!(e.settings.is_none());
}

#[test]
fn small_screens_keep_choice_and_popup_inside_and_ignore_non_choices() {
    for (rows, cols) in [
        (3, 12),
        (6, 18),
        (7, 23),
        (9, 35),
        (16, 50),
        (24, 80),
        (45, 140),
        (100, 220),
    ] {
        let mut e = open(rows, cols);
        let mut s = Screen::default();
        for (i, r) in ROWS.iter().enumerate() {
            let st = e.settings.as_mut().unwrap();
            st.selected = i;
            let g = st.layout(rows, cols);
            draw(&e, &mut s);
            let st = e.settings.as_ref().unwrap();
            let Some(c) = g.control(st, i) else {
                assert!(rows < 6 || cols < 18);
                continue;
            };
            assert!(c.y > g.area.y && c.y + 1 < g.area.y + g.area.h);
            assert_eq!(s.cells[c.y * cols + c.x].ch, '‹', "{rows}×{cols} {}", r.key);
            assert_eq!(s.cells[c.y * cols + c.x + c.w - 1].ch, '›');
            if r.toggle() {
                assert!(g.dropdown(st, 0).is_none());
                let prev = r.current(&st.draft);
                e.update(mouse(c.x + c.w / 2, c.y, Button::Left));
                assert_eq!(
                    r.current(&e.settings.as_ref().unwrap().draft),
                    1 - prev,
                    "{rows}×{cols} {}",
                    r.key
                );
                assert!(e.settings.as_ref().unwrap().popup.is_none());
            } else if g.dropdown(st, 0).is_some() {
                e.update(activate());
                e.update(nav(Nav::End));
                let st = e.settings.as_ref().unwrap();
                let (a, first) = g.dropdown(st, st.popup.unwrap()).unwrap();
                assert!(a.y > g.area.y && a.y + a.h < g.area.y + g.area.h);
                assert!(!a.contains(c.x, c.y));
                assert_eq!(a.h + first, r.choices.len());
                draw(&e, &mut s);
                e.update(Key::Esc);
            }
        }
    }
}

#[test]
fn page_keys_move_by_visible_choices_and_linter_notes_follow_discovery() {
    let mut e = open(12, 65);
    e.update(nav(Nav::PageDown));
    let before = e.settings.as_ref().unwrap().selected;
    assert!(before > 0 && before < 9);
    e.update(nav(Nav::PageUp));
    assert_eq!(e.settings.as_ref().unwrap().selected, 0);
    e.settings.as_mut().unwrap().selected = row("lint-ruff");
    let mut s = Screen::default();
    for (tools, expected) in [
        (None, "Checking"),
        (Some(true), "✓ installed"),
        (Some(false), "not installed"),
    ] {
        e.issues.tools[0] = tools;
        draw(&e, &mut s);
        let y = (1..s.rows - 1)
            .find(|&y| s.line_text(y).contains("ruff"))
            .unwrap();
        assert!(s.line_text(y + 1).contains(expected));
        e.update(mouse(10, y + 1, Button::Left));
        assert_eq!(e.settings.as_ref().unwrap().selected, row("lint-ruff"));
    }
}
