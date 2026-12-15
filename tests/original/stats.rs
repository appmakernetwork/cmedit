//! TermStatsSpec. Seconds and 100 Hz ticks become Rust's monotonic
//! milliseconds. RSS and high-water samples remain bytes.
use super::{Block, Clock, Process, Sample, Stats, bytes, duration, spark};
use crate::{
    original::{
        Checks,
        panel::{active, shell},
    },
    width,
};
use std::{collections::VecDeque, path::Path};
const M: u64 = 1024 * 1024;
const WALL: u64 = 1_796_461_200;
const DIR: &str = "/home/u/proj";
fn clock(ms: u64) -> Clock {
    Clock {
        ms,
        unix: WALL + ms / 1000,
    }
}
fn process(
    pid: u32,
    group: u32,
    name: &str,
    cmd: &str,
    ticks: u64,
    born: u64,
    rss: u64,
) -> Process {
    Process {
        pid,
        group,
        start: 100000 + born / 10,
        name: name.into(),
        command: cmd.into(),
        cpu_ms: ticks * 10,
        rss: rss * M,
        hwm: rss * M,
        state: 'R',
        threads: 1,
        depth: 1,
        ..Default::default()
    }
}
fn snap(s: &mut Stats, ms: u64, group: u32, kids: Vec<Process>) {
    let mut sh = process(100, 100, "bash", "bash", (ms * 2 + 500) / 1000, 0, 5);
    sh.state = 'S';
    sh.depth = 0;
    sh.hwm = 6 * M;
    let mut ps = vec![sh];
    ps.extend(kids);
    for p in &mut ps {
        let uptime = 1_000_000 + ms;
        #[cfg(target_os = "linux")]
        {
            let stat = format!(
                "{} ({}) {} 100 {} 0 0 0 0 0 0 0 0 {} 0 0 0 0 0 1 0 {}",
                p.pid,
                p.name,
                p.state,
                p.group,
                p.cpu_ms / 10,
                p.start
            );
            let (_, entry) = crate::platform::procstat::stat(&stat, 100, uptime).unwrap();
            p.age_ms = entry.age_ms;
            p.cpu_ms = entry.cpu_ms;
        }
        #[cfg(not(target_os = "linux"))]
        {
            p.age_ms = uptime.saturating_sub(p.start * 10)
        }
    }
    s.foreground(clock(ms), Path::new(DIR), (group != 100).then_some(group));
    s.observe(
        ms,
        Sample {
            shell: 100,
            memory: 16 * 1024 * M,
            processes: ps,
        },
    );
}
fn born() -> Stats {
    let mut s = Stats::default();
    snap(&mut s, 0, 100, vec![]);
    s
}
fn start(s: &mut Stats, ms: u64, line: usize, cmd: &str) {
    s.mark(
        clock(ms),
        Path::new(DIR),
        'C',
        Some(&Block {
            output: Some(line),
            command: cmd.into(),
            trusted: !cmd.is_empty(),
            ..Default::default()
        }),
    )
}
fn done(s: &mut Stats, ms: u64, exit: Option<i32>) {
    s.mark(
        clock(ms),
        Path::new(DIR),
        'D',
        Some(&Block {
            exit,
            ..Default::default()
        }),
    )
}
fn report(s: Stats) -> String {
    let mut e = shell();
    active(&mut e).stats = s;
    e.terminal.report(WALL + 100, 0).text
}
fn format(t: &mut Checks) {
    // Unsigned units clamp negative inputs at the representation boundary.
    t.eq(
        7544,
        [0_i32, 1023, -5].map(|v| bytes(v.max(0) as u64)),
        ["0 B", "1023 B", "0 B"],
    );
    t.eq(7545, bytes(18 * 1024), "18 KiB");
    t.eq(7546, bytes(312 * M), "312 MiB");
    t.eq(7547, bytes(1503238553), "1.4 GiB");
    t.eq(7548, [1536 * 1024, 1024].map(bytes), ["1.5 MiB", "1.0 KiB"]);
    t.eq(7549, [1000 * M, 999 * M].map(bytes), ["1.0 GiB", "999 MiB"]);
    t.ok(
        7550,
        std::iter::successors(Some(1u64), |v| Some(v * 3 + 1))
            .take_while(|&v| v < 1 << 52)
            .all(|n| bytes(n).len() <= 7),
    );
    for (id, ms, want) in [
        (7551, 850, "850 ms"),
        (7552, 12400, "12.4 s"),
        (7553, 187000, "3m 07s"),
        (7554, 8040000, "2h 14m"),
    ] {
        t.eq(id, duration(ms), want)
    }
    let seconds = |s: f64| duration((s * 1000.).round_ties_even() as u64);
    t.eq(7555, [0.9996, 59.97].map(seconds), ["1.0 s", "1m 00s"]);
    t.eq(
        7556,
        [273600., 0., -3., f64::NAN].map(seconds),
        ["3d 04h", "0 ms", "0 ms", "?"],
    );
    t.ok(
        7557,
        std::iter::successors(Some(0.001), |d| Some(d * 1.37))
            .take_while(|d| *d < 8e6)
            .all(|d| seconds(d).len() <= 7),
    );
    let bars = |n, values: &[u64]| spark(n, &VecDeque::from(values.to_vec()));
    t.eq(7558, spark(8, &(0..=7).collect()), "▁▂▃▄▅▆▇█");
    t.eq(7559, bars(4, &[0, 0, 0]), "▁▁▁");
    t.eq(7560, bars(3, &[1, 0, 1000]), "▂▁█");
    t.ok(
        7561,
        bars(10, &[]).is_empty() && bars(0, &[1, 2]).is_empty(),
    );
    t.ok(
        7562,
        bars(2, &[1, 8, 2, 4]) == "█▅" && spark(6, &(1..=120).collect()).chars().count() == 6,
    );
    t.ok(
        7563,
        [1, 2, 5, 6, 28, 120].iter().all(|&w| {
            [1, 3, 7, 119, 120, 500]
                .iter()
                .all(|&n| width::cells(&spark(w, &(1..=n).collect())) <= w)
        }),
    );
}

