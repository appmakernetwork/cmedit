//! Folder viewport geometry is shared by cells, Kitty, the native window
//! and pointer dispatch. Exercises use only synthetic directory entries.
use cmedit_rs::{
    config::Config,
    editor::Editor,
    folder::{Entry, Folder, Visit, git::Marks},
    input::{Button, Key, Mods, Mouse, Nav},
    render::{Renderer, Screen, draw},
};

fn listing(n: usize) -> Editor {
    let mut e = Editor::new(35, 121, Config::default());
    e.caps.receive("[6;22;10t");
    let entries = (1..=n)
        .map(|i| Entry::new(format!("/files/item{i:04}.txt").into(), false, 12, 0))
        .collect();
    e.folder_ready("/files".into(), entries, Visit::Open);
    e
}

fn folder(e: &Editor) -> &Folder {
    e.doc().folder.as_deref().unwrap()
}

fn mouse(x: usize, y: usize, button: Button, pressed: bool, drag: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed,
        drag,
        clicks: 1,
        mods: Mods::default(),
    })
}

fn bar(e: &Editor) -> String {
    let mut s = Screen::default();
    draw(e, &mut s);
    (e.layout().top..e.layout().terminal_top)
        .map(|y| s.cells[(y + 1) * s.cols - 1].ch)
        .collect()
}

fn header(e: &Editor) -> String {
    let mut s = Screen::default();
    draw(e, &mut s);
    s.cells[s.cols..s.cols * 2 - usize::from(e.layout().vbar)]
        .iter()
        .map(|c| c.ch)
        .collect()
}

#[test]
fn folder_header_zoom_search_and_path_controls_stay_independently_clickable() {
    let mut e = listing(36);
    let click = |x| mouse(x, 1, Button::Left, true, false);
    let end = e.cols - 1;
    let row = header(&e);
    assert!(row.contains("[‹][›]") && row.contains("/ Search…"));
    assert!(row.trim_end().ends_with("[-][+]"));
    let g = e.grid().unwrap();
    e.update(click(end - 2));
    assert_eq!(folder(&e).zoom, 3);
    assert!(e.grid().unwrap().cols < g.cols);
    e.update(click(end - 5));
    assert_eq!(folder(&e).zoom, 2);
    e.update(Key::Ctrl('2'));
    e.update(click(end - 2));
    e.update(Key::Char('+'));
    assert_eq!(folder(&e).zoom, 2);
    e.update(Key::Ctrl('1'));
    e.update(Key::Ctrl('l'));
    assert!(header(&e).trim_end().ends_with("[-][+]"));
    assert!(folder(&e).location.is_some());
    e.update(click(end - 1));
    assert_eq!(folder(&e).zoom, 3);
    assert!(folder(&e).location.is_some());
    e.update(click(end - 20));
    assert!(folder(&e).location.is_none());
    assert!(folder(&e).search_focused());
    e.update(Key::Paste("sample".into()));
    let r = folder(&e).search_field(e.layout()).unwrap();
    e.update(click(r.x + 4));
    assert_eq!(folder(&e).search.as_ref().unwrap().picker.field.cursor, 2);
    e.update(Key::Esc);
    e.resize(14, 25);
    assert!(!header(&e).contains("[-]"));
    e.update(Key::Char('/'));
    assert!(folder(&e).search_focused());
    assert!(header(&e).contains("/ "));
}

