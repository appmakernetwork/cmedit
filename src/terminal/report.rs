//! Project bounded terminal statistics into a read-only Markdown document.
//! Line targets are generated alongside the text. Never parse a command
//! from the visible, shortened string when the user invokes an action.
use super::{
    Panel, Run, Stats,
    stats::{bytes, clock, duration, spark},
};
use crate::width::{cells, suffix, take_cells};
use std::{fmt::Write, path::Path};

const WIDTH: usize = 100;
const RECENT: usize = 40;
const DASH: &str = "–";
pub const TITLE: &str = "Terminal Activity";
pub(crate) const URI: &str = "cmedit://Terminal Activity.md";

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    pub terminal: u64,
    pub run: u64,
    offset: usize,
}
impl Line {
    #[cfg(test)]
    pub(crate) fn run_header(self) -> bool {
        self.run != 0 && self.offset == 0
    }
    /// A running command may move to Recent or appear again in Heaviest.
    /// Match the same terminal and row of the same block when possible.
    pub fn relocate(self, old: usize, lines: &[Self]) -> usize {
        if self.run == 0 {
            return old;
        }
        lines
            .iter()
            .enumerate()
            .filter(|(_, l)| (l.terminal, l.run) == (self.terminal, self.run))
            .min_by_key(|(i, l)| (l.offset != self.offset, l.offset, old.abs_diff(*i)))
            .map_or(old, |(i, _)| i)
    }
}

#[derive(Default)]
pub struct Report {
    pub text: String,
    pub lines: Vec<Line>,
    target: Line,
}
struct Term<'a> {
    id: u64,
    name: String,
    shell: &'a str,
    cwd: &'a Path,
    alive: bool,
    stats: &'a Stats,
}

impl Panel {
    fn terms(&self) -> impl Iterator<Item = Term<'_>> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(i, t)| Term {
                id: t.id,
                name: format!("Terminal {}", i + 1),
                cwd: &t.cwd,
                shell: &t.shell,
                alive: t.exit.is_none(),
                stats: &t.stats,
            })
            .chain(self.closed.iter().map(|t| Term {
                id: t.id,
                name: format!("Terminal {} (closed)", t.number),
                cwd: &t.cwd,
                shell: &t.shell,
                alive: false,
                stats: &t.stats,
            }))
    }
    pub fn report_run(&self, line: Line) -> Option<&Run> {
        let stats = self
            .tabs
            .iter()
            .find(|t| t.id == line.terminal)
            .map(|t| &t.stats)
            .or_else(|| {
                self.closed
                    .iter()
                    .find(|t| t.id == line.terminal)
                    .map(|t| &t.stats)
            })?;
        stats.runs().find(|r| r.id == line.run)
    }
    pub fn report(&self, unix: u64, zone: i32) -> Report {
        let mut out = Report::default();
        let count = self.tabs.len() + self.closed.len();
        let running = self.tabs.iter().filter(|t| t.stats.job.is_some()).count();
        let ram = self
            .tabs
            .iter()
            .map(|t| t.stats.sample.memory)
            .max()
            .unwrap_or(0);
        let resident = self
            .tabs
            .iter()
            .flat_map(|t| &t.stats.sample.processes)
            .fold(0u64, |sum, p| sum.saturating_add(p.rss));
        out.push(format!("# {TITLE}"));
        out.push("");
        let status = if running > 0 {
            format!("**{running} running**")
        } else {
            "idle".into()
        };
        let proportion = if ram > 0 {
            format!(
                " ({}% of {})",
                pct1(resident as f64 / ram as f64 * 100.),
                bytes(ram)
            )
        } else {
            String::new()
        };
        out.push(format!(
            "**{}** · {status} · **{}** resident{proportion} · updated {}{}",
            plural(count, "terminal"),
            bytes(resident),
            clock(unix, zone),
            if zone == 0 { " UTC" } else { "" }
        ));
        out.push("");
        if count == 0 {
            out.push("No terminal is open — open one with File > Open Terminal Panel.");
            out.push("");
        }
        for t in self.terms() {
            out.section(&t, zone);
        }
        out.target = Line::default();
        out.push("---");
        out.push("`Enter` jump to output · `r` rerun · `c` copy command · `k` interrupt (`K` kill) · `e` export CSV");
        out
    }

    /// Export the entire retained history, oldest first within each
    /// terminal. The table parser receives ordinary LF records.
    pub fn activity_csv(&self) -> (String, usize) {
        activity_rows(self.terms().map(|t| (t.name, t.stats)))
    }
}

