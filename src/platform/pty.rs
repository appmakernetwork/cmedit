//! The shell's controlling terminal, job control, and descriptor lifetime.
use super::{Input, Terminal};
use crate::terminal::Signal;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Child, Command, Stdio},
};

unsafe extern "C" {
    fn cm_pty_open(slave: *mut i32) -> i32;
    fn cm_pty_session() -> i32;
    fn cm_pty_size(master: i32, rows: i32, cols: i32, cw: i32, ch: i32) -> i32;
    fn cm_pty_fg(master: i32) -> i32;
    fn cm_pty_signal(master: i32, shell: i32, group: i32, action: i32) -> i32;
    fn cm_pty_wait(masters: *const i32, writing: *const i32, n: i32, timeout: i32) -> i32;
}
pub struct Pty {
    master: File,
    child: Child,
    exited: bool,
    paused: Option<u32>,
}
fn checked(value: i32) -> io::Result<i32> {
    if value < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(value)
    }
}
fn resize(file: &File, h: usize, w: usize, cell: Option<(usize, usize)>) -> io::Result<()> {
    let (cw, ch) = cell.unwrap_or_default();
    // SAFETY: file owns an open master and all four dimensions are bounded.
    checked(unsafe {
        cm_pty_size(
            file.as_raw_fd(),
            h.clamp(1, 1000) as i32,
            w.clamp(1, 1000) as i32,
            cw.min(128) as i32,
            ch.min(256) as i32,
        )
    })?;
    Ok(())
}
impl Pty {
    pub fn spawn(
        mut cmd: Command,
        h: usize,
        w: usize,
        cell: Option<(usize, usize)>,
    ) -> io::Result<Self> {
        let mut slave = -1;
        // SAFETY: on success the shim transfers both newly opened descriptors.
        let (master, slave) = unsafe {
            let fd = checked(cm_pty_open(&mut slave))?;
            (File::from_raw_fd(fd), File::from_raw_fd(slave))
        };
        resize(&master, h, w, cell)?;
        cmd.stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // SAFETY: the child only establishes the session and resets signal
        // dispositions after Command has installed its standard streams.
        unsafe {
            cmd.pre_exec(|| {
                checked(cm_pty_session())?;
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        Ok(Self {
            master,
            child,
            exited: false,
            paused: None,
        })
    }
    pub fn resize(&self, h: usize, w: usize, cell: Option<(usize, usize)>) -> io::Result<()> {
        resize(&self.master, h, w, cell)
    }
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.master.write(bytes)
    }
    pub fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        match self.master.read(data) {
            Err(err) if err.raw_os_error() == Some(5) => Ok(0), // Linux PTY hangup (EIO)
            other => other,
        }
    }
    pub fn status(&mut self) -> io::Result<Option<i32>> {
        if let Some(status) = self.child.try_wait()? {
            self.exited = true;
            return Ok(Some(
                status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
            ));
        }
        Ok(None)
    }
    fn foreground(&self) -> Option<u32> {
        // SAFETY: a read-only ioctl on an owned master descriptor.
        let pg = unsafe { cm_pty_fg(self.master.as_raw_fd()) };
        (pg > 1).then_some(pg as u32)
    }
    pub fn job(&self) -> Option<u32> {
        self.foreground().filter(|p| *p != self.id())
    }
    fn send(&self, group: u32, sig: i32) -> io::Result<()> {
        // SAFETY: both pids originate with this PTY. The shim checks the
        // foreground group or session membership before every signal.
        checked(unsafe {
            cm_pty_signal(self.master.as_raw_fd(), self.id() as i32, group as i32, sig)
        })?;
        Ok(())
    }
    pub fn signal(&mut self, sig: Signal, expected: Option<u32>) -> io::Result<()> {
        let target = match sig {
            Signal::Resume => self.paused,
            Signal::Interrupt => self.foreground(),
            _ => self.job(),
        }
        .ok_or_else(|| io::Error::other("No running command"))?;
        // A confirmation belongs to one process group. Never resolve
        // the target again after checking it against that group.
        if expected.is_some_and(|id| id != target) {
            return Err(io::Error::other("That command has finished"));
        }
        self.send(target, sig as i32)?;
        if sig == Signal::Pause {
            self.paused = Some(target)
        }
        if sig == Signal::Resume {
            self.paused = None
        }
        Ok(())
    }
}
impl Drop for Pty {
    fn drop(&mut self) {
        if self.exited {
            return;
        }
        if let Some(id) = self.job() {
            let _ = self.send(id, 5);
            let _ = self.send(id, 2);
        }
        if let Some(id) = self.paused.take() {
            let _ = self.send(id, 2);
        }
        let _ = self.send(self.id(), 5);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn wait<'a>(
    term: &mut Terminal,
    bytes: &mut [u8],
    timeout: i32,
    ptys: impl Iterator<Item = (&'a Pty, bool)>,
) -> io::Result<Input> {
    let mut fds = [0i32; 10];
    let mut writes = [0i32; 10];
    let mut n = 0;
    for (pty, write) in ptys.take(9) {
        fds[n] = pty.master.as_raw_fd();
        writes[n] = i32::from(write);
        n += 1;
    }
    if let Some(rx) = term.raw.receiver() {
        fds[n] = rx.as_raw_fd();
        n += 1;
    }
    if n == 0 || timeout == 0 {
        return term.read(bytes, timeout);
    }
    // SAFETY: the arrays are valid for n entries throughout the call.
    match checked(unsafe { cm_pty_wait(fds.as_ptr(), writes.as_ptr(), n as i32, timeout) })? {
        1 => term.read(bytes, 0),
        2 => {
            if let Some(rx) = term.raw.receiver() {
                for _ in 0..16 {
                    if rx.recv(&mut [0]).is_err() {
                        break;
                    }
                }
            }
            Ok(Input::Child)
        }
        _ => Ok(Input::Timeout),
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/original/pty.rs"]
pub(crate) mod original_pty;
