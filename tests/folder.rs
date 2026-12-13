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
