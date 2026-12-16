//! Command boundaries, history and resource accounting. This module has
//! no clock or process access. One PTY read can contain many complete
//! commands, all of which must survive even if there is no process sample.
use super::{Block, Signal};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::Path,
    sync::Arc,
};

const HISTORY: usize = 200;
const SPARK: usize = 120;
const PROGRAMS: usize = 512;
const TRACKED: usize = 256;
const RANKED: usize = 32;

/// The peak processes are retained with a finished run. The independent
/// aggregation table is transient, so small compilers in a build can
/// contribute to program totals even when they fall out of this ranking.
#[derive(Debug)]
pub struct ProcessPeak {
    pub pid: u32,
    pub start: u64,
    pub name: String,
    pub peak: u64,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Clock {
    /// Monotonic milliseconds since this shell was started.
    pub ms: u64,
    /// Seconds since the Unix epoch. Used for display only.
    pub unix: u64,
}

#[derive(Default)]
pub(crate) struct Process {
    pub pid: u32,
    pub parent: u32,
    pub group: u32,
    /// Boot-clock ticks distinguish two processes that reuse a pid.
    pub start: u64,
    pub name: String,
    pub command: String,
    pub depth: u8,
    pub state: char,
    pub threads: u32,
    pub rss: u64,
    pub hwm: u64,
    pub read: Option<u64>,
    pub written: Option<u64>,
    pub age_ms: u64,
    pub cpu_ms: u64,
    pub cpu: f64,
}

#[derive(Default)]
pub(crate) struct Sample {
    pub shell: u32,
    pub memory: u64,
    pub processes: Vec<Process>,
}

impl Sample {
    /// Order the already scoped snapshot for display. A missing parent or
    /// cycle in a racing snapshot must not hide a process or loop forever.
    pub(super) fn tree(&self) -> Vec<(&Process, u8)> {
        let mut children = BTreeMap::<u32, Vec<&Process>>::new();
        let mut all = BTreeMap::new();
        for p in &self.processes {
            if p.pid != self.shell {
                all.insert(p.pid, p);
            }
        }
        for &p in all.values() {
            children.entry(p.parent).or_default().push(p);
        }
        let mut pending: Vec<_> = all
            .values()
            .rev()
            .filter(|p| !all.contains_key(&p.parent))
            .map(|&p| (p, if p.parent == 0 { p.depth.max(1) } else { 1 }))
            .collect();
        let mut out = Vec::with_capacity(all.len());
        while let Some((_, &p)) = all.first_key_value() {
            if pending.is_empty() {
                pending.push((p, 1));
            }
            while let Some((item, depth)) = pending.pop() {
                if all.remove(&item.pid).is_none() {
                    continue;
                }
                out.push((item, depth));
                if let Some(kids) = children.remove(&item.pid) {
                    pending.extend(kids.into_iter().rev().map(|k| (k, depth.saturating_add(1))));
                }
            }
        }
        out
    }
}

#[derive(Default)]
pub(super) struct Program {
    pub runs: usize,
    pub failed: usize,
    pub wall: u64,
    pub measured: usize,
    pub peak: u64,
    pub peaks: u64,
    pub cpu_ms: u64,
    last: u64,
}

#[derive(Default)]
struct Usage {
    first: u64,
    last: u64,
    peak: u64,
    cpu_ms: u64,
}

/// A single command. The output line is absolute, so it can be checked
/// against the live scrollback before a jump. Never persist this history.
#[derive(Default)]
pub struct Run {
    pub id: u64,
    pub group: u32,
    pub name: String,
    /// Wall time with the same backdating as the monotonic start.
    pub start_ms: u64,
    pub processes: Vec<ProcessPeak>,
    pub ms: u64,
    pub exit: Option<i32>,
    pub line: Option<usize>,
    pub trusted: bool,
    pub cwd: Arc<str>,
    pub samples: usize,
    pub peak: u64,
    pub avg: u64,
    pub cpu_ms: u64,
    pub peak_cpu: f64,
    pub rss: u64,
    pub cpu: f64,
    pub(super) ram_trace: VecDeque<u64>,
    pub(super) cpu_trace: VecDeque<u64>,
    pub(super) measured: bool,
    started: u64,
    first: u64,
    last: u64,
    integral: u128,
    interrupted: Option<(u64, i32)>,
}

#[derive(Default)]
pub struct Stats {
    pub job: Option<Run>,
    pub history: VecDeque<Run>,
    pub finished: u64,
    pub(super) programs: BTreeMap<String, Program>,
    pub(crate) sample: Sample,
    pub(crate) marks: bool,
    serial: u64,
    clock: Clock,
    sampled: Option<u64>,
    cwd: Option<Arc<str>>,
    tracked: HashMap<(u32, u64), (String, Usage)>,
}

impl Run {
    fn rank(&mut self, proc: &Process, high: u64) {
        let rows = &mut self.processes;
        if rows.len() == RANKED && rows[RANKED - 1].peak >= high {
            return;
        }
        let candidate = if let Some(index) = rows
            .iter()
            .position(|v| (v.pid, v.start) == (proc.pid, proc.start))
        {
            if rows[index].peak >= high {
                return;
            }
            let mut existing = rows.remove(index);
            existing.peak = high;
            existing.name.clone_from(&proc.name);
            existing
        } else {
            if rows.len() == RANKED {
                rows.pop();
            }
            ProcessPeak {
                pid: proc.pid,
                start: proc.start,
                name: proc.name.clone(),
                peak: high,
            }
        };
        let index = rows.partition_point(|v| v.peak >= high);
        rows.insert(index, candidate);
    }
    pub fn duration(&self) -> String {
        duration(self.ms)
    }
    pub fn memory(&self) -> String {
        bytes(self.peak)
    }
    pub fn clock(&self) -> String {
        clock(self.start_ms / 1000, 0)
    }
    pub fn signal(&mut self, s: Signal) {
        let code = match s {
            Signal::Interrupt => 130,
            Signal::Terminate => 143,
            Signal::Kill => 137,
            Signal::Pause | Signal::Resume => return,
        };
        self.interrupted = Some((self.ms, code));
    }
    pub fn spark(&self, width: usize) -> String {
        spark(width, &self.ram_trace)
    }
    fn average(&mut self, now: u64) {
        let elapsed = now.saturating_sub(self.first);
        self.avg = if elapsed == 0 {
            self.rss
        } else {
            let interval = now.saturating_sub(self.last) as u128 * self.rss as u128;
            (self
                .integral
                .saturating_add(interval)
                .saturating_add(elapsed as u128 / 2)
                / elapsed as u128) as u64
        };
    }
}

impl Stats {
    /// Scrollback lines, foreground processes and authenticated shell
    /// boundaries belong exclusively to the previous PTY.
    pub(super) fn restart(&mut self) -> Self {
        let mut history = std::mem::take(&mut self.history);
        for run in &mut history {
            run.line = None;
        }
        Self {
            history,
            programs: std::mem::take(&mut self.programs),
            finished: self.finished,
            serial: self.serial,
            ..Self::default()
        }
    }

