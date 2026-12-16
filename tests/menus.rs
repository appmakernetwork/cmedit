//! Dynamic bars and dropdowns. The reference snapshots are rebuilt from
//! Cmedit.Editor.entriesFor on demand, outside the offline Rust test run.
use cmedit_rs::{
    buffer::Buffer,
    config::Config,
    document::Document,
    editor::Editor,
    folder::{Entry, Visit},
    input::{Button, Key, Mods, Mouse, Nav},
    menu::{self, Action, Menu},
    render::{Screen, draw},
};

fn scenario(name: &str) -> Editor {
    let mut e = Editor::new(40, 120, Config::default());
    if matches!(name, "graphics" | "folder" | "details") {
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;20;10t");
    }
    match name {
        "initial" => return e,
        "folder" | "details" => {
            let items = vec![Entry::new("/work/alpha".into(), false, 1, 0)];
            e.folder_ready("/work".into(), items, Visit::Open);
            if name == "details" {
                e.caps.receive("[?1u");
                e.update(Key::Ctrl('2'));
            }
            return e;
        }
        "text" | "edited" | "selected" | "second" | "csv" | "csv-ro" | "graphics" => (),
        _ => panic!("unknown menu scenario {name}"),
    }
    let (path, source) = if name.starts_with("csv") {
        ("/work/sample.csv", "a,b\n1,2")
    } else {
        ("/work/sample.txt", "alpha\nbeta")
    };
    let mut d = Document::new(Buffer::new(source), Default::default());
    d.path = Some(path.into());
    d.readonly = name == "csv-ro";
    e.loaded(d);
    if matches!(name, "edited" | "second") {
        e.update(Key::Char('q'));
    }
    if name == "selected" {
        e.update(Key::Ctrl('a'));
    }
    if name == "second" {
        e.update(Key::Ctrl('n'));
    }
    e
}

fn snapshot(e: &Editor, name: &str, title: &str) -> String {
    let (i, x, _) = menu::slots(e.menu_count())
        .find(|&(_, _, label)| label == title)
        .unwrap();
    let mut m = Menu::popup(e.menu_items(i), x - 1, 1);
    m.bar = Some(i);
    let (r, _) = m.rect(e.rows, e.cols);
    let mut out = format!(
        "{name}\t{title}\t{}\t{}\t{}\t{}\t{}",
        x - 1,
        r.x,
        r.y,
        r.w,
        r.h
    );
    for entry in &m.items {
        out.push('\t');
        if entry.selectable() {
            out.push_str(&format!("{}|{}|", entry.label, entry.hint));
            if let Some(ch) = entry.mnemonic {
                out.push(ch);
            }
        } else {
            out.push('-');
        }
    }
    out
}

#[test]
#[ignore = "make parity-menu builds the original Haskell editor"]
fn reference_menus() {
    let output = std::process::Command::new("target/hs-oracle")
        .arg("menus")
        .output()
        .unwrap();
    assert!(output.status.success());
    let rows = String::from_utf8(output.stdout).unwrap();
    let mut count = 0;
    let mut diffs = String::new();
    for reference in rows.lines() {
        let mut fields = reference.split('\t');
        let (name, title) = (fields.next().unwrap(), fields.next().unwrap());
        let e = scenario(name);
        let actual = snapshot(&e, name, title);
        // A table owns editing. Never advertise jumps in the hidden text
        // buffer, or in-place writes and format mutations on locked sheets.
        let omitted: &[&str] = match (name, title) {
            ("csv" | "csv-ro", "Find") => &["Go to Definition|F12|d", "Go to Bracket|Ctrl+]|b"],
            ("csv-ro", "File") => &["Save|Ctrl+S|s"],
            ("csv-ro", "View") => &["Line Endings: LF||n", "UTF-8 BOM: off||u"],
            _ => &[],
        };
        let mut expected = reference.split('\t').collect::<Vec<_>>();
        let height = (expected[6].parse::<usize>().unwrap() - omitted.len()).to_string();
        expected[6] = &height;
        for &skip in omitted {
            let i = expected.iter().position(|&s| s == skip).unwrap();
            expected.remove(i);
        }
        if actual != expected.join("\t") {
            diffs.push_str(&format!("-{reference}\n+{actual}\n"));
        }
        count += 1;
    }
    assert_eq!(count, 60);
    assert!(diffs.is_empty(), "menu differences:\n{diffs}");
}