pub(super) fn activity_rows<'a>(
    terms: impl Iterator<Item = (String, &'a Stats)>,
) -> (String, usize) {
    let mut out = String::from(
        "terminal,id,start,command,cwd,duration_s,exit,peak_rss_bytes,avg_rss_bytes,cpu_s,samples\n",
    );
    let mut rows = 0;
    for (name, stats) in terms {
        let name = crate::csv::quote(&name, ',');
        for r in stats.history.iter().rev() {
            let _ = write!(out, "{},{},{},", name, r.id, iso(r.start_ms / 1000));
            for field in [&*r.name, &*r.cwd] {
                let quoted = crate::csv::quote(field, ',');
                if (field.starts_with(' ') || field.ends_with(' ')) && !quoted.starts_with('"') {
                    out.push('"');
                    out.push_str(field);
                    out.push('"');
                } else {
                    out.push_str(&quoted);
                }
                out.push(',');
            }
            let _ = writeln!(
                out,
                "{}.{:03},{},{},{},{:.2},{}",
                r.ms / 1000,
                r.ms % 1000,
                r.exit.map(|n| n.to_string()).unwrap_or_default(),
                r.peak,
                r.avg,
                r.cpu_ms as f64 / 1000.,
                r.samples
            );
            rows += 1;
        }
    }
    (out, rows)
}

fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() {
                ' '
            } else if c == '`' {
                '\''
            } else {
                c
            }
        })
        .collect()
}
fn limited(s: &str, w: usize) -> String {
    if cells(s) <= w {
        s.to_owned()
    } else if w <= 1 {
        take_cells(s, w).to_owned()
    } else {
        format!("{}…", take_cells(s, w - 1))
    }
}
fn col(s: &str, w: usize) -> String {
    let s = limited(s, w);
    format!("{s}{}", " ".repeat(w.saturating_sub(cells(&s))))
}
fn right(s: &str, w: usize) -> String {
    let s = limited(s, w);
    format!("{}{s}", " ".repeat(w.saturating_sub(cells(&s))))
}
fn plural(n: usize, name: &str) -> String {
    format!("{n} {name}{}", if n == 1 { "" } else { "s" })
}
fn code(s: &str, w: usize) -> String {
    let cmd = if s.trim().is_empty() {
        "(unknown)".into()
    } else {
        clean(s)
    };
    format!("`{}`", limited(&cmd, w.saturating_sub(2).max(1)))
}
fn pct1(n: f64) -> String {
    if n >= 999.95 {
        format!("{n:.0}")
    } else {
        format!("{n:.1}")
    }
}
fn status(exit: Option<i32>) -> (&'static str, String) {
    match exit {
        None => ("·", "?".into()),
        Some(0) => ("✓", "0".into()),
        Some(n) => (
            "⚡",
            match n {
                129 => "HUP",
                130 => "INT",
                131 => "QUIT",
                134 => "ABRT",
                137 => "KILL",
                139 => "SEGV",
                141 => "PIPE",
                143 => "TERM",
                _ => return ("✗", n.to_string()),
            }
            .into(),
        ),
    }
}
fn lead(glyph: &str, id: u64, width: usize) -> String {
    format!("{} {}", col(glyph, 2), col(&format!("#{id}"), width))
}
fn iso(unix: u64) -> String {
    let (year, m, d) = crate::calendar::civil_day((unix / 86400) as i64);
    format!("{year:04}-{m:02}-{d:02}T{}Z", clock(unix, 0))
}
/// Only column-zero command headings are actionable. A bare number
/// in program output cannot create a trusted command or a terminal id.
fn heading_id(s: &str) -> Option<u64> {
    let rest = if s.starts_with('#') {
        s
    } else {
        let (mark, rest) = s.split_once(' ')?;
        if !matches!(mark, "✓" | "✗" | "⚡" | "●" | "|" | "–" | "?") {
            return None;
        }
        rest.trim_start_matches(' ')
    };
    let number = rest.strip_prefix('#')?.split_whitespace().next()?;
    if !rest.as_bytes().get(1)?.is_ascii_digit() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}
