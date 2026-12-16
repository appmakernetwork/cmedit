//! FolderPolishSpec rename guards. All no-replace and hard-link probes
//! use private files. No recursive delete implementation is substituted.
use super::{Operation, perform, rename_checked};
use crate::{
    original::{Checks, Scratch},
    platform,
};
use std::{fs, io};
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tree = tmp.0.join("tree");
        let locked = tree.join("locked");
        fs::create_dir_all(&locked).unwrap();
        tmp.file("tree/locked/inside.txt", "x");
        let mode = locked.metadata().unwrap().permissions();
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode.mode() & !0o100)).unwrap();
        let result = perform(&Operation::DeleteTree(tree), &Default::default(), |_, _| {});
        let kept = locked.is_dir();
        if kept {
            fs::set_permissions(&locked, mode).unwrap();
        }
        t.eq(
            9272,
            result.err().map(|e| e.kind()),
            Some(io::ErrorKind::PermissionDenied),
        );
        t.ok(9273, kept);
    }
    let taken = |r: io::Result<_>| r.is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists);
    let attempt = |from: &str, to: &str| {
        perform(
            &Operation::Rename(tmp.0.join(from), tmp.0.join(to)),
            &Default::default(),
            |_, _| {},
        )
    };
    tmp.file("a.txt", "A");
    t.ok(9274, attempt("a.txt", "b.txt").is_ok());
    let notes = tmp.file("notes.md", "note");
    let caps = tmp.0.join("Notes.md");
    // On a case-insensitive filesystem lstat of the second spelling
    // would resolve to the source even though there is only one entry.
    let r = rename_checked(&notes, &caps, notes.symlink_metadata());
    t.ok(
        9275,
        r.is_ok() && fs::read(&caps).is_ok_and(|s| s == b"note"),
    );
    if !notes.exists() {
        fs::rename(&caps, &notes).unwrap();
    }
    let distinct = tmp.file("different.md", "different");
    t.ok(
        9276,
        taken(rename_checked(&notes, &caps, distinct.symlink_metadata())),
    );
    let a = tmp.file("a.txt", "A");
    let b = tmp.0.join("b.txt");
    fs::remove_file(&b).unwrap();
    fs::hard_link(&a, &b).unwrap();
    t.ok(9277, taken(attempt("a.txt", "b.txt")));
    let link = tmp.0.join("second-name.md");
    fs::hard_link(&notes, &link).unwrap();
    t.ok(
        9278,
        taken(rename_checked(&notes, &caps, link.symlink_metadata())),
    );
    fs::remove_file(&b).unwrap();
    tmp.file("b.txt", "B");
    t.ok(
        9279,
        platform::rename_new(&a, &b).is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists),
    );
    t.ok(
        9280,
        fs::read(&a).unwrap() == b"A" && fs::read(&b).unwrap() == b"B",
    );
    let c = tmp.0.join("c.txt");
    t.ok(
        9281,
        platform::rename_new(&a, &c).is_ok() && fs::read(&c).unwrap() == b"A",
    );
    #[cfg(unix)]
    {
        let identity = |p: &std::path::Path| {
            p.symlink_metadata()
                .ok()
                .as_ref()
                .map(platform::file_identity)
        };
        t.eq(9282, identity(&a), None);
        let (ib, ic) = (identity(&b), identity(&c));
        t.ok(9283, ib.is_some() && ic.is_some() && ib != ic);
        let d = tmp.0.join("d.txt");
        fs::hard_link(&c, &d).unwrap();
        t.ok(9284, identity(&d).is_some() && identity(&d) == ic);
    }
}