fn click(x: usize, y: usize) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button: Button::Left,
        pressed: true,
        drag: false,
        mods: Mods::default(),
        clicks: 1,
    })
}

#[test]
fn folder_window_label_uses_the_document_name_once() {
    let e = scenario("folder");
    let item = e
        .menu_items(4)
        .into_iter()
        .find(|i| i.action == Action::Switch(e.active))
        .unwrap();
    assert_eq!(e.doc().name(), "work/");
    assert!(item.label.ends_with(" work/"), "{}", item.label);
}

#[test]
fn separators_are_neither_commands_nor_click_targets() {
    let mut e = scenario("text");
    e.update(Key::Alt('e'));
    let m = e.menu.as_ref().unwrap();
    let (r, _) = m.rect(e.rows, e.cols);
    let sep = m.items.iter().position(|item| !item.selectable()).unwrap();
    let y = r.y + 1 + sep;
    let mut screen = Screen::default();
    draw(&e, &mut screen);
    assert_eq!(screen.cells[y * e.cols + r.x].ch, '├');
    assert_eq!(screen.cells[y * e.cols + r.x + 1].ch, '─');
    assert!(e.update(click(r.x + 2, y)).is_empty());
    assert_eq!(e.menu.as_ref().unwrap().selected, 0);
    for _ in 0..sep {
        e.update(Key::Nav(Nav::Down, Mods::default()));
    }
    assert_eq!(e.menu.as_ref().unwrap().selected, sep + 1);
    e.update(Key::Nav(Nav::Up, Mods::default()));
    assert_eq!(e.menu.as_ref().unwrap().selected, sep - 1);
    e.update(Key::Nav(Nav::Home, Mods::default()));
    e.update(Key::Nav(Nav::Up, Mods::default()));
    let m = e.menu.as_ref().unwrap();
    assert_eq!(m.selected, m.items.len() - 1);
    assert_ne!(m.items[m.selected].action, Action::Separator);
    e.update(Key::Nav(Nav::Down, Mods::default()));
    assert_eq!(e.menu.as_ref().unwrap().selected, 0);
    e.update(Key::Esc);
    assert_eq!(e.doc().buffer.text(), "alpha\nbeta");
}

#[test]
fn shortcuts_yield_to_labels_and_mnemonics_use_the_marked_occurrence() {
    use cmedit_rs::{render::Style, vt::UNDERLINE};
    let mut e = scenario("text");
    let mut screen = Screen::default();
    for cols in [8, 9, 12, 13, 15, 18, 28, 80] {
        e.resize(24, cols);
        e.update(Key::Alt('f'));
        let m = e.menu.as_ref().unwrap();
        let (r, _) = m.rect(e.rows, e.cols);
        draw(&e, &mut screen);
        let name = screen.line_text(r.y + 1);
        assert!(name.contains("New"), "{cols}: {name}");
        assert_eq!(name.contains("Ctrl+N"), r.w >= 14);
        if r.w < 16 {
            assert!(screen.line_text(r.y + 4).contains('…'));
        }
        assert_eq!(m.hit(e.rows, e.cols, r.x + 2, r.y + 1), Some(0));
        e.update(Key::Esc);
    }
    e.update(Key::Alt('i'));
    draw(&e, &mut screen);
    let marked = |x: usize, y: usize| {
        matches!(
            screen.cells[y * e.cols + x].style, Style::Terminal(p) if p.flags & UNDERLINE != 0
        )
    };
    let (r, _) = e.menu.as_ref().unwrap().rect(e.rows, e.cols);
    assert!(marked(r.x + 2, 0)); // F&ind
    assert!(!marked(r.x + 1, 0));
    assert!(marked(r.x + 2, r.y + 1)); // &Find…
    assert!(marked(r.x + 7, r.y + 2)); // Find &Next
}

