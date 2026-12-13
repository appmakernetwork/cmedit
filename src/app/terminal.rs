//! PTY supervision on the editor thread. Drain a bounded amount per tab and
//! poll masters alongside stdin. A child blocked on output cannot stop input.
use crate::{
    editor::Editor,
    platform::{control::Server, pty::Pty},
    terminal::{Request, Run, Signal, Tab},
    vt::Event,
};
use std::{
    collections::{BTreeMap, VecDeque},
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_QUEUE: usize = 32 * 1024 * 1024 + 65536;
const BATCH: usize = 128 * 1024;
const SYNC: Duration = Duration::from_millis(150);
const SAMPLE: Duration = Duration::from_millis(200);
#[derive(Default)]
pub(super) struct Shells {
    live: BTreeMap<u64, Live>,
    server: Option<Server>,
}
type Size = (usize, usize, Option<(usize, usize)>);
struct Live {
    pty: Pty,
    pending: VecDeque<u8>,
    size: Size,
    sync: Option<Instant>,
    started: Instant,
    sampled: Option<Instant>,
    directory: Option<(String, PathBuf)>,
}

fn size(t: &Tab) -> Size {
    (t.vt.rows(), t.vt.cols(), t.vt.cell_size)
}
fn command(pid: u32) -> String {
    let mut bytes = [0u8; 1024];
    if let Ok(n) =
        fs::File::open(format!("/proc/{pid}/cmdline")).and_then(|mut f| f.read(&mut bytes))
    {
        let mut args = String::from_utf8_lossy(&bytes[..n])
            .trim_end_matches('\0')
            .replace('\0', " ");
        args.retain(|c| !c.is_control());
        if !args.is_empty() {
            return args;
        }
    }
    format!("process {pid}")
}
fn memory(pid: u32) -> u64 {
    let mut bytes = [0; 8192];
    if let Ok(n) =
        fs::File::open(format!("/proc/{pid}/status")).and_then(|mut f| f.read(&mut bytes))
    {
        for line in String::from_utf8_lossy(&bytes[..n]).lines() {
            if let Some(s) = line.strip_prefix("VmHWM:") {
                return s
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_default();
            }
        }
    }
    0
}
impl Live {
    fn spawn(
        t: &mut Tab,
        cfg: &crate::config::Config,
        server: Option<&Server>,
    ) -> io::Result<Self> {
        let program = &cfg.terminal_shell;
        let program = if program.is_empty() {
            env::var_os("SHELL")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| "/bin/sh".into())
        } else {
            PathBuf::from(program)
        };

        let mut cmd = Command::new(&program);
        cmd.current_dir(&t.cwd)
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor");
        for name in [
            "COLUMNS",
            "LINES",
            "CMEDIT_SOCKET",
            "CMEDIT_NONCE",
            "CMEDIT_TERM",
            "CMEDIT_ORIG_ZDOTDIR",
            "CMEDIT_FISH_XDG_UNSET",
            "CMEDIT_SHELL_LOGIN",
            "WINDOWID",
            "TERM_PROGRAM",
            "TERM_PROGRAM_VERSION",
            "KITTY_WINDOW_ID",
            "KITTY_PID",
        ] {
            cmd.env_remove(name);
        }
        if let Some(server) = server {
            server.configure(&mut cmd);
            if cfg.terminal_integration
                && let Some(nonce) = server.integration(&mut cmd, &program)
            {
                t.blocks.authenticate(nonce);
                t.vt.resize(t.vt.rows(), t.vt.cols().saturating_sub(1));
            }
        }
        cmd.arg("-i");
        let (h, w, cell) = size(t);
        let pty = Pty::spawn(cmd, h, w, cell)?;
        t.shell = program
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            pty,
            pending: VecDeque::new(),
            size: (h, w, cell),
            sync: None,
            started: Instant::now(),
            sampled: None,
            directory: None,
        })
    }
    fn enqueue(&mut self, bytes: &[u8]) -> bool {
        if self.pending.len() + bytes.len() > MAX_QUEUE {
            return false;
        }
        self.pending.extend(bytes);
        true
    }
    fn write(&mut self) -> io::Result<()> {
        let mut left = BATCH;
        while left > 0 && !self.pending.is_empty() {
            let slice = self.pending.as_slices().0;
            match self.pty.write(&slice[..left.min(slice.len())]) {
                Ok(0) => break,
                Ok(n) => {
                    self.pending.drain(..n);
                    left -= n
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    self.pending.clear();
                    return Err(err);
                }
            }
        }
        if self.pending.is_empty() && self.pending.capacity() > 65536 {
            self.pending = VecDeque::new()
        }
        Ok(())
    }
    fn read(&mut self, t: &mut Tab, visible: bool, status: &mut String) -> io::Result<bool> {
        let mut data = [0; 32768];
        let mut read = 0;
        while read < BATCH {
            let n = match self.pty.read(&mut data) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            read += n;
            let finished = t.blocks.finished;
            let events = t.feed(&data[..n]);
            if finished != t.blocks.finished
                && t.blocks.rerunning
                && let Some(b) = t.blocks.completed()
            {
                *status = format!(
                    "{} {} {}",
                    b.badge(),
                    b.command,
                    if b.exit == Some(0) {
                        "passed"
                    } else {
                        "failed"
                    }
                );
                t.blocks.rerunning = false;
            }
            for event in events {
                match event {
                    Event::Reply(bytes) => {
                        self.enqueue(&bytes);
                    }
                    Event::Notify(s) => {
                        *status = s;
                        t.attention = !visible
                    }
                    Event::Bell if !visible => {
                        t.attention = true;
                        *status = format!("Terminal {} rang the bell", t.id)
                    }
                    Event::Cwd(host, path) if Path::new(&path).is_absolute() => {
                        self.directory = Some((host, path.into()))
                    }
                    _ => {}
                }
            }
        }
        if read < BATCH
            && let Some(exit) = self.pty.status()?
        {
            t.exit = Some(exit);
            t.paused = false;
            return Ok(true);
        }
        let mut changed = read > 0;
        if t.vt.modes.sync {
            if self.sync.get_or_insert_with(Instant::now).elapsed() < SYNC {
                return Ok(false);
            }
            t.vt.modes.sync = false;
            changed = true;
        }
        self.sync = None;
        Ok(changed)
    }
    fn sample(&mut self, t: &mut Tab, notify: usize, status: &mut String) -> bool {
        let group = if t.exit.is_some() {
            None
        } else {
            self.pty.job()
        };
        let now = Instant::now();
        let old = t.job.as_ref().map(|r| r.group);
        if group == old && self.sampled.is_some_and(|s| s.elapsed() < SAMPLE) {
            return false;
        }
        self.sampled = Some(now);
        let mut changed = group != old;
        if let Some(run) = t.job.as_mut() {
            // A foreground group can be visible between fork and exec. Refresh
            // its initial label once the new program has had time to start.
            if group == old && run.ms < 500 {
                run.name = command(run.group)
            }
            run.ms = now.duration_since(self.started).as_millis() as u64;
            run.peak_kib = run.peak_kib.max(memory(run.group));
            changed = true
        }
        if group != old
            && let Some(mut run) = t.job.take()
        {
            if run.result == "running" {
                run.result = "done"
            }
            if notify != 0 && run.ms >= notify as u64 * 1000 && !t.paused {
                *status = format!("{} finished after {:.0}s", run.name, run.ms as f64 / 1000.);
                t.attention = true
            }
            t.history.truncate(199);
            t.history.push_front(run);
        }
        if let Some(group) = group
            && old != Some(group)
        {
            self.started = now;
            t.serial += 1;
            t.job = Some(Run {
                id: t.serial,
                group,
                name: command(group),
                start: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
                ms: 0,
                peak_kib: memory(group),
                result: "running",
            });
        }
        if group.is_none()
            && let Ok(path) = fs::read_link(format!("/proc/{}/cwd", self.pty.id()))
            && path != t.cwd
        {
            t.cwd = path;
            changed = true;
        }
        changed
    }
}
impl Shells {
    pub fn streams(&self) -> impl Iterator<Item = (&Pty, bool)> {
        self.live.values().map(|l| (&l.pty, !l.pending.is_empty()))
    }
    pub fn busy(&self) -> bool {
        self.live.values().any(|l| l.pty.job().is_some())
    }
    pub fn apply(&mut self, e: &mut Editor, r: Request) {
        match r {
            Request::Spawn(id) => {
                let Some(t) = e.terminal.by_id(id) else {
                    return;
                };
                if self.server.is_none() {
                    match Server::open(super::store::cache_dir()) {
                        Ok(server) => self.server = Some(server),
                        Err(err) => e.status = format!("No control socket: {err}"),
                    }
                }
                match Live::spawn(t, &e.config, self.server.as_ref()) {
                    Ok(live) => {
                        self.live.insert(id, live);
                    }
                    Err(err) => {
                        t.exit = Some(127);
                        e.status = format!("Terminal failed: {err}")
                    }
                }
            }
            Request::Close(id) => {
                self.live.remove(&id);
            }
            Request::Rerun(id, bytes) => {
                if let Some(l) = self.live.get_mut(&id)
                    && (!l.pending.is_empty() || l.pty.job().is_some() || !l.enqueue(&bytes))
                {
                    e.status = "Rerun skipped: terminal is busy".into();
                    if let Some(t) = e.terminal.by_id(id) {
                        t.blocks.rerunning = false
                    }
                }
            }
            Request::Write(id, bytes) => {
                if let Some(l) = self.live.get_mut(&id)
                    && !l.enqueue(&bytes)
                {
                    e.status = "Terminal input queue full".into()
                }
            }
            Request::Signal(id, s) => {
                let Some(l) = self.live.get_mut(&id) else {
                    return;
                };
                let Some(t) = e.terminal.by_id(id) else {
                    return;
                };
                match l.pty.signal(s) {
                    Err(err) => e.status = format!("Signal failed: {err}"),
                    Ok(()) => {
                        t.paused = s == Signal::Pause || t.paused && s != Signal::Resume;
                        if let Some(r) = t.job.as_mut() {
                            r.result = match s {
                                Signal::Interrupt => "INT",
                                Signal::Terminate => "TERM",
                                Signal::Kill => "KILL",
                                Signal::Pause => "STOP",
                                Signal::Resume => "running",
                            }
                        }
                        if s == Signal::Resume && l.pty.job().is_none() {
                            e.status = "Resumed in the background".into()
                        }
                    }
                }
            }
        }
    }
    pub fn pending(&self) -> bool {
        self.server.as_ref().is_some_and(Server::pending)
    }
    pub fn pump(&mut self, e: &mut Editor) -> bool {
        let mut repaint = false;
        if e.terminal.tabs.is_empty() {
            self.server = None
        }
        if let Some(server) = self.server.as_mut() {
            if server.sweep(|id| e.docs.iter().any(|d| d.id == id)) {
                if e.terminal.visible
                    && e.dialog.is_none()
                    && e.picker.is_none()
                    && e.settings.is_none()
                {
                    e.terminal.focused = true;
                    e.terminal.activity = None;
                    e.explorer.focused = false;
                    e.panel.visible = false;
                }
                repaint = true
            }
            if !e.picture_busy
                && e.saving.is_none()
                && e.loading.is_none()
                && let Some((i, req)) = server.receive()
            {
                let result = super::control::open(e, req);
                server.respond(i, result);
                repaint = true
            }
        }
        if self.live.is_empty() {
            return repaint;
        }
        let colors = crate::render::terminal_colors(e);
        let p = &mut e.terminal;
        let active = p.tab().map(|t| t.id);
        let status = &mut e.status;
        let mut directories = vec![];
        self.live.retain(|&id, l| {
            let shown = (p.visible || p.activity.is_some()) && Some(id) == active;
            let focused = shown && p.focused;
            let Some(t) = p.by_id(id) else { return false };
            (t.vt.foreground, t.vt.background) = colors;
            let dims = size(t);
            if dims != l.size {
                if let Err(err) = l.pty.resize(dims.0, dims.1, dims.2) {
                    *status = err.to_string();
                    repaint = true
                }
                l.size = dims
            }
            if let Err(err) = l.write() {
                *status = format!("Shell input failed: {err}");
                repaint = true
            }
            let mut message = String::new();
            let changed = match l.read(t, focused, &mut message) {
                Ok(changed) => changed,
                Err(err) => {
                    t.exit = Some(1);
                    message = err.to_string();
                    true
                }
            };
            if let Some((host, path)) = l.directory.take() {
                directories.push((id, host, path))
            }
            let sampled = l.sample(
                t,
                if focused {
                    0
                } else {
                    e.config.terminal_notify_after
                },
                &mut message,
            );
            if !message.is_empty() {
                *status = message;
                repaint = true
            }
            repaint |= shown && (changed || sampled && !t.vt.modes.sync);
            t.exit.is_none()
        });
        for (id, host, path) in directories {
            e.shell_directory(id, host, path, crate::platform::hostname());
            repaint = true
        }
        repaint
    }
}