#[test]
fn folder_hints_offer_a_mouse_layout_button_without_enhanced_keys() {
    use cmedit_rs::editor::hint_positions;
    let mut e = listing(20);
    e.resize(32, 210);
    let item = |e: &Editor, name: &str| hint_positions(e).find(|(_, _, label)| label == name);
    let click = |e: &mut Editor, label: &str| {
        let x = item(e, label).unwrap().0;
        e.update(mouse(x, e.rows - 1, Button::Left, true, false));
    };
    assert!(!e.caps.extended_keys);
    assert_eq!(item(&e, "Details").unwrap().1, "☰");
    assert!(item(&e, "Paste").is_none());
    click(&mut e, "Bigger");
    assert_eq!(folder(&e).zoom, 3);
    click(&mut e, "Smaller");
    assert_eq!(folder(&e).zoom, 2);
    click(&mut e, "Details");
    assert!(folder(&e).details);
    assert_eq!(item(&e, "Grid").unwrap().1, "⊞");
    assert!(item(&e, "Bigger").is_none());
    e.update(Key::Reply("[?1u".into()));
    assert_eq!(item(&e, "Grid").unwrap().1, "^1");
    click(&mut e, "Grid");
    assert!(!folder(&e).details);
    assert_eq!(item(&e, "Details").unwrap().1, "^2");
    click(&mut e, "All");
    assert_eq!(folder(&e).marks.len(), 20);
    assert!(item(&e, "Rename").is_none());
    click(&mut e, "Clear");
    assert!(folder(&e).marks.is_empty());
}

#[test]
fn path_candidates_take_clicks_only_inside_their_visible_box() {
    use cmedit_rs::folder::location::{Candidate, complete};
    let mut e = listing(12);
    let fill = |e: &mut Editor| {
        e.update(Key::Ctrl('l'));
        e.update(Key::Tab);
        let names = ["alpha", "alpine"].map(|s| Candidate {
            name: s.into(),
            folder: true,
        });
        e.path_candidates(complete(names.into(), "", false));
        e.update(Key::Tab);
        assert!(folder(e).location.as_ref().unwrap().open);
    };
    fill(&mut e);
    e.update(mouse(9, 2, Button::Left, true, false));
    let field = folder(&e).location.as_ref().unwrap();
    assert!(!field.open && field.field.text.ends_with("alpha/"));
    fill(&mut e);
    e.update(mouse(85, 2, Button::Left, true, false));
    assert!(folder(&e).location.is_none());
}

#[test]
fn an_ancestor_click_follows_the_old_branch_across_multiple_levels() {
    let mut f = Folder::new("/work/project/src/views".into());
    f.install(
        "/work".into(),
        ["/work/archive", "/work/project"]
            .map(|p| Entry::new(p.into(), true, 0, 0))
            .into(),
        Visit::Push,
    );
    assert_eq!(f.active_path(), std::path::Path::new("/work/project"));
}

#[test]
fn right_edge_measures_rows_not_entries_and_disappears_when_they_fit() {
    let mut e = listing(49); // 50 entries including the parent, 10 by 3 visible.
    let g = e.grid().unwrap();
    assert_eq!((g.cols, g.rows), (10, 3));
    assert_eq!(bar(&e), "█".repeat(19) + &"│".repeat(13));
    e.update(Key::Nav(Nav::End, Mods::default()));
    assert_eq!(folder(&e).top, 2);
    assert_eq!(bar(&e), "│".repeat(13) + &"█".repeat(19));
    e.update(Key::Ctrl('2'));
    let g = e.grid().unwrap();
    assert_eq!((g.cols, g.rows), (1, 29));
    assert_eq!(bar(&e), "│".repeat(14) + &"█".repeat(18));
    e.update(Key::Ctrl('1'));
    e.resize(48, 121);
    assert_eq!(bar(&e).trim(), "");
    assert_eq!(folder(&e).top, 0);
    e.resize(35, 121);
    e.config.vertical_bar = false;
    assert_eq!(e.layout().view.width, 121);
    assert!(!bar(&e).contains(['█', '│']));
    assert_eq!(bar(&listing(29)).trim(), "");
    assert!(bar(&listing(30)).contains('█'));
}

