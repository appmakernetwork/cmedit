use cmedit_rs::{
    config::Config,
    editor::{Editor, Effect},
    folder::{Entry, Folder, Order, Visit, details, location::Request},
    input::Key,
};
use std::path::PathBuf;
fn entries() -> Vec<Entry> {
    [
        ("file10.txt", 2000, 0),
        ("alpha", 0, 3),
        ("a.md", 40, 8),
        ("file2.txt", 10, 10),
        ("big.bin", 300000, 6),
    ]
    .iter()
    .map(|(name, size, time)| {
        Entry::new(
            PathBuf::from("/home/editor/proj").join(name),
            *size == 0,
            *size,
            *time,
        )
    })
    .collect()
}
#[test]
fn marks_follow_sort_and_refresh_and_totals_do_not_count_subdirectories() {
    let mut f = Folder::new("/home/editor/proj".into());
    f.install(f.dir.clone(), entries(), Visit::Open);
    let names = |f: &Folder| f.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(&f),
        ["..", "alpha", "a.md", "big.bin", "file2.txt", "file10.txt"]
    );
    f.select(3, false, false);
    f.select(4, true, false);
    assert_eq!(f.facts(false), "2 selected · 292.9 KB");
    f.order = Order::Size;
    f.sort();
    assert_eq!(
        names(&f),
        ["..", "alpha", "big.bin", "file10.txt", "a.md", "file2.txt"]
    );
    assert_eq!(f.active().unwrap().name, "file2.txt");
    assert_eq!(f.marks.iter().copied().collect::<Vec<_>>(), [2, 5]);
    f.install(f.dir.clone(), entries(), Visit::Refresh);
    assert!(f.facts(false).contains("2 selected"));
    f.mark_all();
    assert_eq!(f.facts(false), "5 selected · 294.9 KB + 1 folder");
    f.clear_marks();
    f.order = Order::Date;
    f.sort();
    assert_eq!(names(&f)[2], "file2.txt");
    f.dirs_first = false;
    f.sort();
    assert_eq!(names(&f)[1], "file2.txt");
    assert_eq!(details::size(300000), "292.9 KB");
    assert_eq!(details::size(1024), "1.0 KB");
}
#[test]
fn path_field_owns_paste_and_edits_cancel_inspection() {
    let mut e = Editor::new(30, 108, Config::default());
    e.home = Some("/home/editor".into());
    e.folder_ready("/home/editor/proj".into(), entries(), Visit::Open);
    e.update(Key::Ctrl('l'));
    let value = |e: &Editor| {
        e.doc()
            .folder
            .as_ref()
            .unwrap()
            .location
            .as_ref()
            .unwrap()
            .field
            .text
            .clone()
    };
    assert_eq!(
        value(&e),
        format!(
            "~{}proj{}",
            std::path::MAIN_SEPARATOR,
            std::path::MAIN_SEPARATOR
        )
    );
    e.update(Key::Ctrl('u'));
    e.update(Key::Paste("../a\nb".into()));
    assert_eq!(value(&e), "../ab");
    assert!(
        matches!(e.update(Key::Tab).as_slice(),[Effect::Inspect(Request::Complete{fragment,..})] if fragment=="ab")
    );
    e.update(Key::Char('c'));
    assert!(
        !e.doc()
            .folder
            .as_ref()
            .unwrap()
            .location
            .as_ref()
            .unwrap()
            .pending
    );
    e.update(Key::Esc);
    assert!(e.doc().folder.as_ref().unwrap().location.is_none());
}