impl Report {
    pub(super) fn push(&mut self, s: impl AsRef<str>) {
        let mut line = self.target;
        if line.run == 0
            && let Some(run) = heading_id(s.as_ref())
        {
            line.run = run;
        }
        self.lines.push(line);
        if self.target.run != 0 {
            self.target.offset += 1;
        }
        let s = s.as_ref();
        if cells(s) <= WIDTH {
            self.text.push_str(s);
        } else {
            self.text.push_str(&limited(s, WIDTH));
        }
        self.text.push('\n');
    }
    fn track(&mut self, id: u64) {
        self.target.run = id;
        self.target.offset = 0;
    }
    fn section(&mut self, t: &Term<'_>, zone: i32) {
        self.target = Line {
            terminal: t.id,
            ..Line::default()
        };
        let s = t.stats;
        let shell = t.shell.rsplit('/').next().unwrap_or("");
        let mut heading = format!("## {}", limited(&clean(&t.name), 40));
        if !shell.is_empty() {
            let _ = write!(heading, " · {}", limited(&clean(shell), 16));
        }
        let tail = if t.alive { "" } else { " · exited" };
        let cwd = clean(&t.cwd.to_string_lossy());
        if !cwd.is_empty() {
            let width = WIDTH.saturating_sub(cells(&heading) + cells(tail) + 3);
            let path = if cells(&cwd) > width {
                format!("…{}", suffix(&cwd, width.saturating_sub(1)))
            } else {
                cwd
            };
            let _ = write!(heading, " · {path}");
        }
        heading.push_str(tail);
        self.push(heading);
        self.push("");
        let mut info = String::new();
        if let Some(shell) = s.sample.processes.iter().find(|p| p.pid == s.sample.shell) {
            let _ = write!(
                info,
                "shell pid {} · {} · up {} · ",
                shell.pid,
                bytes(shell.rss),
                duration(shell.age_ms)
            );
        }
        self.push(format!(
            "{info}{} finished",
            plural(s.finished as usize, "command")
        ));
        self.push("");
        let mut procs = s.sample.tree().into_iter();
        let idw = s
            .runs()
            .next()
            .map_or(4, |r| 4.max(r.id.to_string().len() + 1));
        let live = procs.len();
        if s.history.is_empty() && s.job.is_none() && live == 0 {
            self.push(if t.alive {
                "No commands yet — run something in the terminal (View > Terminal)."
            } else {
                "The shell has exited and no command ran."
            });
            self.push("");
            return;
        }
        self.push("### Running now");
        self.push("");
        if let Some(run) = s.job.as_ref() {
            self.running(run, idw, zone);
            if live != 0 {
                self.push("");
            }
        } else if !t.alive {
            self.push("The shell has exited.");
        } else if live == 0 {
            self.push("Idle — the shell is at its prompt.");
        } else {
            self.push("Idle — the shell is at its prompt. Still running in the background:");
            self.push("");
        }
        if live > 0 {
            let row = |values: [&str; 10]| {
                let [pid, prog, state, cpu, rss, peak, age, thr, read, write] = values;
                [
                    right(pid, 7),
                    col(prog, 22),
                    col(state, 1),
                    right(cpu, 6),
                    right(rss, 7),
                    right(peak, 7),
                    right(age, 7),
                    right(thr, 4),
                    right(read, 7),
                    right(write, 7),
                ]
                .join("  ")
            };
            self.push(format!(
                "> {}",
                row([
                    "pid", "program", "s", "cpu%", "rss", "peak", "age", "thr", "read", "write"
                ])
            ));
            let io = |n: Option<u64>| n.map_or_else(|| DASH.into(), bytes);
            for (p, depth) in procs.by_ref().take(24) {
                let indent = "  ".repeat(usize::from(depth.saturating_sub(1).min(6)));
                let name = format!("{indent}{}", clean(&p.name));
                let peak = if p.hwm > 0 { bytes(p.hwm) } else { DASH.into() };
                self.push(format!(
                    "  {}",
                    row([
                        &p.pid.to_string(),
                        &name,
                        &p.state.to_string(),
                        &pct1(p.cpu),
                        &bytes(p.rss),
                        &peak,
                        &duration(p.age_ms),
                        &p.threads.to_string(),
                        &io(p.read),
                        &io(p.written)
                    ])
                ));
            }
            if live > 24 {
                self.push(format!(
                    "  {}  and {} more process{}",
                    right("…", 7),
                    live - 24,
                    if live == 25 { "" } else { "es" }
                ));
            }
        }
        self.push("");
        self.track(0);
        self.recent(s, idw, zone);
        self.heaviest(s, idw);
        self.programs(s);
    }