#[test]
fn thumb_capture_survives_crossing_the_footer_and_releases_outside_the_track() {
    let mut e = listing(63);
    let last = e.cols - 1;
    e.update(Key::Nav(Nav::Right, Mods::default()));
    let initial = folder(&e).selected;
    let hit = mouse(last, 8, Button::Left, true, false);
    assert!(e.update(hit).is_empty());
    assert_eq!((folder(&e).top, folder(&e).selected), (0, initial));
    let foot = e.rows - 1;
    assert!(
        e.update(mouse(2, foot, Button::Left, true, true))
            .is_empty()
    );
    let f = folder(&e);
    assert_eq!((f.top, f.selected), (4, 41));
    assert!(f.drag.is_none());
    assert!(
        e.update(mouse(2, foot, Button::Left, false, false))
            .is_empty()
    );
    assert!(e.update(mouse(2, 2, Button::Left, true, true)).is_empty());
    assert_eq!(folder(&e).top, 4);
    e.update(mouse(last, 1, Button::Left, true, false));
    assert_eq!(folder(&e).top, 0);
    assert_eq!(folder(&e).selected, 21);
    assert!(
        folder(&e).location.is_none(),
        "a press over the header opened the path field"
    );
    e.update(mouse(last, 1, Button::Left, false, false));
    assert!(e.menu.is_none());
}

#[test]
fn wheel_and_bar_preserve_marks_and_the_column_until_the_last_partial_row() {
    let mut e = listing(31);
    e.resize(15, 121);
    assert_eq!(e.grid().unwrap().rows, 1);
    let f = e.doc_mut().folder.as_mut().unwrap();
    f.select(8, false, false);
    f.select(9, false, true);
    let marks = f.marks.clone();
    let last = e.cols - 1;
    e.update(mouse(15, 6, Button::WheelDown, true, false));
    assert_eq!((folder(&e).top, folder(&e).selected), (1, 19));
    e.update(mouse(last, 12, Button::Left, true, false));
    e.update(mouse(last, 12, Button::Left, false, false));
    assert_eq!((folder(&e).top, folder(&e).selected), (3, 31));
    assert_eq!(folder(&e).marks, marks);
    e.update(mouse(last, 7, Button::WheelUp, true, false));
    assert_eq!((folder(&e).top, folder(&e).selected), (2, 21));
}

#[test]
fn grabbing_a_one_cell_thumb_does_not_round_away_the_current_row() {
    let mut e = listing(1999);
    let x = e.cols - 1;
    e.update(mouse(x, 6, Button::WheelDown, true, false));
    assert_eq!(folder(&e).top, 1);
    assert_eq!(bar(&e), "█".to_owned() + &"│".repeat(31));
    e.update(mouse(x, 1, Button::Left, true, false));
    e.update(mouse(x - 1, 1, Button::Left, true, true));
    assert_eq!(folder(&e).top, 1);
    e.update(mouse(x, 0, Button::Left, true, true));
    assert_eq!(folder(&e).top, 0);
    e.update(mouse(x, 34, Button::Left, true, true));
    assert_eq!(folder(&e).top, 197);
    // Simulate losing a release outside the window. A new click goes
    // to the tile under it, not the old scrollbar capture.
    e.update(mouse(38, 4, Button::Left, true, false));
    e.update(mouse(38, 4, Button::Left, false, false));
    assert_eq!(folder(&e).selected, 1973);
}

#[test]
fn folder_track_stops_above_the_terminal_and_recaptures_after_resize() {
    let mut e = listing(49);
    e.terminal.visible = true;
    e.terminal.height = Some(10);
    e.resize(35, 121);
    let x = e.cols - 1;
    assert_eq!(bar(&e).chars().count(), 22);
    assert_eq!(e.grid().unwrap().rows, 2);
    e.update(mouse(x, 2, Button::Left, true, false));
    e.update(mouse(0, 26, Button::Left, true, true));
    e.update(mouse(0, 26, Button::Left, false, false));
    assert_eq!(folder(&e).top, 3);
    assert!(!e.terminal.focused);
    e.update(mouse(x, 21, Button::Left, true, false));
    e.resize(34, 121);
    e.update(mouse(x, 4, Button::Left, true, true));
    assert_eq!(folder(&e).top, 3);
    e.update(mouse(x, 1, Button::Left, true, false));
    assert_eq!(folder(&e).top, 0);
}