    pub fn runs(&self) -> impl Iterator<Item = &Run> {
        self.job.iter().chain(&self.history)
    }
    pub(crate) fn current(&self) -> Option<u64> {
        self.job.as_ref().map(|r| r.id)
    }
    pub fn tick(&mut self, now: Clock) {
        self.clock = now;
        if let Some(job) = &mut self.job {
            job.ms = now.ms.saturating_sub(job.started);
        }
    }
    fn begin(&mut self, now: Clock, cwd: &Path, group: u32, block: Option<&Block>) {
        self.serial += 1;
        let dir = cwd.to_string_lossy();
        if self.cwd.as_deref() != Some(&*dir) {
            self.cwd = Some(Arc::from(dir.chars().take(4096).collect::<String>()));
        }
        self.job = Some(Run {
            id: self.serial,
            group,
            started: now.ms,
            start_ms: now.unix.saturating_mul(1000),
            name: block.map_or_else(String::new, |b| b.command.trim().to_owned()),
            line: block.and_then(|b| b.output),
            trusted: block.is_some_and(|b| b.trusted),
            cwd: self.cwd.clone().unwrap_or_default(),
            ..Run::default()
        });
    }
    /// E is metadata for the next C mark and cannot start a run alone.
    pub(super) fn mark(&mut self, now: Clock, cwd: &Path, kind: char, block: Option<&Block>) {
        if !matches!(kind, 'A' | 'B' | 'C' | 'D') {
            return;
        }
        self.tick(now);
        self.marks = true;
        let exit = if kind == 'D' {
            block.and_then(|b| b.exit)
        } else {
            None
        };
        self.finish(exit);
        if kind == 'C' {
            self.begin(now, cwd, 0, block)
        }
    }
    /// Shell marks own the boundaries when present. For an unintegrated
    /// shell, a foreground group change is the best available estimate.
    pub(crate) fn foreground(&mut self, now: Clock, cwd: &Path, group: Option<u32>) {
        self.tick(now);
        if self.marks {
            if let Some(job) = self.job.as_mut() {
                job.group = group.unwrap_or_default()
            }
        } else if group != self.job.as_ref().map(|r| r.group) {
            self.finish(None);
            if let Some(pid) = group {
                self.begin(now, cwd, pid, None)
            }
        }
    }
    pub(crate) fn end(&mut self, exit: Option<i32>) {
        self.finish(exit);
        self.sample = Sample::default();
        self.sampled = None;
        self.tracked = Default::default();
    }
    fn finish(&mut self, exit: Option<i32>) {
        self.finish_with_limit(exit, HISTORY);
    }
    fn finish_with_limit(&mut self, exit: Option<i32>, limit: usize) {
        let Some(mut run) = self.job.take() else {
            return;
        };
        let end = self.clock.ms.max(run.last);
        run.ms = end.saturating_sub(run.started);
        run.average(end);
        run.exit = exit.or_else(|| {
            run.interrupted
                .filter(|(ms, _)| run.ms.saturating_sub(*ms) < 1000)
                .map(|(_, n)| n)
        });
        self.summarise(&run, end);
        self.finished += 1;
        self.history.truncate(limit.saturating_sub(1));
        if limit > 0 {
            self.history.push_front(run);
        }
    }
    fn summarise(&mut self, run: &Run, end: u64) {
        // Multiple processes of the same program count once per command.
        let mut totals = BTreeMap::<String, Usage>::new();
        for (_, (name, mut usage)) in self.tracked.drain() {
            if usage.last == run.last {
                usage.last = end;
            }
            let t = totals.entry(name).or_insert_with(|| Usage {
                first: usage.first,
                ..Usage::default()
            });
            t.first = t.first.min(usage.first);
            t.last = t.last.max(usage.last);
            t.peak = t.peak.max(usage.peak);
            t.cpu_ms = t.cpu_ms.saturating_add(usage.cpu_ms);
        }
        let measured = !totals.is_empty();
        if !measured && let Some(name) = program(&run.name) {
            totals.insert(
                name,
                Usage {
                    first: run.started,
                    last: end,
                    ..Usage::default()
                },
            );
        }
        for (name, usage) in totals {
            let p = self.programs.entry(name).or_default();
            p.runs += 1;
            p.failed += usize::from(run.exit.is_some_and(|n| n != 0));
            p.wall = p
                .wall
                .saturating_add(usage.last.saturating_sub(usage.first));
            p.measured += usize::from(measured);
            p.peak = p.peak.max(usage.peak);
            p.peaks = p.peaks.saturating_add(usage.peak);
            p.cpu_ms = p.cpu_ms.saturating_add(usage.cpu_ms);
            p.last = run.id;
        }
        if self.programs.len() > PROGRAMS {
            let mut keys: Vec<_> = self
                .programs
                .iter()
                .map(|(k, p)| (p.last, k.clone()))
                .collect();
            keys.sort_unstable();
            for (_, key) in keys.into_iter().take(self.programs.len() - PROGRAMS) {
                self.programs.remove(&key);
            }
        }
    }
}
fn program(name: &str) -> Option<String> {
    let word = name.split_whitespace().find(|s| {
        !s.split_once('=').is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
        })
    })?;
    let base = word.rsplit('/').next()?;
    (!base.is_empty()).then(|| base.chars().take(32).collect())
}

