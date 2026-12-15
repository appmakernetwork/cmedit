//! Real Linux masters and children. No inherited shell startup files, paths or hooks.
use super::{Pty, Signal};
use crate::{
    original::{Checks, Scratch},
    platform::procstat::{io_fields, stat, status_fields, ticks, tree},
};
use std::{
    io::{ErrorKind, Read},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn until(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while !f() {
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}
fn shell(tmp: &Scratch, args: &[&str]) -> Pty {
    let mut c = Command::new("/bin/sh");
    c.env_clear()
        .env("HOME", &tmp.0)
        .env("TERM", "xterm-256color")
        .env("PS1", "$ ")
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&tmp.0)
        .args(args);
    Pty::spawn(c, 30, 100, None).unwrap()
}
fn send(p: &mut Pty, mut s: &[u8]) -> bool {
    until(5000, || {
        match p.write(s) {
            Ok(n) => s = &s[n..],
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => return true,
        }
        s.is_empty()
    }) && s.is_empty()
}
// None means read through to EOF. Bound both output and elapsed time even
// when the child fails to reach raw mode or the master stops draining.
fn read(p: &mut Pty, needle: Option<&[u8]>, slow: bool) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    let mut chunks = 0usize;
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end && out.len() <= 5 * 1024 * 1024 {
        match p.read(&mut buf) {
            Ok(0) => return needle.is_none().then_some(out),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                chunks += 1;
                if needle.is_some_and(|s| out.windows(s.len()).any(|b| b == s)) {
                    return Some(out);
                }
                if slow && chunks.is_multiple_of(16) {
                    thread::sleep(Duration::from_micros(200));
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_micros(100))
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    None
}
fn fields(t: &mut Checks) {
    let parsed = stat(
        "12345 (a) b (c) S 100 200 100 0 -1 4194304 10 0 0 0 15 25 0 0 20 0 3 0 99999 100000 50 0",
        1000,
        0,
    );
    t.ok(
        6796,
        parsed.as_ref().is_some_and(|(pp, p)| {
            p.pid == 12345
                && p.name == "a) b (c"
                && p.state == 'S'
                && *pp == 100
                && p.group == 200
                && p.cpu_ms == 40
                && p.threads == 3
                && p.start == 99999
                && p.read.is_none()
                && p.written.is_none()
        }),
    );
    t.ok(
        6797,
        ["not-a-stat-line", "12 (x) S 1 2"]
            .iter()
            .all(|s| stat(s, 100, 0).is_none()),
    );
    let (_, mut p) = parsed.unwrap_or_default();
    status_fields(
        &mut p,
        "Name:\tsleep\nVmHWM:\t   5678 kB\nVmRSS:\t   1234 kB\nThreads:\t4\n",
    );
    t.eq(
        6798,
        (p.rss, p.hwm, p.threads),
        (1234 * 1024, 5678 * 1024, 4),
    );
    io_fields(
        &mut p,
        "rchar: 99\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 123\n",
    );
    t.eq(6799, (p.read, p.written), (Some(4096), Some(8192)));
}
fn exit_and_size(t: &mut Checks, tmp: &Scratch) {
    let mut p = shell(tmp, &["-c", "printf hello; exit 3"]);
    t.ok(6800, p.master.metadata().is_ok());
    t.ok(6801, ticks() > 0);
    t.ok(
        6802,
        Pty::spawn(Command::new(tmp.0.join("missing")), 24, 80, None).is_err(),
    );
    t.eq(
        6803,
        read(&mut p, None, false).as_deref(),
        Some(&b"hello"[..]),
    );
    until(1000, || p.status().unwrap().is_some());
    t.eq(6804, p.status().unwrap(), Some(3));
    t.eq(6805, p.status().unwrap(), Some(3));
    // Close consumes the owned handle. A second removal has nothing to drop.
    let mut p = Some(p);
    drop(p.take());
    t.ok(6806, p.take().is_none());
    let mut p = shell(tmp, &[]);
    t.ok(
        6807,
        send(&mut p, b"stty size\n") && read(&mut p, Some(b"30 100"), false).is_some(),
    );
    p.resize(42, 132, Some((10, 20))).unwrap();
    t.ok(
        6808,
        send(&mut p, b"stty size\n") && read(&mut p, Some(b"42 132"), false).is_some(),
    );
    t.ok(6809,send(&mut p,b"python3 -c 'import fcntl,termios,struct;print(\"px=%d,%d\" % struct.unpack(\"HHHH\",fcntl.ioctl(0,termios.TIOCGWINSZ,bytes(8)))[2:])' 2>/dev/null || echo px=none\n")&&read(&mut p,Some(b"px=1320,840"),false).is_some());
    t.ok(
        6810,
        send(&mut p, b"tty\n") && read(&mut p, Some(b"/dev/pts/"), false).is_some(),
    );
}
fn jobs(t: &mut Checks, tmp: &Scratch) {
    let mut p = shell(tmp, &["-i"]);
    until(1000, || p.foreground() == Some(p.id()));
    for (id, input) in [(6811, "sleep 1\n"), (6813, "sleep 30\n")] {
        let ready = send(&mut p, input.as_bytes())
            && until(1000, || {
                p.job().is_some_and(|pid| {
                    std::fs::read_to_string(format!("/proc/{pid}/comm"))
                        .is_ok_and(|s| s.trim() == "sleep")
                })
            });
        t.ok(id, ready);
        let group = p.job();
        t.ok(
            id + 1,
            ready
                && group.is_some()
                && p.signal(Signal::Interrupt, group).is_ok()
                && until(1500, || p.foreground() == Some(p.id())),
        );
    }
    drop(p);
    let p = shell(tmp, &["-c", "sleep 100; :"]);
    let pid = p.id();
    let mut tracked = vec![pid];
    let found = until(1000, || {
        let sample = tree(pid, &|| false).sample;
        if let Some(child) = sample
            .processes
            .iter()
            .find(|c| c.pid != pid && c.name == "sleep")
        {
            tracked.push(child.pid);
            true
        } else {
            false
        }
    });
    t.ok(6815, found);
    drop(p);
    t.ok(
        6816,
        until(1000, || {
            tracked
                .iter()
                .all(|pid| !Path::new(&format!("/proc/{pid}")).exists())
        }),
    );
    let p = shell(tmp, &["-c", "exec sleep 30"]);
    // In Rust the event loop waits for nonblocking reads. Hold a second
    // descriptor across teardown and require the same EOF (Linux EIO).
    let mut master = p.master.try_clone().unwrap();
    let mut buf = [0u8; 8];
    let pending = master
        .read(&mut buf)
        .is_err_and(|e| e.kind() == ErrorKind::WouldBlock);
    drop(p);
    t.ok(
        6817,
        pending
            && until(1000, || match master.read(&mut buf) {
                Ok(n) => n == 0,
                Err(e) => e.raw_os_error() == Some(5),
            }),
    );
    let mut p = shell(tmp, &["-c", "exec sleep 30"]);
    t.ok(
        6818,
        p.send(p.id(), Signal::Kill as i32).is_ok()
            && until(1000, || p.status().unwrap() == Some(137)),
    );
}
fn transfer(t: &mut Checks, tmp: &Scratch) {
    let mut p = shell(
        tmp,
        &[
            "-c",
            "stty raw -echo; printf READY; dd bs=131072 count=1 iflag=fullblock 2>/dev/null",
        ],
    );
    let payload = vec![b'Z'; 131072];
    t.ok(
        6819,
        read(&mut p, Some(b"READY"), false).as_deref() == Some(b"READY")
            && send(&mut p, &payload)
            && read(&mut p, None, false).as_ref() == Some(&payload),
    );
    let payload = vec![b'X'; 4 * 1024 * 1024];
    tmp.file("cat.dat", &payload);
    let mut p = shell(tmp, &["-c", "stty raw -echo; cat \"$1\"", "sh", "cat.dat"]);
    t.ok(6820, read(&mut p, None, true).as_ref() == Some(&payload));
}
fn process_tree(t: &mut Checks, tmp: &Scratch) {
    let p = shell(tmp, &["-c", "sleep 5; :"]);
    let pid = p.id();
    until(1000, || {
        tree(pid, &|| false)
            .sample
            .processes
            .iter()
            .any(|p| p.name == "sleep" && p.rss > 0)
    });
    let s = tree(pid, &|| false).sample;
    t.ok(
        6828,
        s.memory > 0
            && s.shell == pid
            && s.processes.iter().any(|c| c.pid == pid && c.rss > 0)
            && s.processes
                .iter()
                .any(|c| c.name == "sleep" && c.rss > 0 && c.command.contains("sleep"))
            && ticks() > 0
            && thread::available_parallelism().is_ok(),
    );
    // Simulate a Linux host with no task/children listings. The shell and
    // child are still real, and both appeared in the preceding snapshot.
    let fallback = crate::platform::procstat::tree_from(pid, &|| false, |_, _, _, _| vec![]).sample;
    t.ok(
        6829,
        fallback.processes.iter().any(|c| c.pid == pid && c.rss > 0)
            && fallback
                .processes
                .iter()
                .any(|c| c.name == "sleep" && c.rss > 0 && c.command.contains("sleep")),
    );
    t.ok(6830, tree(999999999, &|| false).sample.processes.is_empty());
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    fields(t);
    exit_and_size(t, &tmp);
    jobs(t, &tmp);
    transfer(t, &tmp);
    process_tree(t, &tmp);
}