#[test]
fn details_drag_keeps_the_rename_target_and_never_commits_it() {
    let mut e = listing(100);
    e.update(Key::Ctrl('2'));
    e.update(Key::Nav(Nav::Right, Mods::default()));
    e.update(Key::Function(2, Mods::default()));
    e.update(Key::Char('Z'));
    let target = folder(&e).active_path();
    let last = e.cols - 1;
    for (y, pressed, drag) in [(3, true, false), (34, true, true), (34, false, false)] {
        assert!(
            e.update(mouse(last, y, Button::Left, pressed, drag))
                .is_empty()
        );
    }
    assert_eq!(folder(&e).top, 72);
    assert_eq!(folder(&e).active_path(), target);
    assert!(folder(&e).naming.as_ref().unwrap().text.starts_with('Z'));
    assert!(e.update(Key::Esc).is_empty());
    assert!(folder(&e).naming.is_none());
}

#[test]
fn kitty_draws_one_graphical_track_and_keeps_it_during_popups() {
    let mut e = listing(49);
    e.config.graphics = true;
    e.caps.receive("_Gi=31;OK");
    let mut r = Renderer::default();
    let first = r.frame(&e);
    assert_eq!(first.matches(",s=10,v=704,").count(), 1);
    assert!(first.contains(";121H\x1b_Ga=p,"));
    e.update(Key::Alt('f'));
    assert!(!r.frame(&e).contains(",s=10,v=704,"));
    e.update(Key::Esc);
    assert!(!r.frame(&e).contains(",s=10,v=704,"));
    e.update(Key::Nav(Nav::End, Mods::default()));
    assert!(r.frame(&e).contains(",s=10,v=704,"));
    e.update(Key::Nav(Nav::Home, Mods::default()));
    assert!(!r.frame(&e).contains(",s=10,v=704,"));
    e.config.graphics = false;
    assert!(r.frame(&e).contains("d=I,q=2,i=235"));
}

#[test]
fn keyboard_selection_decodes_git_letters_even_on_a_narrow_screen() {
    let mut e = listing(6);
    e.resize(18, 42);
    e.doc_mut().folder.as_mut().unwrap().git = Marks::parse(
        b"",
        b"?? item0001.txt\0 M item0002.txt\0A  item0003.txt\0UU item0004.txt\0!! item0005.txt\0",
    );
    let mut s = Screen::default();
    for (i, expected) in [
        "Git U · untracked",
        "Git M · modified",
        "Git A · staged",
        "Git ! · conflicted",
        "Git · ignored",
    ]
    .iter()
    .enumerate()
    {
        e.update(Key::Nav(Nav::Right, Mods::default()));
        draw(&e, &mut s);
        let status = s.line_text(s.rows - 2);
        assert!(status.contains(expected), "{status:?}");
        assert!(status.contains(&format!("{}/7", i + 2)), "{status:?}");
    }
    e.update(Key::Nav(Nav::Right, Mods::default()));
    assert!(!e.status_right().contains("Git"));
    e.config.folder_git = false;
    e.update(Key::Nav(Nav::Home, Mods::default()));
    e.update(Key::Nav(Nav::Right, Mods::default()));
    assert_eq!(folder(&e).selected, 1);
    assert!(!e.status_right().contains("Git"));
}

#[test]
fn motion_negotiation_preserves_the_silent_terminal_fallback() {
    let mut e = listing(50);
    let mut r = Renderer::default();
    e.caps = Default::default();
    let cells = r.frame(&e);
    assert!(cells.contains('█'));
    assert!(!cells.contains("\x1b_G") && !cells.contains("?1003h"));
    e.caps.receive("[6;22;10t");
    e.caps.receive("_Gi=31;OK");
    assert!(r.frame(&e).contains("?1003h"));
    e.config.folder_git = false;
    assert!(r.frame(&e).contains("?1003l\x1b[?1002h"));
}
