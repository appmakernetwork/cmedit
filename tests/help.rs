use cmedit_rs::{
    config::Config,
    dialog::Kind,
    document::Document,
    editor::{Editor, Effect},
    input::{Button, Key, Mouse, Nav},
    menu::Action,
    render::{Screen, draw},
};

const MANUAL: &str = include_str!("../docs/manual.md");
const F1: Key = Key::Function(
    1,
    cmedit_rs::input::Mods {
        ctrl: false,
        shift: false,
        alt: false,
    },
);

fn run(e: &mut Editor, keys: impl IntoIterator<Item = Key>) {
    for key in keys {
        assert_eq!(e.update(key.clone()), Vec::<Effect>::new(), "key {key:?}");
    }
}

fn lines(e: &Editor) -> String {
    let mut s = Screen::default();
    draw(e, &mut s);
    (0..s.rows)
        .map(|i| s.line_text(i))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn manual_is_searchable_and_distinct_from_a_file_with_the_same_name() {
    let mut e = Editor::new(24, 80, Config::default());
    let mut file = Document::default();
    file.path = Some("Manual.md".into());
    e.loaded(file);
    run(&mut e, [F1, Key::Tab, Key::Enter]);
    assert_eq!(e.active, 1);
    assert_eq!(e.doc().name(), "Manual.md");
    assert!(e.doc().readonly && e.doc().path.is_none());
    assert_eq!(e.doc().buffer.text(), MANUAL.trim_end_matches('\n'));
    assert_eq!(e.recents.len(), 1);
    assert!(
        e.menu_items(1)
            .iter()
            .all(|i| matches!(i.action, Action::Key(Key::Ctrl('a' | 'c'))))
    );
    run(
        &mut e,
        [
            Key::Ctrl('f'),
            Key::Paste("terminal-key =".into()),
            Key::Enter,
        ],
    );
    let at = e.doc().cursor;
    assert!(at.line > 350);
    run(
        &mut e,
        [
            Key::Char('!'),
            Key::Ctrl('r'),
            Key::Ctrl('x'),
            Key::Ctrl('s'),
            Key::Ctrl(' '),
            Key::Ctrl('/'),
            Key::CtrlShift('k'),
        ],
    );
    assert!(e.dialog.is_none());
    assert!(!e.doc().modified());
    run(&mut e, [Key::Alt('1'), Key::Alt('h'), Key::Char('m')]);
    assert_eq!(e.docs.len(), 2);
    assert_eq!(e.doc().cursor, at);
    run(&mut e, [Key::CtrlShift('s')]);
    assert_eq!(e.dialog.as_ref().unwrap().value(0), "Manual.md");
    run(&mut e, [Key::Esc, Key::Ctrl('w')]);
    assert_eq!(
        e.doc().path.as_deref(),
        Some(std::path::Path::new("Manual.md"))
    );
    assert_eq!(e.recents.len(), 1);
}

#[test]
fn help_preserves_the_default_close_action_and_reflows() {
    let mut e = Editor::new(24, 80, Config::default());
    e.config.set("terminal-key", "shift+f5").unwrap();
    run(&mut e, [F1]);
    let rendered = lines(&e);
    for needle in [
        "Keyboard Help",
        "Ctrl+Space",
        "Next / previous file",
        "Shift+F5",
        "Manual",
        "Close",
    ] {
        assert!(rendered.contains(needle), "{needle}\n{rendered}");
    }
    run(&mut e, [Key::Enter]);
    assert!(e.dialog.is_none());
    assert!(e.doc().buffer.is_empty());
    e.resize(13, 50);
    run(&mut e, [F1, Key::Nav(Nav::PageDown, Default::default())]);
    assert!(matches!(e.dialog.as_ref().unwrap().kind, Kind::Help(9)));
    assert!(lines(&e).contains("Ctrl+Space"));
    run(&mut e, [Key::Nav(Nav::End, Default::default())]);
    assert!(lines(&e).contains("Next / previous file"));
    e.resize(40, 105);
    assert!(lines(&e).contains("Ctrl+N"));
    let outside = Key::Mouse(Mouse {
        x: 0,
        y: 0,
        button: Button::Left,
        pressed: true,
        drag: false,
        clicks: 1,
        mods: Default::default(),
    });
    run(&mut e, [outside.clone()]);
    assert!(e.dialog.is_none());
    run(&mut e, [F1, Key::Tab, Key::Enter]);
    assert!(e.doc().readonly);
    assert_eq!(e.docs.len(), 1);
    run(
        &mut e,
        [Key::Ctrl('w'), Key::Char('x'), Key::Ctrl('w'), outside],
    );
    assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::Unsaved);
}

#[test]
fn manual_config_example_is_accepted() {
    let sample = MANUAL
        .split_once("```ini\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let errors = Config::default().apply(sample);
    assert!(errors.is_empty(), "{errors:?}");
}