fn ramp() -> Stats {
    let mut s = born();
    s.mark(clock(9000), Path::new(DIR), 'A', None);
    s.mark(clock(9900), Path::new(DIR), 'B', None);
    start(&mut s, 10000, 42, " make all ");
    for (ms, mb, ticks) in [
        (10000, 10, 0),
        (10050, 20, 5),
        (10150, 40, 25),
        (10350, 80, 45),
        (10750, 100, 85),
        (11750, 60, 135),
    ] {
        snap(
            &mut s,
            ms,
            200,
            vec![process(200, 200, "make", "make all", ticks, 10000, mb)],
        );
    }
    s
}
fn marks(t: &mut Checks) {
    let mut s = born();
    t.ok(7564, s.runs().next().is_none() && s.job.is_none());
    s.mark(clock(9000), Path::new(DIR), 'A', None);
    t.ok(7565, s.job.is_none());
    let mut s = ramp();
    t.eq(7566, s.current(), Some(1));
    let r = s.job.as_ref().unwrap();
    t.eq(7567, r.exit, None);
    t.ok(7580, r.avg.abs_diff((142.5 / 1.75 * M as f64) as u64) <= 4);
    done(&mut s, 12000, Some(0));
    t.ok(7568, s.job.is_none() && s.history.len() == 1);
    let r = &s.history[0];
    t.eq(7569, r.name.as_str(), "make all");
    t.eq(
        7570,
        (r.cwd.as_ref(), r.line, r.exit, r.trusted),
        (DIR, Some(42), Some(0), true),
    );
    t.eq(
        7571,
        (r.started, r.started + r.ms, r.start),
        (10000, 12000, WALL + 10),
    );
    t.eq(7572, r.samples, 6);
    t.ok(7573, r.avg.abs_diff(315 * M / 4) <= 4);
    t.ok(7574, r.avg > 70 * M);
    t.eq(7575, r.peak, 100 * M);
    t.eq(7576, r.cpu_ms, 1350);
    t.ok(7577, (r.peak_cpu - 200.).abs() <= 1e-6);
    t.ok(
        7578,
        r.ram_trace == [10, 20, 40, 80, 100, 60].map(|m| m * M)
            && r.cpu_trace == [0, 100, 200, 100, 100, 50],
    );
    // There is exactly one command here so the per-program aggregate
    // contains its entire process summary.
    t.eq(
        7579,
        s.programs
            .iter()
            .map(|(k, p)| (k.as_str(), p.peak, p.cpu_ms))
            .collect::<Vec<_>>(),
        [("make", 100 * M, 1350)],
    );
    start(&mut s, 70000, 2, "x");
    done(&mut s, 71000, None);
    t.eq(
        7589,
        s.history.iter().map(|r| r.id).collect::<Vec<_>>(),
        [2, 1],
    );
    let mut s = born();
    start(&mut s, 20000, 59, "cc a.c");
    for (ms, mb, hwm, ticks) in [(20000, 30, 30, 0), (21000, 40, 130, 50)] {
        let mut p = process(300, 300, "cc1", "cc1 a.c", ticks, 20000, mb);
        p.hwm = hwm * M;
        snap(&mut s, ms, 300, vec![p])
    }
    done(&mut s, 22000, Some(0));
    t.eq(7581, s.history[0].peak, 130 * M);
    let mut s = born();
    start(&mut s, 30000, 69, "sort big | uniq -c");
    for (ms, a, b) in [(30000, 50, 5), (31000, 60, 70), (32000, 20, 10)] {
        snap(
            &mut s,
            ms,
            400,
            vec![
                process(400, 400, "sort", "sort big", 0, 30000, a),
                process(401, 400, "uniq", "uniq -c", 0, 30000, b),
            ],
        )
    }
    done(&mut s, 33000, Some(0));
    t.eq(7582, s.history[0].peak, 130 * M);
    t.ok(7584, s.history[0].avg.abs_diff(215 * M / 3) <= 4);
    let text = report(s);
    t.eq(7583, programs(&text), ["uniq", "sort"]);
    let mut s = born();
    start(&mut s, 40000, 80, "true");
    s.mark(clock(41000), Path::new(DIR), 'A', None);
    t.ok(
        7585,
        s.job.is_none() && s.history.len() == 1 && s.history[0].exit.is_none(),
    );
    let mut s = born();
    start(&mut s, 50000, 90, "a");
    start(&mut s, 51000, 91, "b");
    t.ok(
        7586,
        s.history.len() == 1
            && s.history[0].name == "a"
            && s.job.as_ref().is_some_and(|r| r.name == "b"),
    );
    let mut s = born();
    done(&mut s, 5000, Some(0));
    t.ok(7587, s.history.is_empty());
    start(&mut s, 60000, 95, "");
    snap(
        &mut s,
        60000,
        500,
        vec![process(500, 500, "rsync", "rsync -a src dst", 0, 60000, 1)],
    );
    t.eq(7588, s.job.unwrap().name, "rsync -a src dst");
    let mut s = ramp();
    s.tick(clock(13000));
    s.end(Some(129));
    t.eq(7590, s.history[0].exit, Some(129));
}
fn programs(text: &str) -> Vec<&str> {
    text.lines()
        .skip_while(|r| !r.contains("max peak"))
        .skip(1)
        .map_while(|r| r.split_whitespace().next())
        .collect()
}
pub(crate) fn run(t: &mut Checks) {
    format(t);
    marks(t);
    cpu(t);
    heuristics(t);
    aggregates(t);
    limits(t);
    reports(t);
}