#[test]
fn inline_name_is_only_an_operation_on_commit_and_survives_refresh() {
    use cmedit_rs::{browser::Operation, folder::Action as F, input::Nav, menu::Action};
    let mut e = Editor::new(30, 108, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    e.folder_ready(dir.clone(), entries(), Visit::Open);
    let current = |e: &Editor| e.doc().folder.as_ref().unwrap().active_path();
    e.update(Key::Char('a'));
    let old = current(&e);
    assert!(
        e.update(Key::Nav(Nav::Insert, Default::default()))
            .is_empty()
    );
    let placeholder = current(&e);
    assert_ne!(placeholder, dir.join("untitled.txt"));
    e.action(Action::Folder(F::Sort(Order::Type)));
    e.action(Action::Folder(F::Layout(true)));
    assert_eq!(current(&e), placeholder);
    e.folder_ready(dir.clone(), entries(), Visit::Refresh);
    assert_eq!(current(&e), placeholder);
    let f = e.doc().folder.as_ref().unwrap();
    assert_eq!(f.counts, (1, 4));
    assert!(f.paths().is_empty());
    assert!(f.name_rect(e.grid().unwrap()).is_some());
    assert!(e.update(Key::Esc).is_empty());
    assert_eq!(current(&e), old);
    e.update(Key::CtrlShift('n'));
    e.update(Key::Paste("newfolder".into()));
    assert_eq!(
        e.update(Key::Tab),
        vec![Effect::FileOp(Operation::New(dir.join("newfolder"), true))]
    );
    assert!(e.update(Key::Enter).is_empty());
}
#[test]
fn focus_and_unrelated_keys_never_commit_an_incomplete_name() {
    use cmedit_rs::{input::Nav, menu::Action};
    let mut e = Editor::new(30, 108, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    e.folder_ready(dir.clone(), entries(), Visit::Open);
    e.update(Key::Char('f'));
    e.update(Key::Function(2, Default::default()));
    for key in [
        Key::Char(' '),
        Key::Ctrl('q'),
        Key::Ctrl('o'),
        Key::Alt('f'),
        Key::Alt('s'),
        Key::Ctrl('2'),
        Key::Function(5, Default::default()),
        Key::Nav(Nav::PageDown, Default::default()),
    ] {
        assert!(e.update(key).is_empty())
    }
    e.update(Key::Function(10, Default::default()));
    assert!(e.menu.is_some());
    e.update(Key::Esc);
    assert!(e.action(Action::Key(Key::Ctrl('a'))).is_empty());
    assert_eq!(e.action(Action::Key(Key::Ctrl('v'))), vec![Effect::Paste]);
    e.update(Key::Paste("a/b".into()));
    assert!(e.update(Key::Enter).is_empty());
    assert!(
        e.doc()
            .folder
            .as_ref()
            .unwrap()
            .naming
            .as_ref()
            .unwrap()
            .note
            .contains('/')
    );
    e.folder_ready(dir, vec![], Visit::Refresh);
    assert!(e.doc().folder.as_ref().unwrap().naming.is_none());
    assert!(e.status.contains("no longer there"));
}

#[test]
fn renamed_directories_retarget_inactive_views_history_and_clipboard() {
    use cmedit_rs::browser::Operation;
    let mut e = Editor::new(25, 92, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    let (src, dst) = (dir.join("alpha"), dir.join("beta"));
    let p = src.join("a.rs");
    e.folder_ready(
        src.clone(),
        vec![Entry::new(p.clone(), false, 22, 0)],
        Visit::Open,
    );
    e.explorer.files = vec![p.clone()];
    e.explorer.clip = Some((p.clone(), false));
    e.recents.push_back(p.clone());
    let first = e.active;
    e.folder_ready(dir, entries(), Visit::Open);
    e.file_op_done(Operation::Rename(src, dst.clone()), dst.clone());
    let child = e.docs[first].folder.as_ref().unwrap();
    assert_eq!(child.dir, dst);
    assert_eq!(child.entries[1].path, dst.join("a.rs"));
    assert_eq!(e.recents[0], dst.join("a.rs"));
    assert_eq!(e.explorer.files, [dst.join("a.rs")]);
    assert_eq!(e.explorer.clip, Some((dst.join("a.rs"), false)));
    assert!(
        e.doc()
            .folder
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .any(|e| e.name == "beta")
    );
}

#[test]
fn multiple_marks_remove_single_file_rename_everywhere() {
    // F2 follows the layout, zoom and clipboard buttons. Give them
    // all room so a clipped button cannot masquerade as a disabled one.
    let mut e = Editor::new(32, 210, Config::default());
    e.folder_ready("/home/editor/proj".into(), entries(), Visit::Open);
    e.update(Key::Ctrl('a'));
    assert!(!cmedit_rs::editor::hint_positions(&e).any(|(_, _, label)| label == "Rename"));
    assert!(e.update(Key::Function(2, Default::default())).is_empty());
    assert!(e.doc().folder.as_ref().unwrap().naming.is_none());
    e.update(Key::Esc);
    e.update(Key::Char('a'));
    assert!(cmedit_rs::editor::hint_positions(&e).any(|(_, _, label)| label == "Rename"));
}

#[test]
fn name_prefix_cycles_repeated_letters_and_owns_spaces_in_quick_look() {
    let mut e = Editor::new(30, 108, Config::default());
    e.folder_ready("/home/editor/proj".into(), entries(), Visit::Open);
    let active = |e: &Editor| {
        e.doc()
            .folder
            .as_ref()
            .unwrap()
            .active()
            .unwrap()
            .name
            .clone()
    };
    e.update(Key::Char('f'));
    assert_eq!(active(&e), "file2.txt");
    e.update(Key::Char('F'));
    assert_eq!(active(&e), "file10.txt");
    e.update(Key::Esc);
    e.update(Key::Char(' '));
    for c in "FILE2. ".chars() {
        e.update(Key::Char(c));
    }
    let f = e.doc().folder.as_ref().unwrap();
    assert_eq!(f.typeahead, "FILE2. ");
    assert!(!f.matched && f.look.is_some() && !f.hidden);
    assert_eq!(active(&e), "file2.txt");
    e.update(Key::Esc);
    assert!(e.doc().folder.as_ref().unwrap().look.is_some());
    e.update(Key::Esc);
    assert!(e.doc().folder.as_ref().unwrap().look.is_none());
}

#[test]
fn search_field_owns_clipboard_and_a_clear_query_restores_the_listing() {
    use cmedit_rs::workspace::Discovery;
    let mut e = Editor::new(30, 108, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    e.folder_ready(dir.clone(), entries(), Visit::Open);
    let cut = dir.join("file2.txt");
    e.explorer.clip = Some((cut.clone(), true));
    e.explorer.files = vec![cut.clone()];
    e.update(Key::Char('/'));
    assert!(e.picker.is_none());
    assert_eq!(e.update(Key::Ctrl('v')), vec![Effect::Paste]);
    assert!(e.update(Key::Paste(">in\nner\r".into())).is_empty());
    let f = e.doc_mut().folder.as_mut().unwrap();
    assert!(f.searching() && f.search_focused());
    assert_eq!(f.search.as_ref().unwrap().picker.field.text, "inner");
    f.search_batch(Discovery::Files(vec![
        dir.join("alpha/inner.txt"),
        dir.join("file2.txt"),
    ]));
    f.search_batch(Discovery::Done(false));
    assert_eq!(f.active_path(), dir.join("alpha/inner.txt"));
    assert_eq!(e.update(Key::Ctrl('c')), vec![Effect::Copy]);
    assert_eq!(e.clipboard, "inner");
    assert_eq!(e.update(Key::Ctrl('x')), vec![Effect::Copy]);
    let f = e.doc().folder.as_ref().unwrap();
    assert!(f.search_focused() && !f.searching());
    assert_eq!(f.entries.len(), 6);
    assert_eq!(e.explorer.clip, Some((cut.clone(), true)));
    assert_eq!(e.explorer.files, [cut]);
    assert!(e.update(Key::Enter).is_empty());
    e.update(Key::Esc);
    assert!(e.doc().folder.as_ref().unwrap().search.is_none());
}

#[test]
fn ranked_hits_keep_selected_paths_on_arrival_and_rename_in_their_own_parent() {
    use cmedit_rs::{browser::Operation, input::Nav, workspace::Discovery};
    let mut e = Editor::new(31, 97, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    e.folder_ready(dir.clone(), entries(), Visit::Open);
    e.update(Key::Ctrl('f'));
    e.update(Key::Paste("hit".into()));
    let file = dir.join("nested/hit-long.py");
    let f = e.doc_mut().folder.as_mut().unwrap();
    f.search_batch(Discovery::Files(vec![file.clone(), dir.join("hit.py")]));
    e.update(Key::Tab);
    e.update(Key::Nav(Nav::Right, Default::default()));
    let f = e.doc_mut().folder.as_mut().unwrap();
    assert_eq!(f.active_path(), file);
    f.search_batch(Discovery::Files(vec![dir.join("hit")]));
    assert_eq!(f.active_path(), file);
    assert_eq!(f.selected, 2);
    f.search_batch(Discovery::Done(false));
    e.update(Key::Ctrl('2'));
    e.update(Key::Alt('s'));
    assert_eq!(e.doc().folder.as_ref().unwrap().active_path(), file);
    e.update(Key::Function(2, Default::default()));
    assert_eq!(e.dialog.as_ref().unwrap().title, "Rename");
    e.update(Key::Paste("new-name.py".into()));
    assert_eq!(
        e.update(Key::Enter),
        vec![Effect::FileOp(Operation::Rename(
            file,
            dir.join("nested/new-name.py")
        ))]
    );
    e.folder_ready(dir.clone(), entries(), Visit::Refresh);
    let f = e.doc_mut().folder.as_mut().unwrap();
    assert!(f.searching());
    assert_eq!(f.search.as_ref().unwrap().picker.field.text, "hit");
    f.search_batch(Discovery::Done(false));
    assert!(f.entries.is_empty());
    e.update(Key::Esc);
    assert_eq!(e.doc().folder.as_ref().unwrap().entries.len(), 6);
}

#[test]
fn parked_search_drops_candidates_before_switching_and_navigation_clears_it() {
    use cmedit_rs::workspace::Discovery;
    let mut e = Editor::new(31, 97, Config::default());
    let dir = PathBuf::from("/home/editor/proj");
    e.folder_ready(dir.clone(), entries(), Visit::Open);
    e.update(Key::Char('/'));
    e.update(Key::Char('z'));
    let f = e.doc_mut().folder.as_mut().unwrap();
    f.search_batch(Discovery::Files(
        (0..1500).map(|i| dir.join(format!("z-{i}"))).collect(),
    ));
    assert_eq!(f.entries.len(), 256);
    let generation = f.search.as_ref().unwrap().generation;
    e.update(Key::Ctrl('n'));
    assert_ne!(e.active, 0);
    let s = e.docs[0].folder.as_ref().unwrap().search.as_ref().unwrap();
    assert_ne!(s.generation, generation);
    assert_eq!(s.picker.entries.len(), 0);
    assert_eq!(s.picker.field.text, "z");
    e.switch(0);
    e.folder_ready(dir.join("alpha"), vec![], Visit::Push);
    let f = e.doc().folder.as_ref().unwrap();
    assert!(f.search.is_none());
    assert_eq!(f.entries.len(), 1);
}

#[test]
fn search_refresh_waits_for_renamed_path_until_the_user_moves() {
    use cmedit_rs::workspace::Discovery;
    let dir = PathBuf::from("/home/editor/proj");
    let target = dir.join("deep/target-new.txt");
    for navigate in [false, true] {
        let mut f = Folder::new(dir.clone());
        f.install(dir.clone(), entries(), Visit::Open);
        f.start_search();
        f.edit_search(&Key::Paste("target".into()));
        f.search.as_mut().unwrap().focused = false;
        f.install(dir.clone(), entries(), Visit::Refresh);
        f.reveal(&target);
        let user = dir.join("target-b.txt");
        f.search_batch(Discovery::Files(vec![dir.join("target.txt"), user.clone()]));
        if navigate {
            f.select(1, false, false);
        }
        f.search_batch(Discovery::Files(vec![target.clone()]));
        f.search_batch(Discovery::Done(false));
        assert_eq!(
            f.active_path(),
            if navigate { user } else { target.clone() }
        );
    }
}

#[test]
fn sixel_folder_redraws_only_the_tile_overwritten_by_a_focus_change() {
    use cmedit_rs::render::Renderer;
    let mut e = Editor::new(39, 106, Config::default());
    e.caps.receive("[?62;4;22c");
    e.caps.receive("[6;19;9t");
    e.folder_ready("/work".into(), entries(), Visit::Open);
    let mut r = Renderer::default();
    let image = "\x1bP0;1;0q";
    assert!(r.frame(&e).matches(image).count() >= 6);
    for focused in [true, false] {
        e.explorer.focused = focused;
        let frame = r.frame(&e);
        assert!(!frame.contains("\x1b[2J") && !frame.contains('\x01'));
        assert_eq!(frame.matches(image).count(), 2, "selected icon and label");
        assert!(!r.frame(&e).contains(image));
    }
}

#[test]
fn kitty_folder_repopulates_after_erase_and_keeps_shared_icons_on_selection() {
    use cmedit_rs::{
        input::{Mods, Nav},
        render::Renderer,
    };
    // Kitty and Ghostty can discard both placements and their backing images
    // on ED 2. A placement referencing an upload from a previous frame then
    // silently fails (q=2), leaving a blank tile.
    fn check_redraw(frame: &str, labels: bool) {
        let (_, after) = frame.split_once("\x1b[2J").expect("full redraw");
        let mut uploads = std::collections::BTreeSet::new();
        let mut icons = vec![];
        let mut names = 0;
        for packet in after.split("\x1b_G").skip(1) {
            let header = packet.split([';', '\x1b']).next().unwrap();
            let field = |prefix| header.split(',').find_map(|s| s.strip_prefix(prefix));
            let Some(id) = field("i=") else { continue };
            match field("a=") {
                Some("t") => assert!(uploads.insert(id), "duplicate upload {id}"),
                Some("p") => {
                    assert!(uploads.contains(id), "stale placement {header}");
                    if field("p=").unwrap().parse::<u32>().unwrap() < 100_000 {
                        icons.push(id);
                    } else {
                        names += 1;
                    }
                }
                _ => (),
            }
        }
        assert_eq!(icons.len(), 4);
        assert_ne!(icons[0], icons[1]);
        assert_eq!(icons[1], icons[2]);
        assert_ne!(icons[2], icons[3]);
        assert_eq!(names, if labels { 4 } else { 0 });
    }
    let mut e = Editor::new(32, 110, Config::default());
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;18;9t");
    let files = ["alpha", "beta", "photo.jpg"]
        .map(|name| Entry::new(PathBuf::from("/work").join(name), name != "photo.jpg", 0, 0));
    e.folder_ready("/work".into(), files.into(), Visit::Open);
    let mut r = Renderer::default();
    check_redraw(r.frame(&e), true);
    assert!(!r.frame(&e).contains("\x1b_G"));
    e.resize(32, 109);
    check_redraw(r.frame(&e), true);
    e.light_background = true;
    check_redraw(r.frame(&e), true);
    r.invalidate();
    check_redraw(r.frame(&e), true);
    e.config.folder_font = false;
    r.invalidate();
    check_redraw(r.frame(&e), false);
    e.update(Key::Nav(Nav::Right, Mods::default()));
    assert_eq!(e.doc().folder.as_ref().unwrap().selected, 1);
    assert!(
        !r.frame(&e).contains("\x1b_G"),
        "selection only changes cells"
    );
}

#[test]
fn kitty_label_reuse_tracks_listing_cell_size_and_visibility() {
    use cmedit_rs::{
        input::{Mods, Nav},
        render::Renderer,
    };
    let mut e = Editor::new(36, 115, Config::default());
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;19;10t");
    let files = |base: &str| {
        Vec::from(
            ["alpha", "beta", "gamma"].map(|s| Entry::new(PathBuf::from(base).join(s), true, 0, 0)),
        )
    };
    e.folder_ready("/work".into(), files("/work"), Visit::Open);
    let mut r = Renderer::default();
    let first = r.frame(&e);
    assert_eq!(first.matches("Ga=t,f=32,q=2,i=300").count(), 2);
    assert_eq!(first.matches("Ga=t,f=32,q=2,i=310").count(), 4);
    for (i, nav) in [Nav::Right, Nav::Left, Nav::Right, Nav::Left]
        .into_iter()
        .enumerate()
    {
        e.update(Key::Nav(nav, Mods::default()));
        let f = r.frame(&e);
        assert_eq!(f.matches("Ga=t,").count(), if i == 0 { 2 } else { 0 });
        assert_eq!(f.matches("Ga=p,").count(), 2);
        assert!(!f.contains("Ga=d,d=I,"));
    }
    // Same 2x1 cells in Details at either physical cell size.
    e.doc_mut().folder.as_mut().unwrap().details = true;
    let details = r.frame(&e);
    assert_eq!(details.matches("d=I,q=2,i=310").count(), 6);
    assert!(details.contains("s=20,v=19"));
    e.caps.receive("[6;21;11t");
    let resized = r.frame(&e);
    assert_eq!(resized.matches("s=22,v=21").count(), 2);
    e.doc_mut().folder.as_mut().unwrap().details = false;
    r.frame(&e);
    let mut changed = files("/work");
    changed[0] = Entry::new("/work/different".into(), true, 0, 0);
    e.folder_ready("/work".into(), changed, Visit::Refresh);
    let refresh = r.frame(&e);
    assert_eq!(refresh.matches("Ga=t,f=32,q=2,i=310").count(), 4);
    assert!(!refresh.contains("Ga=t,f=32,q=2,i=300"));
}

#[test]
fn kitty_menu_bar_preserves_exposed_artwork_and_reuses_the_upload() {
    use cmedit_rs::render::Renderer;
    let mut e = Editor::new(39, 106, Config::default());
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;18;9t");
    let files = (0..20)
        .map(|i| Entry::new(format!("/work/Folder-{i:02}").into(), true, 0, 0))
        .collect();
    e.folder_ready("/work".into(), files, Visit::Open);
    let mut renderer = Renderer::default();
    assert!(renderer.frame(&e).contains("Ga=t,"));
    e.update(Key::Alt('v'));
    assert!(e.menu.as_ref().is_some_and(|m| m.open && m.bar.is_some()));
    let frame = renderer.frame(&e);
    assert!(!frame.contains("Ga=t,"));
    let edges: Vec<_> = frame
        .split("\x1b_Ga=p,")
        .skip(1)
        .map(|s| s.split('\x1b').next().unwrap())
        .filter(|s| s.contains("i=300") && s.contains(",x="))
        .collect();
    assert!(!edges.is_empty(), "lost entire icons at dropdown edges");
    assert!(edges.iter().all(|s| s.contains(",w=") && s.contains(",h=")));
    e.update(Key::Esc);
    let restored = renderer.frame(&e);
    assert!(restored.contains("Ga=p,"));
    assert!(!restored.contains("Ga=t,"));
}

#[test]
fn clipped_and_uncovered_folder_labels_keep_the_cell_fallback() {
    use cmedit_rs::render::Renderer;
    let mut e = Editor::new(24, 80, Config::default());
    e.caps.receive("_Gi=31;OK");
    e.caps.receive("[6;16;8t");
    let file = Entry::new("/work/👑.txt".into(), false, 0, 0);
    e.folder_ready("/work".into(), vec![file], Visit::Open);
    let mut renderer = Renderer::default();
    let frame = renderer.frame(&e);
    assert!(frame.contains("👑.txt"));
    assert_eq!(frame.matches("Ga=t,f=32,q=2,i=310").count(), 1);
    e.resize(8, 32);
    assert_eq!(e.grid().unwrap().cols, 2);
    let frame = renderer.frame(&e);
    assert!(!frame.contains("Ga=p,"));
    assert!(frame.contains('▲') && frame.contains("👑.txt"));
}

#[test]
fn shift_selection_reverses_then_collapses_on_the_survivor() {
    let mut f = Folder::new("/home/editor/proj".into());
    f.install(f.dir.clone(), entries(), Visit::Open);
    f.select(2, false, false);
    for i in [3, 4, 5, 4, 3] {
        f.select(i, true, false);
        assert_eq!(
            f.marks.iter().copied().collect::<Vec<_>>(),
            (2..=i).collect::<Vec<_>>()
        );
    }
    f.select(0, false, true);
    assert_eq!(f.selected, 3);
    f.select(2, false, true);
    assert!(f.marks.is_empty());
    assert_eq!(f.selected, 3);
    f.select(2, true, false);
    assert_eq!(f.marks.len(), 2);
    f.select(3, true, false);
    assert!(f.marks.is_empty());
    assert_eq!(f.selected, 3);
}