impl Stats {
    /// A final sample may arrive after another command has started. Only
    /// account processes from that foreground group alive at the boundary.
    /// Never overwrite the current tree, its deltas or the new command.
    pub(crate) fn closing_sample(&mut self, id: u64, group: u32, ms: u64, sample: &Sample) -> bool {
        let Some(run) = self.history.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        let end = run.started.saturating_add(run.ms);
        let mut changed = false;
        for p in &sample.processes {
            if p.pid != sample.shell
                && p.group == group
                && ms.saturating_sub(p.age_ms) <= end
                && ms.saturating_sub(p.age_ms) >= run.started.saturating_sub(20)
            {
                let high = p.hwm.max(p.rss);
                run.rank(p, high);
                changed |= high > run.peak;
                run.peak = run.peak.max(high);
                run.measured = true;
            }
        }
        changed
    }
    /// Fold exactly one sample. The driver verifies its tab and run ids.
    /// CPU is calculated from deltas, never a process's lifetime average.
    pub(crate) fn observe(&mut self, ms: u64, mut snapshot: Sample) {
        if self.sampled.is_some_and(|t| t > ms) || self.job.as_ref().is_some_and(|r| r.started > ms)
        {
            return;
        }
        let before: HashMap<_, _> = self
            .sample
            .processes
            .iter()
            .map(|p| ((p.pid, p.start), (p.cpu_ms, p.cpu)))
            .collect();
        let previous = self.sampled.replace(ms);
        let elapsed = ms.saturating_sub(previous.unwrap_or(ms));
        // A process can already have been running for most of one poll
        // interval when its group first comes to the foreground. Respect
        // the previous observation, including a background job resumed
        // after a long pause. Never move an explicit shell boundary.
        if let Some(r) = &mut self.job
            && r.samples == 0
            && r.line.is_none()
            && let Some(p) = snapshot
                .processes
                .iter()
                .find(|p| p.pid == r.group && p.group == r.group)
        {
            let earliest = previous.unwrap_or_else(|| ms.saturating_sub(2000));
            let estimate = ms.saturating_sub(p.age_ms).max(earliest);
            r.start_ms = r
                .start_ms
                .saturating_sub(r.started.saturating_sub(estimate));
            r.started = r.started.min(estimate);
            r.ms = self.clock.ms.max(ms).saturating_sub(r.started);
        }
        let mut cpu_ms = 0u64;
        let mut rss = 0u64;
        for proc in &mut snapshot.processes {
            let id = (proc.pid, proc.start);
            let prior = before.get(&id);
            let delta = prior.map_or_else(
                || {
                    if previous.is_some() && proc.age_ms <= elapsed + 20 {
                        proc.cpu_ms
                    } else {
                        0
                    }
                },
                |(cpu, _)| proc.cpu_ms.saturating_sub(*cpu),
            );
            proc.cpu = if elapsed >= 20 {
                delta as f64 * 100. / elapsed as f64
            } else {
                prior.map_or(0., |v| v.1)
            };
            let Some(run) = self.job.as_mut() else {
                continue;
            };
            if proc.pid == snapshot.shell {
                continue;
            }
            let born = proc.age_ms <= ms.saturating_sub(run.started) + 500;
            let usage = if run.samples == 0 {
                if prior.is_none() && born {
                    proc.cpu_ms
                } else {
                    0
                }
            } else {
                delta
            };
            let high = if born {
                proc.hwm.max(proc.rss)
            } else {
                proc.rss
            };
            run.peak = run.peak.max(high);
            run.measured = true;
            run.rank(proc, high);
            rss = rss.saturating_add(proc.rss);
            cpu_ms = cpu_ms.saturating_add(usage);
            if proc.pid == run.group
                && proc.group == run.group
                && (run.name.is_empty() || run.line.is_none() && run.ms < 500)
            {
                run.name = if proc.command.is_empty() {
                    proc.name.clone()
                } else {
                    proc.command.clone()
                };
            }
            if self.tracked.len() < TRACKED || self.tracked.contains_key(&id) {
                let (name, entry) = self.tracked.entry(id).or_insert_with(|| {
                    (
                        proc.name.clone(),
                        Usage {
                            first: ms.saturating_sub(proc.age_ms).max(run.started),
                            ..Usage::default()
                        },
                    )
                });
                if *name != proc.name {
                    name.clone_from(&proc.name);
                }
                entry.last = ms;
                entry.peak = entry.peak.max(high);
                entry.cpu_ms = entry.cpu_ms.saturating_add(usage);
            }
        }
        if let Some(run) = &mut self.job {
            let dt = if run.samples == 0 {
                run.first = ms;
                ms.saturating_sub(run.started)
            } else {
                let dt = ms.saturating_sub(run.last);
                run.integral = run.integral.saturating_add(run.rss as u128 * dt as u128);
                dt
            };
            run.last = ms;
            run.samples += 1;
            run.rss = rss;
            run.peak = run.peak.max(rss);
            run.cpu_ms = run.cpu_ms.saturating_add(cpu_ms);
            run.cpu = if dt >= 20 {
                cpu_ms as f64 * 100. / dt as f64
            } else {
                0.
            };
            if dt >= 80 {
                run.peak_cpu = run.peak_cpu.max(run.cpu)
            }
            run.average(ms);
            for (trace, v) in [
                (&mut run.ram_trace, rss),
                (&mut run.cpu_trace, run.cpu.round() as u64),
            ] {
                if trace.len() == SPARK {
                    trace.pop_front();
                }
                trace.push_back(v);
            }
        }
        self.sample = snapshot;
    }
}