fn cpu(t: &mut Checks) {
    let mut s = born();
    start(&mut s, 10000, 1, "gcc x.c");
    for (ms, a, b) in [(10000, 5000, 0), (11000, 5010, 150), (13000, 5010, 250)] {
        let mut old = process(150, 150, "indexer", "indexer --watch", a, 5000, 300);
        old.hwm = 900 * M;
        let mut ps = vec![old, process(200, 200, "gcc", "gcc x.c", b, 10000, 50)];
        if ms == 13000 {
            let mut child = process(201, 200, "as", "as -o x.o", 30, 12500, 8);
            child.depth = 2;
            ps.push(child)
        }
        snap(&mut s, ms, 200, ps)
    }
    t.eq(
        7594,
        s.tracked
            .iter()
            .find(|((pid, _), _)| *pid == 201)
            .map(|(_, (_, u))| u.cpu_ms),
        Some(300),
    );
    let live = &s.sample.processes[1..];
    t.eq(
        7597,
        live.iter().map(|p| p.cpu).collect::<Vec<_>>(),
        [0., 50., 15.],
    );
    t.eq(
        7598,
        live.iter().map(|p| p.age_ms).collect::<Vec<_>>(),
        [8000, 3000, 500],
    );
    done(&mut s, 14000, Some(0));
    let r = &s.history[0];
    t.eq(7591, r.cpu_ms, 2900);
    t.ok(7592, (r.peak_cpu - 160.).abs() < 1e-6);
    t.eq(7593, r.peak, 358 * M);
    let rep = report(s);
    let ps: Vec<_> = rep
        .lines()
        .filter_map(|line| {
            line.split_whitespace()
                .next()?
                .parse::<u32>()
                .ok()
                .map(|pid| (pid, line))
        })
        .collect();
    t.eq(
        7595,
        ps.iter().map(|p| p.0).collect::<Vec<_>>(),
        [150, 200, 201],
    );
    t.ok(
        7596,
        ps.len() == 3
            && ps[1]
                .1
                .find("gcc")
                .zip(ps[2].1.find("as"))
                .is_some_and(|(a, b)| b == a + 2),
    );
    t.ok(7599, rep.contains("shell pid 100"));
    let mut s = born();
    snap(
        &mut s,
        20000,
        100,
        vec![process(700, 700, "a", "a", 400, 15000, 1)],
    );
    snap(
        &mut s,
        21000,
        100,
        vec![process(700, 700, "b", "b", 20, 20500, 1)],
    );
    t.eq(7600, s.sample.processes[1].cpu, 20.);
    // Rust determines order in the process walker before observing a
    // sample. Supply the parent graph in the original enumeration order.
    #[cfg(target_os = "linux")]
    {
        let tree = |entries: &[(u32, u32, u32, &str)], ms| {
            let ps = crate::platform::procstat::walk(
                100,
                &|| false,
                &mut Vec::new(),
                |pid, parent, _| {
                    if pid == 100 {
                        return Some(process(pid, 100, "bash", "bash", 0, 0, 5));
                    }
                    let &(_, pp, g, name) = entries.iter().find(|e| e.0 == pid)?;
                    (parent == Some(pp)).then(|| process(pid, g, name, name, 0, 1000, 1))
                },
                |pid, _, _, left| {
                    let v = entries
                        .iter()
                        .filter(|e| e.1 == pid)
                        .map(|e| e.0)
                        .take(*left)
                        .collect::<Vec<_>>();
                    *left -= v.len();
                    v
                },
            );
            let mut s = born();
            s.observe(
                ms,
                Sample {
                    shell: 100,
                    processes: ps,
                    memory: 1024 * M,
                },
            );
            s.sample
                .processes
                .into_iter()
                .filter(|p| p.pid != 100)
                .map(|p| (p.pid, p.depth - 1))
                .collect::<Vec<_>>()
        };
        t.eq(
            7601,
            tree(
                &[
                    (30, 12, 12, "c"),
                    (12, 100, 12, "a"),
                    (11, 100, 11, "b"),
                    (13, 12, 12, "d"),
                    (40, 30, 12, "e"),
                ],
                30000,
            ),
            [(11, 0), (12, 0), (13, 1), (30, 1), (40, 2)],
        );
        let mut looped = tree(&[(50, 51, 50, "x"), (51, 50, 50, "y")], 31000)
            .into_iter()
            .map(|e| e.0)
            .collect::<Vec<_>>();
        looped.sort_unstable();
        t.eq(7602, looped, [50, 51]);
    }
}
fn heuristics(t: &mut Checks) {
    let mut s = born();
    snap(&mut s, 1000, 100, vec![]);
    t.ok(7603, s.job.is_none());
    let sleep = |ticks| process(300, 300, "sleep", "sleep 5", ticks, 1600, 2);
    snap(&mut s, 2000, 300, vec![sleep(1)]);
    t.ok(7604, s.job.is_some() && !s.marks);
    t.eq(
        7605,
        s.job.as_ref().map(|r| r.name.as_str()),
        Some("sleep 5"),
    );
    snap(&mut s, 3000, 300, vec![sleep(2)]);
    snap(&mut s, 4000, 100, vec![]);
    t.ok(7606, s.job.is_none() && s.history.len() == 1);
    let r = &s.history[0];
    t.ok(7607, r.exit.is_none() && !r.trusted && r.line.is_none());
    t.eq(7608, (r.started, r.started + r.ms), (1600, 4000));
    t.eq(7609, r.start * 1000, WALL * 1000 + 1600);
    t.eq(7610, (r.samples, r.cpu_ms), (2, 20));
    let vim = || process(310, 310, "vim", "vim a", 0, 4900, 1);
    snap(&mut s, 5000, 310, vec![vim()]);
    snap(
        &mut s,
        6000,
        320,
        vec![vim(), process(320, 320, "top", "top", 0, 5500, 1)],
    );
    t.ok(
        7611,
        s.job.as_ref().is_some_and(|r| r.name == "top")
            && s.history
                .iter()
                .map(|r| r.name.as_str())
                .eq(["vim a", "sleep 5"]),
    );
    s.mark(clock(7000), Path::new(DIR), 'A', None);
    t.ok(7612, s.job.is_none() && s.history.len() == 3);
    snap(
        &mut s,
        8000,
        330,
        vec![process(330, 330, "ls", "ls", 0, 7900, 1)],
    );
    t.ok(7613, s.job.is_none() && s.marks && s.history.len() == 3);
    start(&mut s, 8500, 4, "ls");
    snap(&mut s, 9000, 100, vec![]);
    t.ok(7614, s.job.is_some());
    let mut bare = Stats::default();
    for (ms, g) in [(1000, None), (2000, Some(900)), (3000, None)] {
        bare.foreground(clock(ms), Path::new(DIR), g);
        bare.observe(
            ms,
            Sample {
                shell: 100,
                ..Default::default()
            },
        );
    }
    t.eq(
        7615,
        bare.history
            .iter()
            .map(|r| (r.started, r.started + r.ms, r.samples))
            .collect::<Vec<_>>(),
        [(2000, 3000, 1)],
    );
}
fn aggregates(t: &mut Checks) {
    let mut s = born();
    for (ms, id, cmd, mb, ticks, exit) in [
        (20000, 500, "cargo test", 100, 50, 101),
        (30000, 510, "cargo build", 300, 100, 0),
        (40000, 520, "grep -r x", 10, 0, 1),
    ] {
        start(&mut s, ms, 1, cmd);
        for k in 0..=2 {
            snap(
                &mut s,
                ms + 1000 * k,
                id,
                vec![process(
                    id,
                    id,
                    cmd.split_whitespace().next().unwrap(),
                    cmd,
                    ticks * k,
                    ms,
                    mb,
                )],
            )
        }
        done(&mut s, ms + 3000, Some(exit));
    }
    start(&mut s, 50000, 9, "FOO=1 /usr/bin/true --x");
    done(&mut s, 51000, Some(0));
    let a = &s.programs["cargo"];
    t.eq(7617, (a.runs, a.failed), (2, 1));
    t.eq(7618, a.peak, 300 * M);
    t.eq(7619, a.peaks / a.measured as u64, 200 * M);
    t.eq(7620, (a.wall, a.wall / a.runs as u64), (6000, 3000));
    t.eq(7621, a.cpu_ms, 3000);
    t.eq(
        7622,
        s.programs.get("true").map(|p| (p.runs, p.measured, p.wall)),
        Some((1, 0, 1000)),
    );
    t.eq(7623, (s.finished, s.history.len()), (4, 4));
    t.eq(7616, programs(&report(s)), ["cargo", "grep", "true"]);
}

