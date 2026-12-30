//! Simultaneously feed stdin and drain both output streams. The owner runs
//! this on a single-flight worker. It always reaps the exact child it started.
use super::clipboard::nonblocking;
use crate::jobs::Cancellation;
use std::{
    io::{self, Read, Write},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn release_unused_pages() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> std::ffi::c_int;
    }
    // SAFETY: glibc's thread-safe request to return unused heap pages.
    // It accepts a byte count and never invalidates live allocations.
    unsafe { malloc_trim(0) };
}

struct Capture<R> {
    reader: R,
    data: Vec<u8>,
    eof: bool,
    limit: usize,
}
impl<R: Read> Capture<R> {
    fn read(&mut self) -> io::Result<bool> {
        if self.eof {
            return Ok(false);
        }
        let mut buf = [0u8; 32768];
        match self.reader.read(&mut buf) {
            Ok(0) => {
                self.eof = true;
                Ok(true)
            }
            Ok(n) if self.data.len() + n <= self.limit => {
                self.data.extend_from_slice(&buf[..n]);
                Ok(true)
            }
            Ok(_) => Err(io::Error::other("Command output too large")),
            Err(e) if blocked(&e) => Ok(false),
            Err(e) => Err(e),
        }
    }
}
fn blocked(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}
pub fn capture(
    cmd: &mut Command,
    input: &[u8],
    deadline: Instant,
    limit: usize,
    stop: &Cancellation,
) -> io::Result<Output> {
    run(cmd, input, deadline, limit, stop, false)
}

/// A filter shell can own a pipeline. Cancellation must stop the whole
/// group even if the shell has already exited and a child holds the pipes.
pub(crate) fn filter_output(
    cmd: &mut Command,
    input: &[u8],
    deadline: Instant,
    limit: usize,
    stop: &Cancellation,
) -> io::Result<Output> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
    run(cmd, input, deadline, limit, stop, true)
}

pub(crate) fn status_output(
    cmd: &mut Command,
    deadline: Instant,
    limit: usize,
    stop: &Cancellation,
) -> io::Result<Output> {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn cm_status_limit() -> std::os::raw::c_int;
    }
    cmd.process_group(0);
    // SAFETY: the child updates its own limits, touching no shared state
    // and using no heap allocation between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if cm_status_limit() == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
    run(cmd, &[], deadline, limit, stop, true)
}
fn run(
    cmd: &mut Command,
    input: &[u8],
    deadline: Instant,
    limit: usize,
    stop: &Cancellation,
    group: bool,
) -> io::Result<Output> {
    if stop.stopped() || Instant::now() >= deadline {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut run = || {
        let mut stdin = child.stdin.take();
        let mut stdout = Capture {
            reader: child.stdout.take().unwrap(),
            data: vec![],
            eof: false,
            limit,
        };
        let mut stderr = Capture {
            reader: child.stderr.take().unwrap(),
            data: vec![],
            eof: false,
            limit: limit.min(1024 * 1024),
        };
        nonblocking(stdin.as_ref().unwrap())?;
        nonblocking(&stdout.reader)?;
        nonblocking(&stderr.reader)?;
        let mut data = input;
        loop {
            if stop.stopped() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let mut progress = stdout.read()? | stderr.read()?;
            if data.is_empty() {
                stdin = None
            }
            if let Some(pipe) = stdin.as_mut() {
                match pipe.write(&data[..data.len().min(32768)]) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(n) => {
                        data = &data[n..];
                        progress = true
                    }
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => stdin = None,
                    Err(e) if blocked(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            if stdout.eof
                && stderr.eof
                && let Some(status) = child.try_wait()?
            {
                return Ok(Output {
                    status,
                    stdout: stdout.data,
                    stderr: stderr.data,
                });
            }
            if !progress {
                std::thread::sleep(Duration::from_millis(2))
            }
        }
    };
    let result = run();
    if result.is_err() {
        if group {
            unsafe extern "C" {
                fn cm_status_cancel(group: std::os::raw::c_int);
            }
            // SAFETY: this unreaped child still owns the private group id.
            unsafe {
                cm_status_cancel(child.id() as i32);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
pub fn shell(command: &str) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(command);
    cmd
}

pub fn executable(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}
