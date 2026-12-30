//! PTY supervision on the editor thread. Drain a bounded amount per tab and
//! poll masters alongside stdin. A child blocked on output cannot stop input.
use crate::{
    editor::Editor,
    jobs::Worker,
    platform::{control::Server, procstat, pty::Pty},
    terminal::{Clock, Request, Signal, Tab},
    vt::Event,
};
use std::{
    collections::{BTreeMap, VecDeque},
    env, io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_QUEUE: usize = 32 * 1024 * 1024 + 65536;
const BATCH: usize = 128 * 1024;
const SYNC: Duration = Duration::from_millis(150);
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    tab: u64,
    shell: u32,
    run: Option<u64>,
    finished: u64,
    closing: Option<(u64, u32)>,
}
struct Reading {
    target: Target,
    ms: u64,
    data: procstat::Snapshot,
}
fn sample_gap(t: &Tab, report: bool, ramp: &mut usize) -> Option<u64> {
    if t.stats.job.is_some() {
        let delay = [50, 100, 200, 400]
            .get(*ramp)
            .copied()
            .unwrap_or(if report { 500 } else { 1000 });
        *ramp = (*ramp + 1).min(4);
        Some(delay)
    } else if report || !t.stats.marks || t.stats.sample.processes.len() > 1 {
        Some(1000)
    } else {
        None
    }
}
// An unmarked idle shell still needs a foreground-group check each
// second. Walking its entire process tree can wait for the idle refresh.
fn tree_gap(t: &Tab, report: bool, ramp: &mut usize) -> Option<u64> {
    if !report && t.stats.job.is_none() && !t.stats.marks && t.stats.sample.processes.len() <= 1 {
        Some(10_000)
    } else {
        sample_gap(t, report, ramp)
    }
}
/// Report a command that ran for the configured time. True if it did.
fn command_notice(t: &mut Tab, finished: u64, notify: usize, message: &mut String) -> bool {
    if finished < t.stats.finished
        && notify > 0
        && !t.paused
        && let Some(r) = t
            .stats
            .history
            .iter()
            .take((t.stats.finished - finished) as usize)
            .find(|r| r.ms >= (notify as u64).saturating_mul(1000))
    {
        *message = r.notification();
        t.attention = true;
        return true;
    }
    false
}
fn notification(
    t: &mut Tab,
    focused: bool,
    status: &mut String,
    ms: u64,
    title: &str,
    body: &str,
) -> Option<String> {
    if t.last_notice
        .is_some_and(|prev| ms.saturating_sub(prev) < 1000)
    {
        return None;
    }
    let safe = |s: &str| {
        let s: String = s
            .chars()
            .filter(|&c| {
                !c.is_control()
                    && !crate::width::invisible(c)
                    && !matches!(c, '\u{2066}'..='\u{2069}')
            })
            .collect();
        s.trim().to_owned()
    };
    let (title, body) = (safe(title), safe(body));
    let text = match (title.is_empty(), body.is_empty()) {
        (true, true) => return None,
        (true, false) => body,
        (false, true) => title,
        _ => format!("{title}: {body}"),
    };
    let message: String = text.chars().take(200).collect();
    t.last_notice = Some(ms);
    t.attention = !focused;
    if !focused {
        status.clone_from(&message);
    }
    Some(message)
}

fn redraw(
    t: &mut Tab,
    since: &mut Option<Instant>,
    changed: bool,
    clock: impl FnOnce() -> Instant,
) -> bool {
    let held = t.vt.modes.sync;
    if held {
        let now = clock();
        if now.duration_since(*since.get_or_insert(now)) < SYNC {
            return false;
        }
        t.vt.modes.sync = false;
    }
    *since = None;
    changed || held
}

