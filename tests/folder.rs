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
    let mut e = Editor::new(32, 120, Config::default());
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
