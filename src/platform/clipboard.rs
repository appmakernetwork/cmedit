//! Clipboard helpers own no terminal descriptors and never use a shell.
//! Transfer bounded UTF-8 data over non-blocking pipes, with a deadline even
//! when a desktop helper (or its selection-serving child) stops responding.
use crate::input::CLIPBOARD_LIMIT as LIMIT;
use std::{
    env,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn cm_nonblocking(fd: i32) -> i32;
}
pub(super) fn nonblocking(file: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: the borrowed descriptor stays open for the whole call.
    if unsafe { cm_nonblocking(file.as_raw_fd()) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
fn done(deadline: Instant) -> io::Result<()> {
    if Instant::now() >= deadline {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Clipboard timed out",
        ))
    } else {
        Ok(())
    }
}
fn transfer(child: &mut Child, input: Option<&[u8]>, deadline: Instant) -> io::Result<String> {
    let mut data = Vec::new();
    let pause = || std::thread::sleep(Duration::from_millis(1));
    if let Some(s) = input {
        let mut pipe = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("No input pipe"))?;
        nonblocking(&pipe)?;
        let mut rest = s;
        while !rest.is_empty() {
            done(deadline)?;
            match pipe.write(rest) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => pause(),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
            }
        }
    } else {
        let mut pipe = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("No output pipe"))?;
        nonblocking(&pipe)?;
        let mut buf = [0; 16384];
        loop {
            done(deadline)?;
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if data.len() + n <= LIMIT => {
                    data.try_reserve(n)
                        .map_err(|_| io::ErrorKind::OutOfMemory)?;
                    data.extend_from_slice(&buf[..n]);
                }
                Ok(_) => return Err(io::Error::other("Clipboard exceeds 32 MiB")),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => pause(),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => (),
                Err(e) => return Err(e),
            }
        }
    }
    loop {
        done(deadline)?;
        if let Some(status) = child.try_wait()? {
            if !status.success() || data.contains(&0) {
                return Err(io::Error::other("Clipboard helper failed"));
            }
            return String::from_utf8(data).map_err(|_| io::Error::other("Clipboard is not UTF-8"));
        }
        pause()
    }
}
pub(super) fn run(input: Option<&str>) -> Option<String> {
    if input.is_some_and(|s| s.len() > LIMIT) {
        return None;
    }
    let mut candidates: Vec<(&str, &[&str])> = vec![];
    let copy = input.is_some();
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(if copy {
            ("wl-copy", &[])
        } else {
            ("wl-paste", &["--no-newline"])
        });
    }
    if env::var_os("DISPLAY").is_some() {
        candidates.push((
            "xclip",
            if copy {
                &["-selection", "clipboard", "-i"]
            } else {
                &["-selection", "clipboard", "-o"]
            },
        ));
        candidates.push((
            "xsel",
            if copy {
                &["--clipboard", "--input"]
            } else {
                &["--clipboard", "--output"]
            },
        ));
    }
    if cfg!(target_os = "macos") {
        candidates.push((if copy { "pbcopy" } else { "pbpaste" }, &[]));
    }
    run_helpers(
        input.map(str::as_bytes),
        candidates,
        Duration::from_millis(500),
    )
}
pub(super) fn copy_png(bytes: &[u8]) -> bool {
    let mut candidates: Vec<(&str, &[&str])> = vec![];
    if env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(("wl-copy", &["--type", "image/png"]))
    }
    if env::var_os("DISPLAY").is_some() {
        candidates.push((
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-i"],
        ))
    }
    run_helpers(Some(bytes), candidates, Duration::from_secs(5)).is_some()
}
fn run_helpers(
    input: Option<&[u8]>,
    candidates: Vec<(&str, &[&str])>,
    timeout: Duration,
) -> Option<String> {
    let copy = input.is_some();
    let deadline = Instant::now() + timeout;
    for (name, args) in candidates {
        let Some(exe) = env::split_paths(&env::var_os("PATH")?)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
        else {
            continue;
        };
        let Ok(mut child) = Command::new(exe)
            .args(args)
            .stderr(Stdio::null())
            .stdin(if copy { Stdio::piped() } else { Stdio::null() })
            .stdout(if copy { Stdio::null() } else { Stdio::piped() })
            .spawn()
        else {
            continue;
        };
        match transfer(&mut child, input, deadline) {
            Ok(s) => return Some(s),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    None
}