fn private_note(home: Option<&Path>, why: &str) -> String {
    use crate::width::{cells, suffix, take_cells};
    let mut msg = String::new();
    for word in why.split_whitespace() {
        let short = home
            .and_then(|h| h.to_str())
            .filter(|h| !h.is_empty())
            .and_then(|h| word.strip_prefix(h))
            .filter(|s| s.is_empty() || s.starts_with('/'))
            .map(|tail| format!("~{tail}"));
        let part = short.as_deref().unwrap_or(word);
        if !msg.is_empty() {
            msg.push(' ');
        }
        if cells(part) > 32 {
            msg.push_str(take_cells(part, 12));
            msg.push('…');
            msg.push_str(suffix(part, 19));
        } else {
            msg.push_str(part);
        }
    }
    msg.push_str(" — no shell integration or control socket");
    msg
}
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
#[derive(Default)]
pub(super) struct Shells {
    live: BTreeMap<u64, Live>,
    server: Option<Server>,
    sampler: Worker<Reading>,
    hover: Worker<(std::sync::Arc<crate::terminal::Hover>, bool)>,
    waiting: VecDeque<(Target, Instant)>,
    report: Option<(u64, Instant)>,
}
type Size = (usize, usize, Option<(usize, usize)>);
/// Keep write boundaries across short writes and EAGAIN. Coalesce the
/// tail under a flood of tiny inputs so bookkeeping stays bounded.
#[derive(Default, Clone)]
struct WriteQueue {
    bytes: VecDeque<u8>,
    lengths: VecDeque<usize>,
}
impl WriteQueue {
    fn len(&self) -> usize {
        self.bytes.len()
    }
    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    fn extend(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.bytes.extend(bytes);
        if self.lengths.len() < 4096 {
            self.lengths.push_back(bytes.len());
        } else if let Some(tail) = self.lengths.back_mut() {
            *tail += bytes.len();
        }
    }
    fn consume(&mut self, n: usize) {
        self.bytes.drain(..n);
        if let Some(len) = self.lengths.front_mut() {
            *len -= n;
            if *len == 0 {
                self.lengths.pop_front();
            }
        }
        if self.is_empty() && self.bytes.capacity() > 65536 {
            self.clear();
        }
    }
    fn clear(&mut self) {
        *self = Self::default();
    }
}
struct Live {
    pty: Pty,
    pending: WriteQueue,
    next_group: u64,
    final_run: Option<(u64, u32)>,
    /// Worth a desktop notification if the window is in the background.
    notice: Option<String>,
    size: Size,
    sync: Option<Instant>,
    started: Instant,
    due: Option<Instant>,
    ramp: usize,
    directory: Option<(String, PathBuf)>,
}