// Capacity of heap allocations owned by a single live command. The
// Haskell check queries the garbage collector. A whole-process RSS
// reading would include parallel Cargo tests and allocator caches.
fn retained(s: &Stats) -> usize {
    use std::mem::size_of;
    let r = s.job.as_ref().unwrap();
    assert!(s.history.is_empty() && s.programs.is_empty());
    r.name.capacity()
        + r.cwd.len()
        + (r.cpu_trace.capacity() + r.ram_trace.capacity()) * size_of::<u64>()
        + s.sample.processes.capacity() * size_of::<Process>()
        + s.sample
            .processes
            .iter()
            .map(|p| p.name.capacity() + p.command.capacity())
            .sum::<usize>()
        + s.tracked.capacity() * size_of::<((u32, u64), (String, super::Usage))>()
        + s.tracked
            .values()
            .map(|(name, _)| name.capacity())
            .sum::<usize>()
}
fn limits(t: &mut Checks) {
    let mut s = Stats::default();
    for i in 1..=10000 {
        start(&mut s, i * 1000, i as usize, &format!("cmd{}", i % 2000));
        done(&mut s, i * 1000 + 500, Some(0));
    }
    t.eq(7624, s.history.len(), 200);
    t.eq(
        7625,
        s.history.iter().take(3).map(|r| r.id).collect::<Vec<_>>(),
        [10000, 9999, 9998],
    );
    t.eq(7626, s.finished, 10_000);
    t.eq(7627, s.programs.len(), 512);
    let mut zero = Stats::default();
    for i in 1..=5 {
        start(&mut zero, i * 1000, i as usize, &format!("cmd{i}"));
        zero.tick(clock(i * 1000 + 500));
        zero.finish_with_limit(Some(0), 0);
    }
    t.ok(7628, zero.history.is_empty() && zero.finished == 5);
    let mut s = born();
    start(&mut s, 100_000, 1, "make -j3");
    for i in 0..1000 {
        let ms = 100_000 + i * 1000;
        let kids = (0..3)
            .map(|k| {
                let mut p = process(
                    5000 + (i * 3 + k) as u32,
                    5000,
                    "cc1",
                    "cc1",
                    i,
                    ms,
                    1 + (i + k) % 97,
                );
                p.hwm = 0;
                p
            })
            .collect();
        snap(&mut s, ms, 5000, kids);
    }
    let r = s.job.as_ref().unwrap();
    t.eq(7629, (r.ram_trace.len(), r.cpu_trace.len()), (120, 120));
    t.eq(7630, s.tracked.len(), 32);
    t.eq(7631, r.samples, 1000);
    t.eq(
        7632,
        s.sample
            .processes
            .iter()
            .filter(|p| p.pid != s.sample.shell)
            .count(),
        3,
    );
    let mut s = born();
    start(&mut s, 10000, 1, "make -j2");
    let mut before = 0;
    for i in 0..100_000 {
        let mut cc = process(
            1000 + (i / 10) as u32,
            200,
            "cc1",
            "cc1 -O2 file.c",
            i % 10 * 40,
            10000 + i / 10 * 5000,
            50 + i % 50,
        );
        let mut asm = process(
            500000 + (i / 7) as u32,
            200,
            "as",
            "as -o file.o",
            i % 7,
            10000 + i / 7 * 3500,
            3,
        );
        cc.hwm = 0;
        asm.hwm = 0;
        cc.depth = 2;
        asm.depth = 2;
        snap(
            &mut s,
            10000 + i * 500,
            200,
            vec![process(200, 200, "make", "make -j2", i, 10000, 20), cc, asm],
        );
        if i == 19_999 {
            before = retained(&s)
        }
    }
    t.eq(7633, s.job.as_ref().unwrap().samples, 100_000);
    t.ok(7634, retained(&s) < before + 200_000);
    done(&mut s, 60_000_000, Some(0));
    // Rust drains the per-process map on completion, keeping aggregates.
    t.eq(7635, s.tracked.len(), 32);
}

