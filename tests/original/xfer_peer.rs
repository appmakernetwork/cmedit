//! The other end of FileXferSpec's session. Real files live below two
//! disposable roots. Both directions are serialized via OSC 5113 and the
//! worker sees replies only through Driver::reply. Hostile names are
//! untrusted payloads only. Never resolve them on the real filesystem.
use super::{Checks, Driver, Message, shown};
use crate::{
    folder::{Entry, Visit},
    formats::{deflate::Zlib, inflate},
    original::Scratch,
    transfer::{
        Kind::{self, *},
        Task::{self, Download, Upload},
    },
};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Component, Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
const LIMIT: usize = 64 * 1024 * 1024;
const STALE: &str = "not-a-real-entry";
#[derive(Clone, Copy, PartialEq, Default)]
enum Behaviour {
    #[default]
    Normal,
    Refuse,
    Hostile,
    Short,
    Long,
}
struct Sink {
    to: PathBuf,
    zipped: bool,
    kind: Kind,
    bytes: Vec<u8>,
}
#[derive(Default)]
struct Peer {
    home: PathBuf,
    behaviour: Behaviour,
    uploads: usize,
    requests: Vec<(String, PathBuf)>,
    files: HashMap<String, Sink>,
}
fn status(sid: &str, file: &str, s: &str, size: Option<u64>) -> Message {
    Message {
        file: file.into(),
        status: s.into(),
        size,
        ..Message::new("status", sid)
    }
}
fn paths(p: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<_> = p.read_dir().unwrap().map(|p| p.unwrap().path()).collect();
    entries.sort();
    entries
}
fn listing(out: &mut Vec<Message>, sid: &str, fid: &str, p: &Path, parent: String) {
    let Ok(meta) = p.symlink_metadata() else {
        out.push(status(sid, fid, "ENOENT:Failed to read spec", None));
        return;
    };
    assert!(!meta.is_symlink());
    let id = out.len().to_string();
    out.push(Message {
        file: fid.into(),
        name: p.to_str().unwrap().into(),
        parent,
        kind: if meta.is_dir() { Directory } else { Regular },
        status: id.clone(),
        size: Some(if meta.is_dir() { 0 } else { meta.len() }),
        ..Message::new("file", sid)
    });
    if meta.is_dir() {
        for child in paths(p) {
            listing(out, sid, fid, &child, id.clone())
        }
    }
}
impl Peer {
    fn expand(&self, s: &str) -> PathBuf {
        let p = Path::new(s.strip_prefix("~/").unwrap_or(s));
        assert!(
            p.components().all(|c| matches!(c, Component::Normal(_))),
            "unsafe fake peer path {p:?}"
        );
        self.home.join(p)
    }
    fn names(&self, sid: &str) -> Vec<Message> {
        let mut out = vec![status(sid, "", "OK", None)];
        if self.behaviour == Behaviour::Hostile {
            let good = self.home.join("ok.txt");
            let long = format!("/x/{}", "a".repeat(5000));
            for (id, parent, name, kind) in [
                ("1", "", good.to_str().unwrap(), Regular),
                ("2", "", "/etc/..", Directory),
                ("3", "", "../../escape.txt", Regular),
                ("4", "1", "/x/child.txt", Regular),
                ("5", "99", "/x/orphan.txt", Regular),
                ("6", "", "a\\b", Regular),
                ("7", "", "/x/sl", Symlink),
                ("8", "", &long, Regular),
            ] {
                out.push(Message {
                    file: "0".into(),
                    kind,
                    name: name.into(),
                    status: id.into(),
                    parent: parent.into(),
                    size: Some(5),
                    ..Message::new("file", sid)
                });
            }
        } else {
            for (file, p) in &self.requests {
                listing(&mut out, sid, file, p, String::new());
            }
        }
        out.push(Message {
            name: self.home.to_str().unwrap().into(),
            ..status(sid, "", "OK", None)
        });
        out
    }
    fn data(&self, m: &Message) -> Vec<Message> {
        let mut bytes = if self.behaviour == Behaviour::Hostile {
            b"fine\n".to_vec()
        } else {
            let p = Path::new(&m.name);
            assert!(p.canonicalize().is_ok_and(|f| f.starts_with(&self.home)));
            fs::read(p).unwrap()
        };
        if m.zipped {
            let mut z = Zlib::default();
            let mut out = z.feed(&bytes);
            out.extend(z.finish());
            bytes = out;
        } else {
            match self.behaviour {
                Behaviour::Short => bytes.truncate(1000),
                Behaviour::Long => bytes.resize(bytes.len() + 5000, 0),
                _ => {}
            }
        }
        let n = bytes.len().div_ceil(4096).max(1);
        (0..n)
            .map(|i| Message {
                file: m.file.clone(),
                data: bytes[i * 4096..((i + 1) * 4096).min(bytes.len())].to_vec(),
                ..Message::new(if i + 1 == n { "end_data" } else { "data" }, &m.id)
            })
            .collect()
    }
    fn accept(&mut self, m: &Message) -> Vec<Message> {
        let file = &m.file;
        let sid = &m.id;
        let reply = |s, size| vec![status(sid, file, s, size)];
        match m.action {
            "send" => reply(
                if self.behaviour == Behaviour::Refuse {
                    "EPERM:User refused the transfer"
                } else {
                    "OK"
                },
                None,
            ),
            "receive" => {
                self.uploads = m.size.unwrap() as usize;
                vec![]
            }
            "finish" | "cancel" => vec![],
            "file" if self.requests.len() < self.uploads => {
                self.requests.push((file.clone(), self.expand(&m.name)));
                if self.requests.len() == self.uploads {
                    self.names(sid)
                } else {
                    vec![]
                }
            }
            "file" if self.uploads > 0 => self.data(m),
            "file" => {
                let p = self.expand(&m.name);
                if m.kind == Directory {
                    fs::create_dir_all(p).unwrap();
                    return reply("OK", None);
                }
                if p.is_dir() && m.kind == Regular {
                    return reply("EISDIR:Cannot replace the existing directory", None);
                }
                let size = p.metadata().ok().map(|v| v.len());
                self.files.insert(
                    file.clone(),
                    Sink {
                        to: p,
                        zipped: m.zipped,
                        kind: m.kind,
                        bytes: vec![],
                    },
                );
                if m.kind == Regular {
                    reply("STARTED", size)
                } else {
                    vec![]
                }
            }
            "data" | "end_data" => {
                let sink = self.files.get_mut(file).unwrap();
                sink.bytes.extend_from_slice(&m.data);
                if m.action == "data" {
                    let n = if sink.zipped {
                        inflate::original::prefix_length(&sink.bytes, LIMIT)
                    } else {
                        sink.bytes.len()
                    };
                    return if n > 0 {
                        reply("PROGRESS", Some(n as u64))
                    } else {
                        vec![]
                    };
                }
                let sink = self.files.remove(file).unwrap();
                let data = if sink.zipped {
                    inflate::zlib(&sink.bytes, LIMIT).unwrap()
                } else {
                    sink.bytes
                };
                fs::create_dir_all(sink.to.parent().unwrap()).unwrap();
                assert!(
                    sink.to
                        .parent()
                        .unwrap()
                        .canonicalize()
                        .unwrap()
                        .starts_with(&self.home)
                );
                if sink.kind == Symlink {
                    let link = std::str::from_utf8(&data)
                        .unwrap()
                        .strip_prefix("path:")
                        .unwrap();
                    assert_eq!(link, "x.bin");
                    symlink(link, sink.to).unwrap();
                } else {
                    assert!(!sink.to.is_symlink());
                    fs::write(sink.to, &data).unwrap();
                }
                reply("OK", Some(data.len() as u64))
            }
            _ => panic!("unexpected command {m:?}"),
        }
    }
}