#[test]
fn recents_only_show_closed_files_keep_suffixes_and_use_unique_keys() {
    let mut e = scenario("text");
    let path = format!("/archive/{}/notes & tags.txt", "α".repeat(55));
    e.recents.push_back(path.clone().into());
    for n in 2..12 {
        e.recents.push_back(format!("/other/file{n}").into());
    }
    e.sessions = ["Settings", "Library", "Layers", "2d"]
        .map(|s| (s.into(), s.into()))
        .into();
    let items = e.menu_items(0);
    let recent = items
        .iter()
        .filter(|it| matches!(it.action, Action::Recent(_)))
        .collect::<Vec<_>>();
    assert_eq!(recent.len(), 6);
    assert!(recent[0].label.starts_with("1 …"));
    assert!(recent[0].label.ends_with("/notes & tags.txt"));
    assert_eq!(recent[0].label.chars().count(), 46);
    assert_eq!(recent[0].action, Action::Recent(path.into()));
    assert!(items.iter().all(|it| !it.label.contains("sample.txt")));
    let mut keys = std::collections::HashSet::new();
    assert!(
        items
            .iter()
            .filter_map(|it| it.mnemonic)
            .all(|m| keys.insert(m))
    );
    assert_eq!(items.last().unwrap().label, "Exit");
    assert_eq!(items[items.len() - 2].label, "Settings…");
}

#[test]
fn the_terminal_slot_and_help_share_the_same_keyboard_and_mouse_order() {
    let mut e = scenario("text");
    e.update(Key::Ctrl('`'));
    e.terminal.focused = false;
    let titles = menu::slots(e.menu_count()).collect::<Vec<_>>();
    assert_eq!(titles[5].2, "Terminal");
    assert_eq!(titles[6].2, "Help");
    e.update(Key::Alt('w'));
    for i in [6, 5, 0] {
        e.update(Key::Nav(Nav::Right, Mods::default()));
        assert_eq!(e.menu.as_ref().unwrap().bar, Some(i));
    }
    for &(index, x, _) in &titles {
        e.update(click(x, 0));
        assert_eq!(e.menu.as_ref().unwrap().bar, Some(index));
    }
    e.update(Key::Esc);
    e.update(Key::Alt('h'));
    assert_eq!(e.menu.as_ref().unwrap().bar, Some(5));
}

#[test]
fn the_command_palette_retains_shortcut_only_commands_and_skips_separators() {
    let mut e = scenario("text");
    e.start_picker(true, false);
    let commands = &e.picker.as_ref().unwrap().commands;
    for label in [
        "Edit: Complete Word",
        "View: Toggle Bookmark",
        "Window: Next File",
    ] {
        assert!(
            commands.iter().any(|c| c.label.starts_with(label)),
            "{label}"
        );
    }
    assert!(commands.iter().all(|c| !c.label.ends_with(": ")));
}

#[test]
fn folder_edit_menu_cuts_and_copies_files_without_editing_text() {
    let mut e = scenario("folder");
    e.update(Key::Ctrl('a'));
    for (key, cut) in [('t', true), ('c', false)] {
        e.update(Key::Alt('e'));
        assert_eq!(e.menu.as_ref().unwrap().bar, Some(1));
        let effects = e.update(Key::Char(key));
        assert_eq!(effects, vec![cmedit_rs::editor::Effect::Copy]);
        assert_eq!(e.explorer.clip, Some(("/work/alpha".into(), cut)));
        assert_eq!(e.clipboard, "/work/alpha");
        assert!(e.doc().readonly && !e.doc().modified());
    }
}

#[test]
fn activity_without_a_shell_is_visible_and_protects_the_underlying_file() {
    let mut e = scenario("text");
    e.update(Key::Function(9, Mods::default()));
    assert!(e.doc().is_activity() && e.doc().readonly);
    e.refresh_activity(0, 0, true);
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert!(s.line_text(5).contains("No terminal is open"));
    e.update(click(8, 3));
    e.update(Key::Char('!'));
    assert!(e.doc().is_activity() && !e.doc().modified());
    e.update(Key::Esc);
    assert!(!e.doc().is_activity());
    assert_eq!(e.doc().buffer.text(), "alpha\nbeta");
}
