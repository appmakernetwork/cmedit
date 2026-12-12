//! Simultaneously feed stdin and drain both output streams. The owner runs
//! this on a single-flight worker. It always reaps the exact child it started.
use super::clipboard::nonblocking;
use crate::jobs::Cancellation;
use std::{
    io::{self, Read, Write},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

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
    if stop.stopped() {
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