fn size(t: &Tab) -> Size {
    (t.vt.rows(), t.vt.cols(), t.vt.cell_size)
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
        Ok(Self::new(pty, (h, w, cell), Instant::now()))
    }
    fn new(pty: Pty, size: Size, started: Instant) -> Self {
        Self {
            pty,
            pending: WriteQueue::default(),
            next_group: 0,
            final_run: None,
            notice: None,
            size,
            sync: None,
            started,
            due: Some(started),
            ramp: 0,
            directory: None,
        }
    }
    fn enqueue(&mut self, bytes: &[u8]) -> bool {
        self.enqueue_up_to(bytes, MAX_QUEUE)
    }
    fn enqueue_up_to(&mut self, bytes: &[u8], limit: usize) -> bool {
        if self.pending.len() + bytes.len() > limit {
            return false;
        }
        self.pending.extend(bytes);
        true
    }
    fn front(pending: &WriteQueue, max: usize) -> &[u8] {
        let bytes = pending.bytes.as_slices().0;
        let n = pending.lengths.front().copied().unwrap_or_default();
        &bytes[..max.min(bytes.len()).min(n)]
    }
    fn write(&mut self) -> io::Result<()> {
        let mut left = BATCH;
        while left > 0 && !self.pending.is_empty() {
            let slice = Self::front(&self.pending, left);
            match self.pty.write(slice) {
                Ok(0) => break,
                Ok(n) => {
                    self.pending.consume(n);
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
            let now = self.clock();
            let events = t.feed_at(&data[..n], now);
            rerun_result(t, finished, status);
            for event in events {
                match event {
                    Event::Reply(bytes) => {
                        self.enqueue(&bytes);
                    }
                    Event::Notify(title, body) => {
                        if let Some(text) = notification(t, visible, status, now.ms, &title, &body)
                        {
                            self.notice = Some(text)
                        }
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
        Ok(redraw(t, &mut self.sync, read > 0, Instant::now))
    }
    fn clock(&self) -> Clock {
        Clock {
            ms: self.started.elapsed().as_millis() as u64,
            unix: unix_now(),
        }
    }
    fn target(&self, t: &Tab) -> Target {
        Target {
            tab: t.id,
            shell: self.pty.id(),
            run: t.stats.current(),
            finished: t.stats.finished,
            closing: None,
        }
    }
    fn advance(
        &mut self,
        t: &mut Tab,
        before: Target,
        notify: usize,
        message: &mut String,
    ) -> bool {
        let now = self.clock();
        if let Some(exit) = t.exit {
            t.stats.tick(now);
            t.stats.end(Some(exit));
        } else if now.ms >= self.next_group || t.stats.job.is_some() || self.target(t) != before {
            t.stats.foreground(now, &t.cwd, self.pty.job());
            self.next_group = now
                .ms
                .saturating_add(sample_gap(t, false, &mut 0).unwrap_or(1000));
        } else {
            t.stats.tick(now);
        }
        self.reschedule(t, before, notify, message, Instant::now)
    }
    fn reschedule(
        &mut self,
        t: &mut Tab,
        before: Target,
        notify: usize,
        message: &mut String,
        now: impl FnOnce() -> Instant,
    ) -> bool {
        if before == self.target(t) {
            return false;
        }
        if t.stats.finished > before.finished
            && let Some(id) = before.run
            && let Some(run) = t.stats.history.iter().find(|r| r.id == id)
        {
            self.final_run = Some((
                id,
                if run.group == 0 {
                    before.shell
                } else {
                    run.group
                },
            ));
        }
        if command_notice(t, before.finished, notify, message) {
            self.notice = Some(message.clone())
        }
        self.due = Some(now());
        self.ramp = 0;
        true
    }
    fn request(
        &mut self,
        t: &Tab,
        can_sample: bool,
        report: bool,
        now: impl FnOnce() -> Instant,
    ) -> Option<(Target, Instant)> {
        if t.exit.is_some() || (!can_sample && self.final_run.is_none()) {
            return None;
        }
        let due = self.due?;
        let at = now();
        if at < due {
            return None;
        }
        let mut target = self.target(t);
        target.closing = self.final_run.take();
        if target.closing.is_none() || can_sample && target.run.is_none() {
            let interval = tree_gap(t, report, &mut self.ramp);
            self.due = interval.map(|n| at + Duration::from_millis(n));
        }
        Some((target, self.started))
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
            Request::Report => {
                self.report = None;
                self.refresh_report(e);
            }
            Request::Spawn(id) => {
                let Some(t) = e.terminal.by_id(id) else {
                    return;
                };
                if self.server.is_none() {
                    match Server::open(super::store::cache_dir()) {
                        Ok(server) => self.server = Some(server),
                        Err(err) => e.status = private_note(e.home.as_deref(), &err.to_string()),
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
            Request::Hover(link) => {
                self.hover.start(move |cancel, tx| {
                    if cancel.stopped() {
                        return;
                    }
                    let found = super::expand(&link.file).is_file();
                    if !cancel.stopped() {
                        let _ = tx.send((link, found));
                    }
                });
            }
            Request::CheckClose(id) => {
                let busy = self
                    .live
                    .get(&id)
                    .is_some_and(|l| l.pty.job().is_some() || !l.pending.is_empty());
                for effect in e.terminal_close_checked(id, busy) {
                    if let crate::editor::Effect::Terminal(Request::Close(tab)) = effect {
                        self.live.remove(&tab);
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
            Request::Signal(id, s) | Request::SignalRun(id, _, s) => {
                let Some(l) = self.live.get_mut(&id) else {
                    return;
                };
                let Some(t) = e.terminal.by_id(id) else {
                    return;
                };
                let expected = if let Request::SignalRun(_, run, _) = r {
                    let Some(job) = t.stats.job.as_ref().filter(|j| j.id == run) else {
                        e.status = "That command has already ended".into();
                        return;
                    };
                    Some(if job.group == 0 {
                        l.pty.id()
                    } else {
                        job.group
                    })
                } else {
                    None
                };
                match l.pty.signal(s, expected) {
                    Err(err) => e.status = format!("Signal failed: {err}"),
                    Ok(()) => {
                        t.paused = s == Signal::Pause || t.paused && s != Signal::Resume;
                        if let Some(r) = t.stats.job.as_mut() {
                            r.signal(s)
                        }
                        l.due = Some(Instant::now());
                        if s == Signal::Resume && l.pty.job().is_none() {
                            e.status = "Resumed in the background".into()
                        }
                    }
                }
            }
        }
    }
    /// A single worker owns all process reads. PTY input, resize and
    /// signal handling keep running even if a large tree takes a while.
    pub fn wait(&self) -> i32 {
        if self.sampler.running() {
            return 10;
        }
        let now = Instant::now();
        self.live
            .values()
            .filter_map(|l| l.due)
            .min()
            .map_or(100, |d| {
                d.saturating_duration_since(now).as_millis().clamp(1, 100) as i32
            })
    }
    fn start_sampler(&mut self, requests: Vec<(Target, Instant)>) {
        if self.sampler.running() {
            // A closing mark can arrive while the previous sample is
            // still in flight. Queue it behind that batch, never replace it.
            for request in requests {
                if self.waiting.len() == 200 {
                    self.waiting.pop_front();
                }
                self.waiting.push_back(request);
            }
        } else if !requests.is_empty() {
            self.sampler.start(move |stop, out| {
                for (target, started) in requests {
                    if stop.stopped() {
                        break;
                    }
                    let ms = started.elapsed().as_millis() as u64;
                    let data = procstat::tree(target.shell, &|| stop.stopped());
                    if stop.stopped() || out.send(Reading { target, ms, data }).is_err() {
                        break;
                    }
                }
            })
        }
    }
    fn take_reading(&mut self) -> Option<Reading> {
        let next = self.sampler.receive();
        if !self.sampler.running() && !self.waiting.is_empty() {
            let batch = self
                .waiting
                .drain(..)
                .filter(|(s, _)| self.live.get(&s.tab).is_some_and(|l| l.pty.id() == s.shell))
                .collect();
            self.start_sampler(batch);
        }
        next
    }
    fn readings(&mut self, e: &mut Editor) -> bool {
        let mut changed = false;
        while let Some(reading) = self.take_reading() {
            changed |= self.land(e, reading);
        }
        changed && e.terminal.visible
    }
    fn land(&self, e: &mut Editor, Reading { target, ms, data }: Reading) -> bool {
        let mut changed = false;
        if let Some(l) = self.live.get(&target.tab)
            && let Some(t) = e.terminal.by_id(target.tab)
            && l.pty.id() == target.shell
            && t.exit.is_none()
        {
            if let Some((id, group)) = target.closing {
                return t.stats.closing_sample(id, group, ms, &data.sample);
            }
            if l.target(t) != target {
                return false;
            }
            if target.run.is_none()
                && let Some(cwd) = data.cwd
                && cwd != t.cwd
            {
                t.cwd = cwd;
                changed = true;
            }
            t.stats.observe(ms, data.sample);
            changed |= target.run.is_some();
        }
        changed
    }
    pub fn pending(&self) -> bool {
        self.server.as_ref().is_some_and(Server::pending)
    }
    fn refresh_report(&mut self, e: &mut Editor) -> bool {
        if !e.doc().is_activity() {
            self.report = None;
            return false;
        }
        let id = e.doc().id;
        let busy = e.terminal.tabs.iter().any(|t| t.stats.job.is_some());
        let interval = Duration::from_millis(if busy { 500 } else { 1000 });
        let fresh = self.report.is_none_or(|(last, _)| last != id);
        if !fresh
            && self
                .report
                .is_some_and(|(_, shown)| shown.elapsed() < interval)
        {
            return false;
        }
        if fresh {
            for live in self.live.values_mut() {
                live.due = Some(Instant::now());
            }
        }
        let unix = unix_now();
        let [year, _, _, h, m] = crate::platform::local_parts(unix);
        let zone = if year == 0 {
            0
        } else {
            (60 * h + m) * 60 - (unix % 86400) as i32 / 60 * 60
        };
        e.refresh_activity(unix, zone, fresh);
        self.report = Some((id, Instant::now()));
        true
    }
    pub fn pump(&mut self, e: &mut Editor) -> bool {
        let mut repaint = false;
        if let Some((link, found)) = self.hover.receive() {
            repaint |= e.terminal_link_resolved(&link, found);
        }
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
                    e.explorer.focused = false;
                    e.panel.visible = false;
                }
                repaint = true
            }
            let busy = e.picture_busy || e.saving.is_some() || e.loading.is_some();
            repaint |= server.dispatch(busy, |req| super::control::open(e, req));
        }
        if self.live.is_empty() {
            self.waiting.clear();
            if self.sampler.running() {
                self.sampler.cancel();
            }
            return self.refresh_report(e) || repaint;
        }
        repaint |= self.readings(e);
        let mut requests = Vec::new();
        let can_sample = !self.sampler.running();
        let report = e.doc().is_activity();
        let colors = crate::render::terminal_colors(e);
        let p = &mut e.terminal;
        let active = p.tab().map(|t| t.id);
        let status = &mut e.status;
        let mut directories = vec![];
        let mut notices = vec![];
        self.live.retain(|&id, l| {
            let shown = p.visible && Some(id) == active;
            // A panel behind another window is out of sight as well.
            let focused = shown && p.focused && e.focused;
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
            let before = l.target(t);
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
            let sampled = l.advance(
                t,
                before,
                if focused {
                    0
                } else {
                    e.config.terminal_notify_after
                },
                &mut message,
            );
            if let Some(request) = l.request(t, can_sample, report, Instant::now) {
                requests.push(request);
            }
            notices.extend(l.notice.take());
            if !message.is_empty() {
                *status = message;
                repaint = true
            }
            repaint |= shown && (changed || sampled && !t.vt.modes.sync);
            t.exit.is_none()
        });
        self.start_sampler(requests);
        for text in notices {
            e.notify(text)
        }
        for (id, host, path) in directories {
            e.shell_directory(id, host, path, crate::platform::hostname());
            repaint = true
        }
        self.refresh_report(e) || repaint
    }
}

#[cfg(test)]
#[path = "../../tests/original/terminal_io.rs"]
pub(crate) mod original_terminal_io;

fn rerun_result(t: &mut Tab, finished: u64, status: &mut String) {
    if finished != t.blocks.finished
        && t.blocks.rerunning
        && let Some(b) = t.blocks.completed()
    {
        *status = format!(
            "{} {} {}",
            b.badge(),
            b.command,
            match b.exit {
                Some(0) => "passed".to_owned(),
                Some(n) => format!("failed, exit {n}"),
                None => "failed".to_owned(),
            }
        );
        t.blocks.rerunning = false;
    }
}