#[derive(Clone, Copy)]
enum Curve {
    Flat(f64),
    Hump(f64),
    Rise(f64),
}
impl Curve {
    fn bytes(self, f: f64) -> u64 {
        let mb = match self {
            Curve::Flat(top) => top,
            Curve::Rise(top) => top * (0.1 + 0.9 * (f * 1.3).min(1.)),
            Curve::Hump(top) => {
                top * (0.15 + 0.85 * (std::f64::consts::PI * f.clamp(0., 1.)).sin().powf(0.7))
            }
        };
        (mb * M as f64).round_ties_even() as u64
    }
}
type Sim<'a> = (u32, &'a str, String, u64, u64, Curve, f64, u32, u8);
fn sample_stats() -> Stats {
    use Curve::*;
    let mut s = born();
    let mut run = |ms, span, line, cmd: &str, exit: Option<i32>, sim: Vec<Sim<'_>>| {
        start(&mut s, ms, line, cmd);
        for tau in [0, 50, 150, 350, 750]
            .into_iter()
            .chain((1750..).step_by(1000))
            .take_while(|&n| n < span)
        {
            let mut ps = vec![];
            for &(id, name, ref command, from, to, curve, cores, threads, depth) in &sim {
                if tau < from || tau >= to {
                    continue;
                }
                let age = (tau - from) as f64 / 1000.;
                let f = (tau - from) as f64 / (to - from) as f64;
                let mut p = process(
                    id,
                    sim[0].0,
                    name,
                    command,
                    (cores * age * 100.).round_ties_even() as u64,
                    ms + from,
                    0,
                );
                p.rss = curve.bytes(f);
                p.hwm = (0..=8)
                    .map(|k| curve.bytes(f * k as f64 / 8.))
                    .max()
                    .unwrap();
                p.threads = threads;
                p.depth = depth;
                p.state = if cores > 0.5 { 'R' } else { 'S' };
                p.read = Some((age * 3.1 * M as f64).round_ties_even() as u64);
                p.written = Some((age * 0.4 * M as f64).round_ties_even() as u64);
                ps.push(p);
            }
            snap(
                &mut s,
                ms + tau,
                if ps.is_empty() { 100 } else { sim[0].0 },
                ps,
            )
        }
        if let Some(n) = exit {
            done(&mut s, ms + span, Some(n))
        } else {
            s.tick(clock(ms + span))
        }
    };
    let mut cargo = vec![(
        2001,
        "cargo",
        "cargo build --release".into(),
        0,
        161000,
        Flat(85.),
        0.3,
        9,
        1,
    )];
    for k in 0..=6 {
        let from = k as u64 * 18000;
        cargo.push((
            2010 + k,
            "rustc",
            format!("rustc --crate-name crate{k} --edition=2021 -C opt-level=3"),
            from,
            from + 44000,
            Hump(260. + k as f64 * 45.),
            0.95,
            5,
            2,
        ))
    }
    let train = "python3 train.py --epochs 3 --batch 64";
    run(
        100000,
        40,
        10,
        "git status",
        Some(0),
        vec![(1901, "git", "git status".into(), 0, 40, Flat(6.), 0.5, 1, 1)],
    );
    run(130000, 161000, 20, "cargo build --release", Some(0), cargo);
    run(
        320000,
        48300,
        60,
        "pytest -x tests/",
        Some(1),
        vec![(
            2101,
            "pytest",
            "/usr/bin/python3 /usr/bin/pytest -x tests/".into(),
            0,
            48300,
            Rise(412.),
            0.97,
            3,
            1,
        )],
    );
    run(
        400000,
        310,
        90,
        r#"grep -rn "TODO" src/ | wc -l"#,
        Some(0),
        vec![
            (
                2201,
                "grep",
                "grep -rn TODO src/".into(),
                0,
                310,
                Flat(9.),
                0.9,
                1,
                1,
            ),
            (2202, "wc", "wc -l".into(), 0, 310, Flat(2.), 0.05, 1, 1),
        ],
    );
    run(
        420000,
        20,
        95,
        "grep -q nosuchtarget Makefile",
        Some(1),
        vec![],
    );
    run(
        440000,
        12200,
        100,
        "sleep 600",
        Some(137),
        vec![(
            2250,
            "sleep",
            "sleep 600".into(),
            0,
            12200,
            Flat(1.8),
            0.,
            1,
            1,
        )],
    );
    run(
        470000,
        312000,
        110,
        train,
        Some(0),
        vec![
            (
                2301,
                "python3",
                train.into(),
                0,
                312000,
                Rise(3480.),
                3.6,
                18,
                1,
            ),
            (
                2302,
                "python3",
                "python3 -c from multiprocessing.spawn import spawn_main".into(),
                4000,
                312000,
                Flat(240.),
                0.4,
                2,
                2,
            ),
        ],
    );
    run(
        800000,
        900,
        150,
        "make clean",
        Some(0),
        vec![(
            2401,
            "make",
            "make clean".into(),
            0,
            900,
            Flat(3.),
            0.6,
            1,
            1,
        )],
    );
    run(
        815000,
        3400,
        160,
        "du -sh ~/.cache",
        Some(0),
        vec![(
            2420,
            "du",
            "du -sh /home/ben/.cache".into(),
            0,
            3400,
            Rise(14.),
            0.35,
            1,
            1,
        )],
    );
    let npm = "npm test -- --runInBand";
    run(
        840000,
        27900,
        170,
        npm,
        Some(0),
        vec![
            (2501, "npm", npm.into(), 0, 27900, Flat(61.), 0.05, 11, 1),
            (
                2502,
                "node",
                "node /home/ben/app/node_modules/.bin/jest --runInBand".into(),
                600,
                27900,
                Hump(705.),
                1.2,
                14,
                2,
            ),
        ],
    );
    run(
        900000,
        7600,
        200,
        "tail -f build.log",
        Some(130),
        vec![(
            2601,
            "tail",
            "tail -f build.log".into(),
            0,
            7600,
            Flat(1.1),
            0.01,
            1,
            1,
        )],
    );
    run(
        930000,
        120,
        210,
        "git diff --stat",
        Some(0),
        vec![(
            2650,
            "git",
            "git diff --stat".into(),
            0,
            120,
            Flat(11.),
            0.8,
            1,
            1,
        )],
    );
    let mut make = vec![(
        3001,
        "make",
        "make -j8".into(),
        0,
        1_000_000_000_000,
        Flat(3.2),
        0.02,
        1,
        1,
    )];
    for k in 0..8 {
        let from = k as u64 * 300;
        make.push((
            3100 + 2 * k,
            "sh",
            format!("/bin/sh -c cc -O2 -c src/mod{k}.c"),
            from,
            1_000_000_000_000,
            Flat(1.4),
            0.,
            1,
            2,
        ));
        make.push((
            3101 + 2 * k,
            "cc1",
            format!("/usr/libexec/gcc/x86_64-linux-gnu/14/cc1 -quiet src/mod{k}.c -O2"),
            from + 100,
            150000 + 40000 * k as u64,
            Rise(150. + 37. * k as f64),
            0.96,
            1,
            3,
        ))
    }
    run(1000000, 83400, 230, "make -j8", None, make);
    s
}
fn reports(t: &mut Checks) {
    use crate::original::panel::{NEW, action};
    use crate::terminal::{
        Action, Panel,
        report::{TITLE, activity_rows},
    };
    let mut e = shell();
    active(&mut e).stats = sample_stats();
    active(&mut e).cwd = "/home/ben/work/cmedit".into();
    active(&mut e).shell = "/bin/bash".into();
    e.update(NEW);
    active(&mut e).cwd = "/home/ben".into();
    active(&mut e).shell = "/usr/bin/zsh".into();
    let p = &e.terminal;
    let rep = p.report(WALL + 1083, 13 * 3600);
    let s = &rep.text;
    let all = |parts: &[&str]| parts.iter().all(|q| s.contains(q));
    let widest = |s: &str| s.lines().map(width::cells).max().unwrap_or_default();
    t.ok(
        7636,
        all(&[
            "# Terminal Activity",
            "## Terminal 1 · bash · /home/ben/work/cmedit",
            "## Terminal 2 · zsh",
            "### Running now",
            "### Recent commands",
            "### Heaviest",
            "### Programs",
        ]),
    );
    t.ok(7637, s.contains("**2 terminals** · **1 running**"));
    t.ok(7638, s.contains("updated 22:18:03") && !s.contains("UTC"));
    t.ok(
        7639,
        p.report(WALL + 1083, 0)
            .text
            .contains("updated 09:18:03 UTC"),
    );
    t.ok(
        7640,
        s.lines().any(|l| l.starts_with("●  #13   `make -j8`")),
    );
    t.ok(7641, s.contains("**1m 23s**"));
    t.ok(
        7642,
        s.lines().any(|l| l.contains("    cc1")) && s.contains("  sh "),
    );
    for (id, prefix, body) in [
        (7643, "✗  #3 ", "pytest -x tests/"),
        (7644, "⚡ #6 ", " KILL "),
        (7645, "⚡ #11 ", " INT "),
    ] {
        t.ok(
            id,
            s.lines().any(|l| l.starts_with(prefix) && l.contains(body)),
        )
    }
    t.ok(
        7646,
        s.lines()
            .any(|l| l.starts_with("✗  #5 ") && l.contains('–') && !l.contains(" 0 B")),
    );
    t.ok(
        7647,
        s.contains("3.4 GiB")
            && s.lines()
                .any(|l| l.contains("most memory") && l.contains("#7")),
    );
    t.ok(7648, s.lines().any(|l| l.starts_with("   rustc ")));
    t.ok(
        7649,
        s.contains("No commands yet — run something in the terminal (View > Terminal)."),
    );
    t.ok(
        7650,
        all(&[
            "`Enter`",
            "`r` rerun",
            "`c` copy",
            "`k` interrupt (`K` kill)",
            "`e` export CSV",
        ]),
    );
    t.ok(7651, widest(s) <= 100);
    t.eq(7652, &p.report(WALL + 1083, 13 * 3600).text, s);
    t.ok(
        7653,
        s.ends_with('\n') && s.chars().all(|c| c == '\n' || c >= ' '),
    );
    let target = |i| {
        rep.lines
            .get(i)
            .map(|row: &crate::terminal::report::Line| (row.terminal, row.run))
            .unwrap_or_default()
    };
    let line = |prefix: &str| {
        target(
            s.lines()
                .position(|l| l.starts_with(prefix))
                .unwrap_or(usize::MAX),
        )
    };
    let ids = rep
        .lines
        .iter()
        .filter_map(|&row| p.report_run(row).map(|r| r.id))
        .collect::<Vec<_>>();
    t.ok(7654, (1..=12).all(|i| ids.contains(&i)));
    t.ok(7655, ids.contains(&13));
    t.ok(
        7656,
        s.lines()
            .enumerate()
            .filter(|(_, l)| l.starts_with(['#', '>', ' ', '-', '`', '*']))
            .all(|(i, _)| !rep.lines[i].run_header()),
    );
    // Feed untagged report lines. In Rust the stored target is
    // authoritative even if the line looks like a command heading.
    let rows = [
        "✓  #14  09:00:00",
        "#7",
        "| #12 | x",
        "⚡ #130  x",
        "# Terminal Activity",
        "#12abc",
        "   #12 indented",
        "",
        "#99999999999999999999",
    ];
    let mut manual = crate::terminal::report::Report::default();
    for row in rows {
        manual.push(row);
    }
    t.eq(
        7657,
        manual
            .lines
            .iter()
            .map(|line| line.run_header().then_some(line.run))
            .collect::<Vec<_>>(),
        [
            Some(14),
            Some(7),
            Some(12),
            Some(130),
            None,
            None,
            None,
            None,
            None,
        ],
    );
    t.ok(7658, target(0) == (0, 0) && target(2) == (0, 0));
    t.eq(7659, line("✗  #3 "), (1, 3));
    t.eq(
        7660,
        target(
            s.lines()
                .position(|l| l.contains("    cc1"))
                .unwrap_or(usize::MAX),
        ),
        (1, 13),
    );
    t.eq(7661, line("   memory"), (1, 13));
    t.eq(7662, line("### Programs"), (1, 0));
    t.eq(7663, line("No commands yet"), (2, 0));
    t.ok(
        7664,
        [rep.lines.len() - 1, rep.lines.len(), usize::MAX]
            .iter()
            .all(|&i| target(i) == (0, 0)),
    );
    let big = p.activity_csv().0;
    t.ok(
        7674,
        big.lines().count() == 13
            && big
                .lines()
                .nth(1)
                .is_some_and(|r| r.starts_with("Terminal 1,1,2026-12-05T09:01:40Z,git status,")),
    );
    t.ok(7675, !big.contains("make -j8"));
    let wide = "漢字 `x` | **b** ".repeat(60);
    let mut s = born();
    start(&mut s, 200000, 1, "a\tb\nc\x1b[31m");
    done(&mut s, 250000, Some(0));
    start(&mut s, 300000, 3, &wide);
    done(&mut s, 400000, Some(2));
    start(&mut s, 500000, 5, &wide);
    snap(
        &mut s,
        501000,
        900,
        vec![process(
            900,
            900,
            "プログラム名前長い",
            &wide,
            5,
            500000,
            10,
        )],
    );
    let mut e = shell();
    let tab = active(&mut e);
    tab.exit = Some(0);
    tab.cwd = "/ディレクトリ".repeat(40).into();
    tab.shell = "/bin/bash".into();
    tab.stats = s;
    let rep = e.terminal.report(WALL + 600, 0);
    let s = rep.text;
    t.ok(7665, widest(&s) <= 100);
    let rows = s
        .lines()
        .zip(&rep.lines)
        .filter(|(l, row)| {
            row.run != 0
                && l.contains("  `")
                && !l.contains("most")
                && !l.contains("longest")
                && !l.starts_with('●')
                && !l.starts_with(' ')
        })
        .map(|(l, _)| width::cells(l.split('`').next().unwrap()))
        .collect::<Vec<_>>();
    t.ok(7666, rows.len() == 2 && rows[0] == rows[1]);
    t.ok(
        7667,
        s.chars().all(|c| c == '\n' || c >= ' ') && !s.contains("`x`"),
    );
    t.ok(7668, s.contains("· exited"));
    t.ok(
        7669,
        Panel::default()
            .report(WALL, 0)
            .text
            .contains("No terminal is open"),
    );
    let mut s = born();
    snap(
        &mut s,
        2000,
        300,
        vec![process(300, 300, "sleep", "sleep 2", 0, 1500, 1)],
    );
    snap(&mut s, 4000, 100, vec![]);
    t.ok(7670, report(s).contains("No shell integration"));
    let mut e = shell();
    action(&mut e, Action::Activity);
    t.ok(
        7671,
        TITLE == "Terminal Activity"
            && e.doc().path.as_deref() == Some(Path::new("cmedit://Terminal Activity.md")),
    );
    let mut s = born();
    s.mark(
        Clock {
            ms: 10000,
            unix: 1765000000,
        },
        Path::new("/tmp/x y"),
        'C',
        Some(&Block {
            command: "echo \"a,b\"\nnext".into(),
            output: Some(1),
            trusted: true,
            ..Default::default()
        }),
    );
    let mut sh = process(200, 200, "sh", "sh", 50, 10000, 7);
    sh.hwm = 8 * M;
    snap(&mut s, 11000, 200, vec![sh]);
    done(&mut s, 12500, Some(3));
    let csv = activity_rows([("Term, one".into(), &s), ("empty".into(), &born())].into_iter()).0;
    let (header, row) = csv.split_once('\n').unwrap();
    t.eq(
        7672,
        header,
        "terminal,id,start,command,cwd,duration_s,exit,peak_rss_bytes,avg_rss_bytes,cpu_s,samples",
    );
    t.eq(7673,row,"\"Term, one\",1,2025-12-06T05:46:40Z,\"echo \"\"a,b\"\"\nnext\",/tmp/x y,2.500,3,8388608,7340032,0.50,1\n");
    let mut s = born();
    start(&mut s, 1000, 1, "x");
    s.mark(clock(2000), Path::new(DIR), 'A', None);
    t.ok(
        7676,
        activity_rows(std::iter::once(("t".into(), &s)))
            .0
            .ends_with(",,0,0,0.00,0\n"),
    );
}

// TermActivitySpec uses a different shell PID and a 100 Hz clock.
pub(crate) fn activity_sample(s: &mut Stats, ms: u64, job: Option<(&str, u64)>) {
    let mut shell = process(101, 101, "bash", "bash", 5, 0, 5);
    shell.depth = 0;
    shell.start = 0;
    shell.age_ms = ms;
    shell.state = 'S';
    let mut ps = vec![shell];
    if let Some((name, rss)) = job {
        let mut p = process(
            200,
            200,
            name.split(' ').next().unwrap(),
            name,
            ms / 20,
            10000,
            rss,
        );
        p.state = 'S';
        p.start = 1000;
        p.age_ms = ms.saturating_sub(10000);
        ps.push(p);
    }
    s.foreground(
        Clock {
            ms,
            unix: 1_000_000 + ms / 1000,
        },
        Path::new("/work"),
        job.map(|_| 200),
    );
    s.observe(
        ms,
        Sample {
            shell: 101,
            memory: 16 * 1024 * M,
            processes: ps,
        },
    );
}
pub(crate) fn activity_clock(s: &Stats) -> u64 {
    s.clock.ms
}
