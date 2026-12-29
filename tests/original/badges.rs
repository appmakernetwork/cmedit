//! FolderPolishSpec. Status bytes are reduced to per-child badges, so
//! inspect both the root and the renamed file's containing directory.
use super::{
    Badge, Marks,
    State::{self, *},
    classify,
};
use crate::{
    editor::Editor,
    folder::{
        Visit,
        naming::original_naming::{listing, shown},
        original_dir_sort::{ROOT, entry, folder, get},
    },
    input::Key,
    original::{
        Checks,
        editor::{editor, screen},
    },
};
fn own(s: State) -> Option<Badge> {
    Some(Badge {
        state: s,
        inside: false,
    })
}
fn inside(s: State) -> Option<Badge> {
    Some(Badge {
        state: s,
        inside: true,
    })
}
fn badge(m: &Marks, s: &str) -> Option<Badge> {
    m.badge(&entry(s, false, 0))
}
fn records(t: &mut Checks) {
    let out=b" M src/a.hs\0A  new file.txt\0R  docs/new name.md\0docs/old.md\0?? notes\nwith newline.txt\0!! build/\0UU conflict.hs\0?? half";
    let m = Marks::parse(b"", out);
    let doc = Marks::parse(b"docs/", out);
    t.ok(9213, m.by_name.len() == 6 && badge(&m, "half").is_none());
    t.ok(
        9214,
        badge(&doc, "new name.md") == own(Staged) && badge(&doc, "old.md").is_none(),
    );
    t.eq(9215, badge(&m, "notes\nwith newline.txt"), own(Untracked));
    t.eq(9216, badge(&m, "new file.txt"), own(Staged));
    let states = |p: &[&[u8]]| p.iter().filter_map(|xy| classify(xy)).collect::<Vec<_>>();
    t.eq(
        9217,
        states(&[b" M", b"A ", b"MM"]),
        [Modified, Staged, Modified],
    );
    t.eq(
        9218,
        states(&[b"??", b"!!", b"UU", b"AA"]),
        [Untracked, Ignored, Conflict, Conflict],
    );
    t.eq(9219, classify(b"R "), Some(Staged));
    let out=b" M src/a.hs\0A  README.md\0?? tmp/\0!! build/\0!! src/x.o\0UU lib/deep/c.hs\0?? src/new.hs\0 M src\0";
    let top = Marks::parse(b"", out);
    t.eq(9221, badge(&top, "README.md"), own(Staged));
    t.eq(9222, badge(&top, "lib"), inside(Conflict));
    t.eq(9223, badge(&top, "src"), own(Modified));
    t.eq(
        9224,
        (badge(&top, "tmp"), badge(&top, "build")),
        (own(Untracked), own(Ignored)),
    );
    t.eq(9225, top.inherited, None);
    let sub = Marks::parse(b"src/", out);
    t.eq(
        9226,
        ["a.hs", "new.hs", "x.o"].map(|s| badge(&sub, s)),
        [own(Modified), own(Untracked), own(Ignored)],
    );
    t.eq(
        9227,
        badge(&Marks::parse(b"lib/", b"!! lib/deep/a.o\0"), "deep"),
        None,
    );
    let tmp = Marks::parse(b"tmp/x/", out);
    t.ok(
        9228,
        tmp.by_name.is_empty() && tmp.inherited == own(Untracked),
    );
    t.eq(9229, badge(&tmp, "anything"), own(Untracked));
    t.eq(
        9230,
        [Modified, Staged, Untracked, Conflict].map(|state| {
            Badge {
                state,
                inside: false,
            }
            .letter()
        }),
        ['M', 'A', 'U', '!'],
    );
}
fn landed(gfx: bool) -> Editor {
    let mut e = if gfx {
        shown()
    } else {
        let mut e = editor("");
        e.resize(40, 120);
        e.folder_ready(ROOT.into(), listing(), Visit::Open);
        e
    };
    e.config.folder_git = true;
    get(&mut e).git = Marks::parse(b"", b" M main.hs\0A  src/a.hs\0!! photo.JPG\0");
    e
}
fn cell(e: &Editor, s: &str) -> char {
    let f = folder(e);
    let i = f.entries.iter().position(|v| v.name == s).unwrap();
    let g = e.grid().unwrap();
    let r = g.rect(f.top, i).unwrap();
    let frame = screen(e);
    let (x, y) = if g.details {
        (r.x + 3, r.y)
    } else {
        let row = (r.y..r.y + r.h)
            .find(|&y| {
                frame
                    .line_text(y)
                    .chars()
                    .skip(r.x)
                    .take(r.w)
                    .collect::<String>()
                    .contains(s)
            })
            .unwrap_or(r.y + r.h - 1);
        (r.x + r.w - 1, row)
    };
    frame.cells[y * e.cols + x].ch
}
pub(crate) fn run(t: &mut Checks) {
    records(t);
    let e = landed(true);
    let m = &folder(&e).git;
    t.eq(
        9246,
        ["main.hs", "src", "README.md"].map(|s| badge(m, s)),
        [own(Modified), inside(Staged), None],
    );
    let mut off = landed(false);
    off.config.folder_git = false;
    off.update(Key::Ctrl('2'));
    t.eq(9249, cell(&off, "main.hs"), ' ');
    let e = landed(false);
    t.eq(9250, cell(&e, "main.hs"), 'M');
    t.eq(9251, cell(&e, "src"), '●');
    t.ok(9252, cell(&e, "photo.JPG") != 'I');
    t.eq(9253, cell(&e, "README.md"), ' ');
    t.eq(9254, folder(&e).git.badge(&folder(&e).entries[0]), None);
    t.ok(
        9309,
        [false, true].into_iter().all(|gfx| {
            let mut e = landed(gfx);
            e.update(Key::Ctrl('2'));
            cell(&e, "main.hs") == 'M' && cell(&e, "src") == '●' && cell(&e, "README.md") == ' '
        }),
    );
    ignored(t);
}

fn ignored(t: &mut Checks) {
    use crate::render::original_frames::dimmed;
    let mut e = landed(true);
    e.update(Key::Ctrl('2'));
    let ignored = dimmed(&e, "photo.JPG");
    let normal = dimmed(&e, "main.hs");
    get(&mut e).reveal(&std::path::Path::new(ROOT).join("photo.JPG"));
    e.update(Key::Ctrl('x'));
    t.eq(
        9310,
        (ignored, normal, dimmed(&e, "photo.JPG")),
        (Some(true), Some(false), Some(true)),
    );
}
