//! Linux process snapshots, collected on a worker. Read only the tree
//! rooted at the PTY's shell, with a bound on processes, threads and bytes.
use crate::terminal::Sample;
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Snapshot {
    pub sample: Sample,
    pub cwd: Option<PathBuf>,
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn resident_mb() -> Option<u64> {
    None
}
#[cfg(target_os = "linux")]
pub(crate) use linux::{address_headroom, resident_mb};
#[cfg(not(target_os = "linux"))]
pub(crate) fn address_headroom() -> Option<usize> {
    None
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn tree(_: u32, _: &dyn Fn() -> bool) -> Snapshot {
    Snapshot::default()
}
#[cfg(target_os = "linux")]
pub(crate) use linux::tree;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use linux::{io_fields, stat, status_fields, ticks, tree_from};
#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::terminal::Process;
    use std::{
        borrow::Cow,
        collections::{HashMap, HashSet},
        fs::{self, File},
        io::Read,
        os::raw::c_long,
    };

    const PROCESSES: usize = 4096;
    const THREADS: usize = 256;
    const DEPTH: u8 = 64;

    unsafe extern "C" {
        fn cm_proc_clock_ticks() -> c_long;
        fn cm_address_limit() -> u64;
    }

    fn read<'a>(path: &str, buf: &'a mut Vec<u8>, max: u64) -> Option<Cow<'a, str>> {
        buf.clear();
        File::open(path).ok()?.take(max).read_to_end(buf).ok()?;
        Some(String::from_utf8_lossy(buf))
    }
    // A small address-space budget also counts file mappings,
    // cached stacks and free, nonresident pages inside the heap.
    pub(crate) fn address_headroom() -> Option<usize> {
        // SAFETY: reads this process's limit, without borrowing any data.
        let cap = unsafe { cm_address_limit() };
        if cap == 0 || cap > 256 * 1024 * 1024 {
            return None;
        }
        let mut buf = Vec::new();
        let status = read("/proc/self/status", &mut buf, 8192)?;
        let used = field(&status, "VmSize:")?.checked_mul(1024)?;
        Some(cap.saturating_sub(used) as usize)
    }
    pub(crate) fn resident_mb() -> Option<u64> {
        let mut buf = Vec::new();
        let status = read("/proc/self/status", &mut buf, 8192)?;
        field(&status, "VmRSS:").map(|kb| kb / 1024)
    }
    fn field(s: &str, key: &str) -> Option<u64> {
        s.lines().find_map(|line| {
            line.strip_prefix(key)?
                .split_ascii_whitespace()
                .next()?
                .parse()
                .ok()
        })
    }
    pub(crate) fn stat(s: &str, hz: u64, uptime: u64) -> Option<(u32, Process)> {
        // The name is not escaped. It can contain spaces, ')' and even
        // newlines, so the last closing parenthesis is the only safe split.
        let (pid, rest) = s.split_once('(')?;
        let (name, rest) = rest.rsplit_once(')')?;
        let mut f = rest.split_ascii_whitespace();
        let state = f.next()?.chars().next()?;
        let parent = f.next()?.parse().ok()?;
        let group = f.next()?.parse().ok()?;
        let user: u64 = f.nth(8)?.parse().ok()?;
        let system: u64 = f.next()?.parse().ok()?;
        let threads = f.nth(4)?.parse::<u32>().ok()?.max(1);
        let start: u64 = f.nth(1)?.parse().ok()?;
        let to_ms = |n: u64| n.saturating_mul(1000) / hz.max(1);
        Some((
            parent,
            Process {
                pid: pid.trim().parse().ok()?,
                parent,
                group,
                start,
                state,
                threads,
                name: name.chars().filter(|c| !c.is_control()).take(64).collect(),
                age_ms: uptime.saturating_sub(to_ms(start)),
                cpu_ms: to_ms(user.saturating_add(system)),
                ..Process::default()
            },
        ))
    }
    fn children(pid: u32, threads: u32, buf: &mut Vec<u8>, left: &mut usize) -> Option<Vec<u32>> {
        let mut result = vec![];
        let mut available = false;
        let mut from_tid = |tid: u32| {
            if let Some(ids) = read(&format!("/proc/{pid}/task/{tid}/children"), buf, 32768) {
                available = true;
                for c in ids.split_ascii_whitespace().take(*left) {
                    if let Ok(child) = c.parse() {
                        result.push(child);
                        *left -= 1;
                    }
                }
            }
        };
        from_tid(pid);
        if threads > 1
            && let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task"))
        {
            for t in tasks.take(THREADS).flatten() {
                if let Ok(tid) = t.file_name().to_string_lossy().parse::<u32>()
                    && tid != pid
                {
                    from_tid(tid)
                }
            }
        }
        available.then_some(result)
    }
    // Some kernels lack task/children. Build only a bounded parent index
    // once, then let walk recheck every parent before loading any details.
    fn parents(stop: &dyn Fn() -> bool, buf: &mut Vec<u8>) -> HashMap<u32, Vec<u32>> {
        let mut tree = HashMap::<u32, Vec<u32>>::new();
        if let Ok(entries) = fs::read_dir("/proc") {
            for e in entries.take(4 * PROCESSES).flatten() {
                if stop() {
                    break;
                }
                let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
                    continue;
                };
                if let Some(parent) = read(&format!("/proc/{pid}/stat"), buf, 4096).and_then(|s| {
                    s.rsplit_once(')')?
                        .1
                        .split_ascii_whitespace()
                        .nth(1)?
                        .parse::<u32>()
                        .ok()
                }) {
                    tree.entry(parent).or_default().push(pid);
                }
            }
        }
        tree
    }
    pub(crate) fn ticks() -> u64 {
        // SAFETY: sysconf takes a fixed constant and has no pointer arguments.
        let hz = unsafe { cm_proc_clock_ticks() };
        if hz > 0 { hz as u64 } else { 100 }
    }
    pub(crate) fn status_fields(proc: &mut Process, s: &str) {
        proc.rss = field(s, "VmRSS:").unwrap_or(0).saturating_mul(1024);
        proc.hwm = field(s, "VmHWM:").unwrap_or(0).saturating_mul(1024);
        if let Some(n) = field(s, "Threads:").and_then(|n| u32::try_from(n).ok()) {
            proc.threads = n.max(1);
        }
    }
    pub(crate) fn io_fields(proc: &mut Process, s: &str) {
        proc.read = field(s, "read_bytes:");
        proc.written = field(s, "write_bytes:");
    }
    pub(crate) fn tree(shell: u32, stop: &dyn Fn() -> bool) -> Snapshot {
        tree_from(shell, stop, children)
    }
    pub(crate) fn tree_from(
        shell: u32,
        stop: &dyn Fn() -> bool,
        children: impl Fn(u32, u32, &mut Vec<u8>, &mut usize) -> Option<Vec<u32>>,
    ) -> Snapshot {
        let hz = ticks();
        let mut buf = Vec::with_capacity(8192);
        let uptime = read("/proc/uptime", &mut buf, 128)
            .and_then(|s| s.split_ascii_whitespace().next()?.parse::<f64>().ok())
            .map(|n| (n * 1000.).round() as u64)
            .unwrap_or_default();
        let memory = read("/proc/meminfo", &mut buf, 8192)
            .and_then(|s| field(&s, "MemTotal:"))
            .unwrap_or(0)
            .saturating_mul(1024);
        let cwd = fs::read_link(format!("/proc/{shell}/cwd")).ok();
        let mut fallback = None;
        let processes = walk(
            shell,
            stop,
            &mut buf,
            |pid, parent, buf| {
                let (ppid, mut proc) = read(&format!("/proc/{pid}/stat"), buf, 4096)
                    .and_then(|s| stat(&s, hz, uptime))?;
                if proc.pid != pid || parent.is_some_and(|expected| ppid != expected) {
                    return None;
                }
                if let Some(s) = read(&format!("/proc/{pid}/status"), buf, 8192) {
                    status_fields(&mut proc, &s);
                }
                if pid != shell {
                    if let Some(s) = read(&format!("/proc/{pid}/io"), buf, 1024) {
                        io_fields(&mut proc, &s);
                    }
                    if let Some(s) = read(&format!("/proc/{pid}/cmdline"), buf, 4096) {
                        proc.command = s
                            .trim_end_matches('\0')
                            .replace('\0', " ")
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(512)
                            .collect();
                    }
                }
                Some(proc)
            },
            |pid, threads, buf, left| {
                if let Some(ids) = children(pid, threads, buf, left) {
                    return ids;
                }
                let tree = fallback.get_or_insert_with(|| parents(stop, buf));
                let mut ids = tree.remove(&pid).unwrap_or_default();
                ids.truncate(*left);
                *left -= ids.len();
                ids
            },
        );
        Snapshot {
            sample: Sample {
                shell,
                memory,
                processes,
            },
            cwd,
        }
    }

    // Separate the bounded traversal from /proc access. Parent IDs must
    // still agree when a child is loaded, since a PID may have been reused.
    pub(crate) fn walk(
        shell: u32,
        stop: &dyn Fn() -> bool,
        buf: &mut Vec<u8>,
        mut load: impl FnMut(u32, Option<u32>, &mut Vec<u8>) -> Option<Process>,
        mut children: impl FnMut(u32, u32, &mut Vec<u8>, &mut usize) -> Vec<u32>,
    ) -> Vec<Process> {
        let mut found = vec![];
        let mut pending = vec![(shell, 0, 0u8)];
        let mut seen = HashSet::new();
        let mut left = PROCESSES - 1;
        while let Some((pid, parent, depth)) = pending.pop() {
            if stop() {
                break;
            }
            if !seen.insert(pid) {
                continue;
            }
            let Some(mut proc) = load(pid, (depth > 0).then_some(parent), buf) else {
                continue;
            };
            proc.depth = depth;
            if depth < DEPTH && left > 0 {
                let mut kids = children(pid, proc.threads, buf, &mut left);
                kids.sort_unstable();
                pending.extend(kids.into_iter().rev().map(|id| (id, pid, depth + 1)));
            }
            found.push(proc);
        }
        found
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn stat_splits_after_the_last_parenthesis_and_adds_both_tick_fields() {
            let (ppid, p) = stat(
                "123 (cc) 3\n) S 65 89 0 0 0 0 0 0 0 0 13 5 0 0 0 0 11 0 412 0",
                100,
                5000,
            )
            .unwrap();
            assert_eq!((p.pid, ppid, p.group, p.state), (123, 65, 89, 'S'));
            assert_eq!(
                (p.start, p.age_ms, p.cpu_ms, p.threads),
                (412, 880, 180, 11)
            );
            assert_eq!(p.name, "cc) 3");
            assert!(stat("123 (bad) S 2 3", 100, 0).is_none());
            assert_eq!(
                field("VmRSS: \t1092 kB\nVmHWM: 2376 kB\n", "VmHWM:"),
                Some(2376)
            );
        }
        #[test]
        fn samples_only_the_requested_tree_and_checks_for_cancellation() {
            let pid = std::process::id();
            let snap = tree(pid, &|| false);
            assert_eq!(snap.sample.shell, pid);
            assert_eq!(snap.sample.processes[0].pid, pid);
            assert!(snap.sample.processes[0].rss > 0);
            assert!(tree(pid, &|| true).sample.processes.is_empty());
        }
    }
}