#[derive(Default)]
struct Outcome {
    commands: Vec<Message>,
    message: String,
    refresh: bool,
}
impl Outcome {
    fn sent(&self, s: &str) -> bool {
        self.commands.iter().any(|c| c.action == s)
    }
    fn ok(&self) -> bool {
        self.sent("finish") && !self.sent("cancel")
    }
}
fn session(home: &Path, task: Task, behaviour: Behaviour, cancel: Option<usize>) -> Outcome {
    let mut peer = Peer {
        home: home.canonicalize().unwrap(),
        behaviour,
        ..Peer::default()
    };
    let mut driver = Driver::default();
    let mut e = shown(true);
    if let Upload(_, into) = &task {
        // A stale listing makes the refresh observable, even on error.
        e.folder_ready(
            into.clone(),
            vec![Entry::new(into.join(STALE), false, 0, 0)],
            Visit::Open,
        );
        assert!(
            e.doc()
                .folder
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .any(|p| p.path.ends_with(STALE))
        );
    }
    driver.start(&mut e, task);
    assert!(driver.busy());
    let mut result = Outcome::default();
    let mut count = 0;
    let deadline = Instant::now() + Duration::from_secs(30);
    while driver.busy() {
        assert!(Instant::now() < deadline, "peer stalled at {}", e.status);
        let mut out = vec![];
        driver.pump(&mut e, &mut out).unwrap();
        if out.is_empty() {
            if !driver.fast() {
                thread::park_timeout(Duration::from_millis(1))
            }
            continue;
        }
        for packet in std::str::from_utf8(&out)
            .unwrap()
            .split_terminator("\x1b\\")
        {
            let command = Message::parse(packet.strip_prefix("\x1b]5113;").unwrap()).unwrap();
            assert_eq!(command.id, driver.id);
            let replies = peer.accept(&command);
            result.commands.push(command);
            for reply in replies {
                let data =
                    matches!(reply.action, "data" | "end_data") || reply.code() == "PROGRESS";
                let wire = reply.wire();
                driver.reply(&wire[1..]);
                if data {
                    count += 1;
                    if Some(count) == cancel {
                        driver.cancel();
                        break;
                    }
                }
            }
        }
    }
    result.refresh = e
        .doc()
        .folder
        .as_ref()
        .is_some_and(|f| !f.entries.iter().any(|p| p.path.ends_with(STALE)));
    result.message = e.status;
    result
}