    fn running(&mut self, r: &Run, idw: usize, zone: i32) {
        self.track(r.id);
        let prefix = lead("●", r.id, idw);
        self.push(format!(
            "{prefix}  {}",
            code(&r.name, WIDTH - cells(&prefix) - 2)
        ));
        self.push("");
        let note = if r.line.is_none() {
            " · no shell integration, times are estimates"
        } else if !r.trusted && !r.name.is_empty() {
            " · command line unverified"
        } else {
            ""
        };
        let readout = |label: &str, value: String| {
            format!("   {}{}", col(label, 9), col(&format!("**{value}**"), 13))
        };
        let num = |s: String| if r.measured { s } else { DASH.to_owned() };
        self.push(format!(
            "{}since {} · {}{note}",
            readout("elapsed", r.duration()),
            clock(r.start_ms / 1000, zone),
            plural(r.samples, "sample")
        ));
        self.push(format!(
            "{}now · {} peak · {} average   `{}`",
            readout("memory", num(bytes(r.rss))),
            right(&num(bytes(r.peak)), 7),
            right(&num(bytes(r.avg)), 7),
            r.spark(28)
        ));
        self.push(format!(
            "{}now · {} peak · {} CPU time  `{}`",
            readout("cpu", num(format!("{:.0}%", r.cpu))),
            right(&num(format!("{:.0}%", r.peak_cpu)), 7),
            right(&num(duration(r.cpu_ms)), 7),
            spark(28, &r.cpu_trace)
        ));
    }
    fn recent(&mut self, s: &Stats, idw: usize, zone: i32) {
        if s.history.is_empty() {
            return;
        }
        self.push("### Recent commands");
        self.push("");
        let row = |fields: [&str; 8]| {
            let [started, time, exit, peak, avg, cpu, eff, memory] = fields;
            [
                col(started, 8),
                right(time, 7),
                col(exit, 4),
                right(peak, 7),
                right(avg, 7),
                right(cpu, 7),
                right(eff, 5),
                col(memory, 6),
            ]
            .join("  ")
        };
        let labels = row([
            "started", "time", "exit", "peak", "average", "cpu", "eff", "memory",
        ]);
        self.push(format!(">  {}  {labels}  command", col("#", idw)));
        let w = WIDTH.saturating_sub(3 + idw + cells(&labels) + 4);
        for r in s.history.iter().take(RECENT) {
            let (icon, exit) = status(r.exit);
            let num = |v: String| if r.measured { v } else { DASH.into() };
            let efficiency = if r.measured && r.ms >= 50 {
                format!("{:.0}%", 100. * r.cpu_ms as f64 / r.ms as f64)
            } else {
                DASH.into()
            };
            let values = row([
                &clock(r.start_ms / 1000, zone),
                &r.duration(),
                &exit,
                &num(bytes(r.peak)),
                &num(bytes(r.avg)),
                &num(duration(r.cpu_ms)),
                &efficiency,
                &r.spark(6),
            ]);
            self.track(r.id);
            self.push(format!(
                "{}  {values}  {}",
                lead(icon, r.id, idw),
                code(&r.name, w)
            ));
        }
        self.track(0);
        let older = s.history.len().saturating_sub(RECENT);
        if older > 0 {
            self.push("");
            self.push(format!(
                "{} {} in the CSV export (`e`).",
                plural(older, "older command"),
                if older == 1 { "is" } else { "are" }
            ));
        }
        if s.history.iter().take(RECENT).any(|r| r.line.is_none()) {
            self.push("");
            self.push("*No shell integration for some commands: their command lines and times are estimates, exit status unknown.*");
        }
        self.push("");
    }
    fn heaviest(&mut self, s: &Stats, idw: usize) {
        if s.history.len() < 2 {
            return;
        }
        self.push("### Heaviest");
        self.push("");
        let mut show = |label: &str, key: fn(&Run) -> u64, fmt: fn(u64) -> String| {
            if let Some(r) = s.history.iter().max_by_key(|r| (key(r), r.id))
                && (key(r) > 0 || label == "longest")
            {
                let value = format!("**{}**", fmt(key(r)));
                let prefix = format!(
                    "{}  {}  {}  ",
                    lead(status(r.exit).0, r.id, idw),
                    col(label, 12),
                    col(&value, 13)
                );
                self.track(r.id);
                self.push(format!("{prefix}{}", code(&r.name, WIDTH - cells(&prefix))));
            }
        };
        show("most memory", |r| r.peak, bytes);
        show("longest", |r| r.ms, duration);
        show("most CPU", |r| r.cpu_ms, duration);
        self.track(0);
        self.push("");
    }
    fn programs(&mut self, s: &Stats) {
        if s.programs.is_empty() {
            return;
        }
        self.push("### Programs");
        self.push("");
        let row = |fields: [&str; 8]| {
            let [name, runs, failed, total, avg, mx, av, cpu] = fields;
            [
                col(name, 18),
                right(runs, 5),
                right(failed, 6),
                right(total, 10),
                right(avg, 8),
                right(mx, 8),
                right(av, 8),
                right(cpu, 8),
            ]
            .join("  ")
        };
        self.push(format!(
            ">  {}",
            row([
                "program",
                "runs",
                "failed",
                "total time",
                "avg time",
                "max peak",
                "avg peak",
                "cpu time"
            ])
        ));
        let mut list: Vec<_> = s.programs.iter().collect();
        list.sort_by_key(|(_, p)| std::cmp::Reverse((p.peak, p.wall)));
        for (name, p) in list.iter().take(12) {
            let num = |v: String| if p.measured > 0 { v } else { DASH.into() };
            let values = row([
                &clean(name),
                &p.runs.to_string(),
                &p.failed.to_string(),
                &duration(p.wall),
                &duration(p.wall / p.runs as u64),
                &num(bytes(p.peak)),
                &num(bytes(p.peaks / p.measured.max(1) as u64)),
                &num(duration(p.cpu_ms)),
            ]);
            self.push(format!("   {values}"));
        }
        if list.len() > 12 {
            self.push(format!(
                "   … and {}",
                plural(list.len() - 12, "more program")
            ));
        }
        self.push("");
    }
}
impl Run {
    pub(crate) fn notification(&self) -> String {
        let label = if self.name.is_empty() {
            "command".into()
        } else {
            clean(take_cells(&self.name, 60))
        };
        let how_long = self.duration();
        match self.exit {
            Some(0) => format!("✓ {label} finished in {how_long}"),
            Some(n) => format!("✗ {label} failed (exit {n}) after {how_long}"),
            None => format!("✓ {label} ended after {how_long}"),
        }
    }
    /// Show complete measurements, dropping the sparkline, CPU and RSS
    /// in that order as the header narrows. Keep the time as long as possible.
    pub fn live_info(&self, width: usize) -> String {
        let cmd = if self.name.is_empty() {
            "command".into()
        } else {
            clean(&self.name)
        };
        let elapsed = self.duration();
        if self.samples > 0 {
            let cpu = format!("{:.0}%", self.cpu);
            let ram = bytes(self.rss);
            for (min, tail) in [
                (8, format!("{elapsed} · {cpu} · {ram} {}", self.spark(8))),
                (8, format!("{elapsed} · {cpu} · {ram}")),
                (6, format!("{elapsed} · {ram}")),
            ] {
                let room = width.saturating_sub(cells(&tail) + 5);
                if room >= min {
                    return format!("● {} · {tail}", limited(&cmd, room));
                }
            }
        }
        let room = width.saturating_sub(cells(&elapsed) + 5);
        if room >= 4 {
            format!("● {} · {elapsed}", limited(&cmd, room))
        } else if width >= cells(&elapsed) + 2 {
            format!("● {elapsed}")
        } else {
            take_cells(&elapsed, width).into()
        }
    }
}
