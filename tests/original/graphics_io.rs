//! GfxTransportSpec probes, replies and private POSIX backing objects.
#[cfg(target_os = "linux")]
use super::Object;
use super::{Transfers, local_probe};
use crate::{
    caps::{Caps, kitty_reply},
    input::{Decoder, Key},
    original::Checks,
};

pub(crate) fn run(t: &mut Checks) {
    for (i, (body, id, ok)) in [
        ("i=31;OK", 31, true),
        ("i=31;EINVAL", 31, false),
        ("i=32;OK", 32, true),
        ("i=32;ENOENT:missing", 32, false),
        ("i=33;OK", 33, true),
        ("i=33;EINVAL:unsupported", 33, false),
        ("i=31,p=0;OK", 31, true),
        ("p=1,i=32;OK", 32, true),
        ("i=33,I=7;OK", 33, true),
    ]
    .into_iter()
    .enumerate()
    {
        let keys = Decoder::default().feed(format!("\x1b_G{body}\x1b\\").as_bytes(), false);
        t.eq(
            5430 + i,
            match keys.as_slice() {
                [Key::Reply(s)] => kitty_reply(s),
                _ => None,
            },
            Some((id, ok)),
        );
    }
    for (i, s) in ["i=99;EINVAL", "i=1;OK", "i=310;OK", ";OK"]
        .into_iter()
        .enumerate()
    {
        let keys = Decoder::default().feed(format!("\x1b_G{s}\x1b\\").as_bytes(), false);
        t.ok(5439 + i, matches!(keys.as_slice(), [Key::Unknown]));
    }
    let mut c = Caps::default();
    let mut tx = Transfers::default();
    let flags = |c: Caps, tx: &Transfers| (c.has_graphics(), tx.ready(), c.kitty_zlib());
    t.eq(5443, flags(c, &tx), (false, false, false));
    let mut out = vec![];
    for (i, (s, want)) in [
        ("_Gi=31;OK", (true, false, false)),
        ("_Gi=33;OK", (true, false, true)),
        ("_Gi=32;OK", (true, true, true)),
        ("_Gi=32;ENOENT", (true, false, true)),
    ]
    .into_iter()
    .enumerate()
    {
        c.receive(s);
        tx.reply(s, &mut out).unwrap();
        t.eq(5444 + i, flags(c, &tx), want)
    }
    t.eq(
        5448,
        local_probe('s', "/cm-123-ab-0"),
        "\x1b_Gi=32,s=1,v=1,a=q,t=s,f=32;L2NtLTEyMy1hYi0w\x1b\\",
    );
    t.ok(
        5449,
        local_probe('t', "/tmp/cmedit-tty-graphics-protocol-1.bin").contains("a=q,t=t,f=32;"),
    );
    let mut q = vec![];
    crate::platform::Terminal::query_compression(&mut q).unwrap();
    let q = String::from_utf8(q).unwrap();
    t.ok(5450, q.starts_with("\x1b_Gi=33,s=8,v=8,a=q,t=d,f=24,o=z;"));
    let bytes = q
        .split_once(';')
        .and_then(|(_, s)| s.strip_suffix("\x1b\\"))
        .and_then(crate::encoding::decode64);
    t.ok(
        5451,
        bytes.is_some_and(|b| {
            b.len() < 128 && crate::formats::inflate::zlib(&b, 192).is_ok_and(|s| s == [0; 192])
        }),
    );
    #[cfg(target_os = "linux")]
    shm(t);
}

#[cfg(target_os = "linux")]
fn shm(t: &mut Checks) {
    use std::{fs, os::unix::fs::MetadataExt, path::Path};
    let data = [0x10, 0x20, 0x30, 0xff, 0x40, 0x50, 0x60, 0xff];
    let o = Object::store(&data).unwrap();
    t.eq(5462, Object::KIND, 's');
    t.ok(5463, o.name.starts_with('/') && o.name.len() <= 31);
    let path = Path::new("/dev/shm").join(o.name.trim_start_matches('/'));
    t.eq(5464, fs::read(&path).unwrap(), data);
    t.eq(5465, fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    drop(o);
    t.ok(5466, !path.exists());
    // Model a terminal consuming the one-shot object before the owner drops.
    let o = Object::store(&data).unwrap();
    let path = Path::new("/dev/shm").join(o.name.trim_start_matches('/'));
    fs::remove_file(&path).unwrap();
    drop(o);
    t.ok(5467, !path.exists());
    let data = vec![0x5a; 4 * 1024 * 1024];
    let o = Object::store(&data).unwrap();
    let path = Path::new("/dev/shm").join(o.name.trim_start_matches('/'));
    t.ok(5468, fs::read(&path).unwrap() == data);
    drop(o);
    t.ok(5469, !path.exists());
}

// GfxTransportSpec.hs lines 550 and 576 are alternatives to the successful
// /dev/shm assertions recorded by the Linux run. Force write failures in
// an isolated subprocess. Never fill the shared volume or change its mode.
#[cfg(target_os = "linux")]
#[test]
fn unavailable_shm_falls_back_for_probe_and_large_image() {
    use crate::render::transport::Local;
    const CHILD: &str = "CMEDIT_TEST_SHM_WRITE_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        const TEST: &str = concat!(
            "app::graphics::original_graphics_io::",
            "unavailable_shm_falls_back_for_probe_and_large_image"
        );
        let child = std::process::Command::new("/bin/sh")
            .args(["-ec", r#"trap '' XFSZ; ulimit -f 0; exec "$@""#, "sh"])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            child.status.success() && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
            "limited subprocess: {child:?}"
        );
        return;
    }
    let mut tx = Transfers::default();
    let mut out = Vec::new();
    tx.reply("_Gi=31;OK", &mut out).unwrap();
    assert!(tx.pending.is_none() && !tx.ready() && out.is_empty());
    // A later allocation can also fail after a successful probe.
    tx.ready = true;
    for pixels in [
        &[0x10, 0x20, 0x30, 0xff, 0x40, 0x50, 0x60, 0xff][..],
        &vec![0x5a; 4 * 1024 * 1024],
    ] {
        assert!(tx.store(pixels).is_none());
        assert!(tx.objects.is_empty());
        assert_eq!(tx.bytes, 0);
    }
}