fn pattern(seed: usize, n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + seed) ^ (i / 7)) as u8).collect()
}
fn dir(root: &Path, s: &str) -> PathBuf {
    let p = root.join(s);
    fs::create_dir_all(&p).unwrap();
    p
}
fn bytes(root: &Path, name: &str, want: &[u8]) -> bool {
    fs::read(root.join(name)).is_ok_and(|v| v == want)
}
fn upload(into: &Path, names: &[&str]) -> Task {
    Upload(
        names.iter().copied().map(String::from).collect(),
        into.to_owned(),
    )
}
fn download(here: &Path, names: &[&str], dest: &str) -> Task {
    Download(names.iter().map(|s| here.join(s)).collect(), dest.into())
}
fn setup_upload(there: &Path, into: &Path) {
    dir(there, "docs/inner");
    fs::write(there.join("docs/r.txt"), b"report\n").unwrap();
    fs::write(there.join("docs/inner/s.txt"), pattern(9, 20000)).unwrap();
    fs::write(there.join("photo.jpg"), pattern(5, 120000)).unwrap();
    fs::write(into.join("photo.jpg"), b"mine\n").unwrap();
}
fn photo(into: &Path) -> bool {
    bytes(into, "photo.jpg", b"mine\n") && bytes(into, "photo-copy.jpg", &pattern(5, 120000))
}
fn docs(into: &Path) -> bool {
    bytes(into, "docs/r.txt", b"report\n") && bytes(into, "docs/inner/s.txt", &pattern(9, 20000))
}
pub(super) fn run(t: &mut Checks) {
    use Behaviour::*;
    let scratch = Scratch::new();
    let root = dir(&scratch.0, "root");
    let here = dir(&root, "here");
    let there = dir(&root, "there");
    dir(&here, "proj/sub");
    let downloads = dir(&there, "Downloads");
    let big: String = (1..=60_000)
        .map(|i| format!("row {i}, a line of a big text file\n"))
        .collect();
    fs::write(here.join("a.txt"), b"alpha\n").unwrap();
    fs::write(here.join("big.txt"), &big).unwrap();
    fs::write(here.join("proj/x.bin"), pattern(3, 9000)).unwrap();
    fs::write(here.join("proj/sub/y.txt"), b"").unwrap();
    symlink("x.bin", here.join("proj/link")).unwrap();
    fs::write(downloads.join("a.txt"), b"already there\n").unwrap();
    let play = |task, behaviour, cancel| session(&there, task, behaviour, cancel);
    let r = play(
        download(&here, &["a.txt", "big.txt", "proj"], "~/Downloads"),
        Normal,
        None,
    );
    t.ok(9825, r.ok());
    t.ok(
        9826,
        bytes(&downloads, "a-copy.txt", b"alpha\n")
            && bytes(&downloads, "a.txt", b"already there\n"),
    );
    t.ok(
        9827,
        bytes(&downloads, "big.txt", big.as_bytes())
            && bytes(&downloads, "proj/x.bin", &pattern(3, 9000))
            && bytes(&downloads, "proj/sub/y.txt", b""),
    );
    t.ok(
        9828,
        downloads
            .join("proj/link")
            .read_link()
            .is_ok_and(|v| v == Path::new("x.bin")),
    );
    t.ok(
        9829,
        r.commands.iter().any(|m| m.zipped) && r.commands.iter().all(|m| m.data.len() <= 4096),
    );
    t.ok(
        9830,
        r.commands.last().is_some_and(|m| m.action == "finish"),
    );
    t.ok(9831, r.message.contains("~/Downloads"));
    let r = play(download(&here, &["a.txt"], "~/Downloads"), Refuse, None);
    t.ok(
        9832,
        !r.ok()
            && r.message.contains("refused")
            && matches!(r.commands.as_slice(),[m] if m.action=="send"),
    );

    let into = dir(&root, "into");
    setup_upload(&there, &into);
    let r = play(
        upload(&into, &["~/photo.jpg", "docs", "~/missing.txt"]),
        Normal,
        None,
    );
    t.ok(9833, photo(&into));
    t.ok(9834, docs(&into));
    t.eq(
        9835,
        (!r.ok(), r.message.contains("missing.txt"), r.refresh),
        (true, true, true),
    );
    t.ok(
        9836,
        paths(&into)
            .iter()
            .all(|p| !p.to_string_lossy().contains(".cmedit-part")),
    );

    fs::write(there.join("huge.bin"), pattern(1, 3 * 1024 * 1024)).unwrap();
    let into2 = dir(&root, "into2");
    let r = play(upload(&into2, &["~/huge.bin"]), Normal, Some(20));
    t.ok(
        9837,
        !r.ok()
            && r.message.to_lowercase().contains("cancel")
            && r.sent("cancel")
            && paths(&into2).is_empty(),
    );
    let r = play(
        download(&here, &["big.txt"], "~/Elsewhere"),
        Normal,
        Some(5),
    );
    t.ok(9838, !r.ok() && r.sent("cancel") && !r.sent("finish"));

    fs::write(there.join("ok.txt"), b"fine\n").unwrap();
    let into3 = dir(&root, "into3");
    let r = play(upload(&into3, &["x"]), Hostile, None);
    let expected = [into3.join("escape.txt"), into3.join("ok.txt")];
    let escaped = root.join("escape.txt").exists() || scratch.0.join("escape.txt").exists();
    t.eq(9839, (paths(&into3) == expected, escaped), (true, false));
    t.ok(9840, r.message.contains("skipped"));

    fs::write(there.join("small.bin"), pattern(7, 3000)).unwrap();
    let into4 = dir(&root, "into4");
    let r = play(upload(&into4, &["~/small.bin"]), Short, None);
    t.eq(
        9841,
        (
            !r.ok(),
            r.message.contains("incomplete"),
            paths(&into4).is_empty(),
        ),
        (true, true, true),
    );
    let r = play(upload(&into4, &["~/small.bin"]), Long, None);
    t.eq(
        9842,
        (
            !r.ok(),
            r.message.contains("more of small.bin"),
            r.sent("cancel"),
            paths(&into4).is_empty(),
        ),
        (true, true, true, true),
    );
    let into5 = dir(&root, "into5");
    symlink(root.join("nowhere"), into5.join("photo.jpg")).unwrap();
    let r = play(upload(&into5, &["~/photo.jpg"]), Normal, None);
    t.ok(
        9843,
        r.ok()
            && into5.join("photo.jpg").is_symlink()
            && bytes(&into5, "photo-copy.jpg", &pattern(5, 120000)),
    );
    let secret = here.join("secret.txt");
    fs::write(&secret, b"s\n").unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    let r = play(
        download(&here, &["secret.txt", "a.txt"], "~/D2"),
        Normal,
        None,
    );
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    let opened = r
        .commands
        .iter()
        .any(|c| c.action == "file" && c.name.contains("secret") && c.file.starts_with('f'));
    t.eq(
        9844,
        (
            !r.ok(),
            r.message.contains("secret.txt"),
            !there.join("D2/secret.txt").exists(),
            !opened,
            bytes(&there, "D2/a.txt", b"alpha\n"),
        ),
        (true, true, true, true, true),
    );
}

// Isolate any failure of the multi-item request from a failure to receive
// the valid directory and image in the same fixture.
#[test]
fn transfers_valid_uploads_and_refreshes_with_no_missing_spec() {
    let scratch = Scratch::new();
    let there = dir(&scratch.0, "there");
    let into = dir(&scratch.0, "into");
    setup_upload(&there, &into);
    let r = session(
        &there,
        upload(&into, &["~/photo.jpg", "docs"]),
        Behaviour::Normal,
        None,
    );
    assert!(
        r.ok() && r.refresh && photo(&into) && docs(&into),
        "{}",
        r.message
    );
}
