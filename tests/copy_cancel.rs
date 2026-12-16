//! Synchronise at a reported write instead of assuming a particular disk speed.
use cmedit_rs::{browser::Operation, file, file_ops, jobs::Worker};
use std::{fs, sync::mpsc, time::Duration};

#[test]
fn cancelling_after_the_last_chunk_keeps_both_names_and_cleans_staging() {
    let root = std::env::temp_dir().join(format!("cmedit-rs-copy-cancel-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let src = root.join("source");
    let dest = root.join("destination");
    let payload = vec![93; 512 * 1024 + 13];
    fs::write(&src, &payload).unwrap();
    for replace in [false, true] {
        let op = if replace {
            fs::write(&dest, b"original").unwrap();
            Operation::Replace(
                src.clone(),
                dest.clone(),
                file::stamp(&dest).unwrap().unwrap(),
                false,
            )
        } else {
            Operation::Copy(src.clone(), dest.clone())
        };
        let mut worker = Worker::<()>::default();
        let (progress, saw_last) = mpsc::channel();
        let (resume, resumed) = mpsc::channel();
        let (complete, ended) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        worker.start(move |stop, _| {
            let result = file_ops::perform(&op, &stop, |done, total| {
                if done == total {
                    progress.send(()).unwrap();
                    resumed.recv_timeout(timeout).unwrap();
                }
            });
            complete.send(result).unwrap();
        });
        saw_last.recv_timeout(timeout).unwrap();
        worker.request_stop();
        resume.send(()).unwrap();
        let result = ended.recv_timeout(timeout).unwrap();
        assert_eq!(result.unwrap_err().to_string(), "Cancelled");
        assert_eq!(fs::read(&src).unwrap(), payload);
        if replace {
            assert_eq!(fs::read(&dest).unwrap(), b"original")
        } else {
            assert!(!dest.exists())
        }
        assert_eq!(root.read_dir().unwrap().count(), 1 + usize::from(replace));
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn replacing_a_tree_never_claims_an_unobserved_target_or_its_own_parent() {
    use cmedit_rs::document::Stamp;
    let root = std::env::temp_dir().join(format!("cmedit-tree-swap-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let src = root.join("from");
    let dst = root.join("into");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    fs::write(src.join("new"), b"new").unwrap();
    fs::write(dst.join("old"), b"old").unwrap();
    let op = |source, moving| {
        let m = dst.symlink_metadata().unwrap();
        Operation::ReplaceTree {
            source,
            dest: dst.clone(),
            stamp: Stamp {
                modified: m.modified().unwrap(),
                len: m.len(),
            },
            moving,
            dest_dir: true,
        }
    };
    let inner = dst.join("old");
    assert!(file_ops::perform(&op(inner, true), &Default::default(), |_, _| {}).is_err());
    let target = op(src.clone(), false);
    let saved = root.join("original");
    let mut changed = false;
    let failed = file_ops::perform(&target, &Default::default(), |_, _| {
        if !changed {
            changed = true;
            fs::rename(&dst, &saved).unwrap();
            fs::write(&dst, b"another writer").unwrap();
        }
    });
    assert!(changed && failed.is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"another writer");
    assert_eq!(fs::read(saved.join("old")).unwrap(), b"old");
    fs::remove_file(&dst).unwrap();
    fs::rename(&saved, &dst).unwrap();
    let occupied = root.join(".into.cmedit-old");
    fs::write(&occupied, b"mine").unwrap();
    file_ops::perform(&op(src.clone(), false), &Default::default(), |_, _| {}).unwrap();
    assert_eq!(fs::read(&occupied).unwrap(), b"mine");
    assert_eq!(fs::read(dst.join("new")).unwrap(), b"new");
    assert!(!dst.join("old").exists());
    assert_eq!(fs::read(src.join("new")).unwrap(), b"new");
    assert_eq!(root.read_dir().unwrap().count(), 3);
    fs::remove_dir_all(root).unwrap();
}