pub(super) fn spark(width: usize, values: &VecDeque<u64>) -> String {
    let height = values.iter().copied().max().unwrap_or(0).max(1);
    let n = values.len();
    let width = width.min(n);
    (0..width)
        .map(|i| {
            let group = i * n / width..(i + 1) * n / width;
            let v = values.range(group).copied().max().unwrap_or(0);
            let level = (v as u128 * 7).div_ceil(height as u128) as usize;
            ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][level]
        })
        .collect()
}
pub(super) fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut scale = 1024u128;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        let tenths = (n as u128 * 10 + scale / 2) / scale;
        let whole = (n as u128 + scale / 2) / scale;
        if tenths < 100 {
            return format!("{}.{} {unit}", tenths / 10, tenths % 10);
        }
        if whole < 1000 {
            return format!("{whole} {unit}");
        }
        scale *= 1024;
    }
    unreachable!()
}
pub(super) fn duration(ms: u64) -> String {
    duration_seconds(ms as f64 / 1000.)
}
pub(super) fn duration_seconds(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "?".to_owned();
    }
    let ms = (seconds.max(0.) * 1000.).round_ties_even() as u64;
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let tenths = (ms as f64 / 100.).round_ties_even() as u64;
    let seconds = (ms as f64 / 1000.).round_ties_even() as u64;
    if tenths < 600 {
        format!("{}.{} s", tenths / 10, tenths % 10)
    } else if seconds < 3600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else if seconds < 86400 {
        format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60)
    } else {
        format!("{}d {:02}h", seconds / 86400, seconds / 3600 % 24)
    }
}
pub(super) fn clock(unix: u64, offset: i32) -> String {
    let s = ((unix % 86400) as i64 + offset as i64).rem_euclid(86400);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stamp(ms: u64) -> Clock {
        Clock {
            ms,
            unix: ms / 1000,
        }
    }
    fn child(pid: u32, start: u64, rss: u64, cpu_ms: u64) -> Process {
        Process {
            pid,
            group: 20,
            start,
            rss,
            cpu_ms,
            threads: 1,
            age_ms: 100,
            name: "make".into(),
            command: "make -j".into(),
            ..Default::default()
        }
    }
    fn snap(mut children: Vec<Process>) -> Sample {
        children.insert(
            0,
            Process {
                pid: 1,
                rss: 10000,
                cpu_ms: 900,
                name: "sh".into(),
                ..Default::default()
            },
        );
        Sample {
            shell: 1,
            processes: children,
            memory: 100000,
        }
    }
    fn mark(st: &mut Stats, ms: u64) {
        let block = Block {
            output: Some(3),
            command: "make".into(),
            trusted: true,
            ..Block::default()
        };
        st.mark(stamp(ms), Path::new("/dir"), 'C', Some(&block));
    }
    #[test]
    fn intervals_weight_memory_cpu_and_program_totals_on_the_terminal_clock() {
        let mut st = Stats::default();
        mark(&mut st, 100);
        let mut first = child(20, 0, 60, 25);
        first.hwm = 421;
        st.observe(200, snap(vec![first, child(21, 0, 40, 15)]));
        let r = st.job.as_ref().unwrap();
        assert_eq!((r.rss, r.peak, r.avg, r.cpu_ms), (100, 421, 100, 40));
        assert_eq!(r.cpu, 40.);
        st.observe(
            400,
            snap(vec![child(20, 0, 200, 165), child(21, 0, 100, 75)]),
        );
        let r = st.job.as_ref().unwrap();
        assert_eq!(r.peak_cpu, 100.);
        assert_eq!(r.cpu_ms, 240);
        st.foreground(stamp(500), Path::new("/other"), None);
        assert!(st.job.is_some(), "only a shell mark can end this run");
        st.tick(stamp(1000));
        st.end(Some(2));
        let r = &st.history[0];
        assert_eq!((r.avg, r.ms, r.samples, r.peak), (250, 900, 2, 421));
        assert_eq!(&*r.cwd, "/dir");
        assert!(st.sample.processes.is_empty());
        let p = &st.programs["make"];
        assert_eq!(
            (p.runs, p.failed, p.cpu_ms, p.peak, p.wall),
            (1, 1, 240, 421, 900)
        );
        assert_eq!(st.programs.len(), 1);
    }

    #[test]
    fn stale_and_reused_process_ids_never_supply_lifetime_counters() {
        let mut st = Stats::default();
        st.observe(1000, snap(vec![child(20, 1, 40, 2000)]));
        st.foreground(stamp(1100), Path::new("/tmp"), Some(20));
        st.observe(1099, snap(vec![child(20, 2, 300, 4000)]));
        assert_eq!(st.job.as_ref().unwrap().samples, 0);
        st.observe(1150, snap(vec![child(20, 2, 50, 20)]));
        let r = st.job.as_ref().unwrap();
        assert_eq!((r.started, r.samples, r.peak, r.cpu_ms), (1050, 1, 50, 20));
        assert_eq!(r.name, "make -j");
        st.observe(1600, snap(vec![child(20, 2, 30, 30)]));
        st.observe(1500, snap(vec![child(20, 2, 9999, 2000)]));
        let mut existing = child(20, 3, 10, 65000);
        existing.age_ms = 66000;
        existing.hwm = 99999;
        st.observe(1700, snap(vec![existing]));
        let r = st.job.as_ref().unwrap();
        assert_eq!((r.samples, r.cpu_ms, r.peak), (3, 30, 50));
        st.foreground(stamp(2000), Path::new("/tmp"), None);
        assert_eq!(st.history[0].ms, 950);
    }

    #[test]
    fn command_summaries_and_sparkline_history_are_bounded() {
        let mut st = Stats::default();
        mark(&mut st, 0);
        for i in 1..=500 {
            st.observe(i * 100, snap(vec![child(20, i, 100 * i, i * 50)]))
        }
        let r = st.job.as_ref().unwrap();
        assert_eq!(st.tracked.len(), TRACKED);
        assert_eq!((r.cpu_trace.len(), r.ram_trace.len()), (SPARK, SPARK));
        assert_eq!(r.spark(8).chars().count(), 8);
        assert_eq!(spark(3, &VecDeque::from([0, 0, 2, 1, 0, 4])), "▁▅█");
        for w in 0..120 {
            assert!(crate::width::cells(&r.live_info(w)) <= w)
        }
        st.tick(stamp(51000));
        st.end(Some(0));
        for i in 0..600 {
            let b = Block {
                output: Some(i),
                command: format!("X=1 /a/job{i} --help"),
                ..Default::default()
            };
            st.mark(stamp(52000 + i as u64), Path::new("/tmp"), 'C', Some(&b));
        }
        st.end(Some(0));
        assert_eq!((st.history.len(), st.programs.len()), (HISTORY, PROGRAMS));
        assert!(st.programs.contains_key("job599") && !st.programs.contains_key("job0"));
        assert_eq!(st.finished, 601);
    }
    #[test]
    fn a_signal_is_not_an_exit_status_if_the_job_keeps_running() {
        let mut st = Stats::default();
        for (i, delay) in [100, 5000].into_iter().enumerate() {
            let base = 10000 * i as u64;
            st.foreground(stamp(base), Path::new("/"), Some(20));
            st.job.as_mut().unwrap().signal(Signal::Interrupt);
            st.foreground(stamp(base + delay), Path::new("/"), None);
        }
        assert_eq!(st.history[1].exit, Some(130));
        assert_eq!(st.history[0].exit, None);
    }
}

#[cfg(test)]
#[path = "../../tests/original/stats.rs"]
pub(crate) mod original_stats;
