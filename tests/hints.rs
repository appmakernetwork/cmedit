use cmedit_rs::{
    buffer::Buffer,
    config::Config,
    dialog::Kind,
    document::Document,
    editor::{Editor, Effect, hint_positions},
    input::{Button, Key, Mods, Mouse},
    render::{Screen, draw},
};

fn editor() -> Editor {
    Editor::new(24, 120, Config::default())
}
fn mouse(e: &Editor, x: usize, pressed: bool, drag: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y: e.rows - 1,
        button: Button::Left,
        pressed,
        drag,
        clicks: 1,
        mods: Mods::default(),
    })
}
fn position(e: &Editor, label: &str) -> usize {
    let mut s = Screen::default();
    draw(e, &mut s);
    let text = s.line_text(s.rows - 1);
    let (x, k, _) = hint_positions(e)
        .find(|(_, _, l)| l == label)
        .unwrap_or_else(|| panic!("{label} absent in {text}"));
    let start = x + cmedit_rs::width::cells(&k) + 1;
    assert!(
        text.chars()
            .skip(start)
            .collect::<String>()
            .starts_with(label),
        "{text}"
    );
    start
}
fn click(e: &mut Editor, label: &str) -> Vec<Effect> {
    e.update(mouse(e, position(e, label), true, false))
}

#[test]
fn clipped_key_and_blank_gap_never_dispatch() {
    let mut e = editor();
    let x = hint_positions(&e).find(|(_, k, _)| k == "F10").unwrap().0;
    for width in [x + 1, x + 2] {
        e.resize(24, width);
        e.update(mouse(&e, x, true, false));
        assert!(e.menu.is_none() && !e.hint_hover);
    }
    e.resize(24, x + 3);
    e.update(mouse(&e, x - 1, true, false));
    assert!(e.menu.is_none() && !e.hint_hover);
    e.update(mouse(&e, x + 2, true, false));
    assert!(e.menu.is_some());
    // A click underneath an open menu dismisses it.
    let y = mouse(&e, 2, true, false);
    e.update(y);
    assert!(e.menu.is_none() && e.dialog.is_none());
}

#[test]
fn table_hints_apply_only_the_actions_shown() {
    let mut e = editor();
    let mut d = Document::new(Buffer::new("a,b\n1,2"), Default::default());
    d.path = Some("t.csv".into());
    e.loaded(d);
    click(&mut e, "Row");
    assert!(!e.hint_hover && !e.doc().modified());
    click(&mut e, "Next");
    click(&mut e, "Edit");
    e.update(Key::Char('x'));
    click(&mut e, "Cancel");
    assert!(!e.doc().modified());
    click(&mut e, "DelCol");
    assert_eq!(e.doc().buffer.text(), "a\n1");
    click(&mut e, "DelRow");
    assert_eq!(e.doc().buffer.text(), "1");
    click(&mut e, "Text");
    assert!(e.doc().table.is_none());
    click(&mut e, "Undo");
    assert_eq!(e.doc().buffer.text(), "a\n1");
    e.update(Key::Alt('t'));
    e.doc_mut().readonly = true;
    assert!(
        !hint_positions(&e)
            .any(|(_, _, label)| matches!(label.as_ref(), "Save" | "DelCol" | "Edit"))
    );
    click(&mut e, "SaveAs");
    assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::SaveAs);
}

#[test]
fn terminal_focus_key_and_workspace_switches_use_the_actual_bindings() {
    let mut e = editor();
    e.config.set("terminal-key", "shift+f5").unwrap();
    e.update(e.config.terminal_key.key());
    assert!(e.terminal.focused);
    assert_eq!(hint_positions(&e).next().unwrap().1, "S+F5");
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1049h");
    assert!(!hint_positions(&e).any(|(_, _, label)| label == "Menu"));
    assert!(click(&mut e, "Editor").is_empty());
    assert!(!e.terminal.focused);
    e.update(Key::Function(4, Mods::default()));
    assert!(e.panel.visible);
    let was = e.panel.case;
    click(&mut e, "Case");
    assert_ne!(e.panel.case, was);
    click(&mut e, "Replace");
    assert!(e.panel.replace);
    click(&mut e, "Editor");
    assert!(!e.panel.visible);
}

#[test]
fn ending_a_drag_over_quit_never_dispatches_it() {
    let mut e = editor();
    let x = position(&e, "Quit");
    let Key::Mouse(mut m) = mouse(&e, 1, true, false) else {
        unreachable!()
    };
    m.y = e.layout().top;
    e.update(Key::Mouse(m));
    assert!(e.update(mouse(&e, x, true, true)).is_empty());
    assert!(!e.hint_hover);
    assert!(e.update(mouse(&e, x, false, false)).is_empty());
    assert_eq!(click(&mut e, "Quit"), vec![Effect::Quit]);
}
