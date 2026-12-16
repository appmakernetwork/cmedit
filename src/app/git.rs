//! Automatic, read-only folder badges. Do not inherit a selected repository,
//! prompt, contact a remote, run hooks, or invoke repository-defined filters.
//! A malformed or incomplete configuration response suppresses the badges.
use crate::{
    editor::Editor,
    folder::git::Marks,
    jobs::{Cancellation, Worker},
    platform::process,
};
use std::{
    collections::BTreeSet,
    env,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, Instant, SystemTime},
};

const LIMIT: usize = 16 * 1024 * 1024;
#[derive(Default)]
struct Answer {
    #[cfg(all(test, target_os = "linux"))]
    prefix: Vec<u8>,
    marks: Marks,
    index: Option<(PathBuf, Option<SystemTime>)>,
}
#[derive(Default)]
pub(super) struct Driver {
    job: Worker<Answer>,
    current: Option<(u64, u64)>,
    check: Option<Instant>,
    index: Option<(PathBuf, Option<SystemTime>)>,
}
fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}
impl Driver {
    pub fn running(&self) -> bool {
        self.job.running()
    }
    pub fn invalidate(&mut self) {
        self.current = None;
        self.index = None;
        self.job.cancel();
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let Some(f) = e.doc().folder.as_ref().filter(|_| e.config.folder_git) else {
            if self.current.is_some() {
                self.invalidate()
            }
            return false;
        };
        // Changes in search rank do not change the directory on disk.
        let key = (
            e.doc().id,
            f.search.as_ref().map_or(f.revision, |s| s.generation),
        );
        let mut changed = self.current != Some(key);
        if !changed && !self.running() && self.check.is_none_or(|t| Instant::now() >= t) {
            self.check = Some(Instant::now() + Duration::from_secs(1));
            changed = self
                .index
                .as_ref()
                .is_some_and(|(path, time)| modified(path) != *time);
        }
        if changed {
            self.current = Some(key);
            self.index = None;
            let dir = f.dir.clone();
            self.job.start(move |stop, tx| {
                let answer = status(&dir, &stop).unwrap_or_default();
                if !stop.stopped() {
                    let _ = tx.send(answer);
                }
            })
        }
        if let Some(answer) = self.job.receive() {
            self.index = answer.index;
            self.check = Some(Instant::now() + Duration::from_secs(1));
            let f = e.doc_mut().folder.as_mut().unwrap();
            if f.git != answer.marks {
                f.git = answer.marks;
                return true;
            }
        }
        false
    }
}
fn filters(output: &[u8]) -> Option<BTreeSet<&str>> {
    let mut names = BTreeSet::new();
    // NUL-separated scope and name pairs. An unknown or partial scope
    // must never make a repository-controlled driver look user-owned.
    let mut fields = output.split_inclusive(|v| *v == 0);
    while let Some(scope) = fields.next() {
        let scope = scope.strip_suffix(&[0])?;
        let key = fields
            .next()?
            .strip_suffix(&[0])?
            .strip_prefix(b"filter.")?;
        match scope {
            b"global" | b"system" => continue,
            b"local" | b"worktree" | b"command" => {}
            _ => return None,
        }
        let dot = key.iter().rposition(|c| *c == b'.')?;
        let name = &key[..dot];
        if name.is_empty()
            || name.len() > 256
            || !name
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"._+@/-".contains(b))
        {
            return None;
        }
        names.insert(std::str::from_utf8(name).ok()?);
        if names.len() > 64 {
            return None;
        }
    }
    Some(names)
}
fn git_path(root: &Path) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .filter(|p| p.is_absolute())
        .find_map(|d| {
            let file = d
                .join(if cfg!(windows) { "git.exe" } else { "git" })
                .canonicalize()
                .ok()?;
            let metadata = file.metadata().ok()?;
            (metadata.is_file() && process::executable(&metadata) && !file.starts_with(root))
                .then_some(file)
        })
}
fn safe_command(exe: &Path, dir: &Path) -> Command {
    let mut c = Command::new(exe);
    c.current_dir(dir).env_clear();
    for name in [
        "PATH",
        "HOME",
        "XDG_CONFIG_HOME",
        "LANG",
        "SystemRoot",
        "USERPROFILE",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
    ] {
        if let Some(v) = env::var_os(name) {
            c.env(name, v);
        }
    }
    c.envs([
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_ALLOW_PROTOCOL", "cmedit-none"),
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("MALLOC_ARENA_MAX", "2"),
    ]);
    c.args(["--no-pager", "--no-optional-locks"]);
    for value in [
        "core.fsmonitor=",
        "core.quotePath=false",
        "safe.bareRepository=explicit",
        "submodule.recurse=false",
        "status.submoduleSummary=false",
        "core.packedGitWindowSize=32m",
        "core.packedGitLimit=256m",
        "core.untrackedCache=false",
        "protocol.allow=never",
    ] {
        c.args(["-c", value]);
    }
    if cfg!(unix) {
        c.args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.attributesFile=/dev/null",
        ]);
    }
    c
}
fn status_command(executable: &Path, dir: &Path, names: BTreeSet<&str>) -> Command {
    let mut cmd = safe_command(executable, dir);
    for name in names {
        for suffix in ["clean=", "smudge=", "process=", "required=false"] {
            cmd.arg("-c").arg(format!("filter.{name}.{suffix}"));
        }
    }
    cmd.args([
        "status",
        "--porcelain=v1",
        "-z",
        "--ignored=matching",
        "--untracked-files=normal",
        "--ignore-submodules=all",
        "--no-renames",
        "--",
        ".",
    ]);
    cmd
}
fn status(dir: &Path, stop: &Cancellation) -> Option<Answer> {
    let root = dir.ancestors().take(257).find(|p| {
        !stop.stopped()
            && p.join(".git")
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() || m.is_file())
    })?;
    let executable = git_path(root)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let run = |cmd: &mut Command, limit: usize| -> Option<Output> {
        #[cfg(all(test, target_os = "linux"))]
        original_badge_driver::isolate(cmd);
        process::status_output(cmd, deadline, limit, stop).ok()
    };
    let repo = run(
        safe_command(&executable, dir).args(["rev-parse", "--show-prefix", "--absolute-git-dir"]),
        65536,
    )?;
    if !repo.status.success() {
        return None;
    }
    let mut lines = repo.stdout.strip_suffix(b"\n")?.split(|b| *b == b'\n');
    let prefix = lines.next()?;
    let gitdir = Path::new(std::str::from_utf8(lines.next()?).ok()?);
    if lines.next().is_some() || !gitdir.is_absolute() {
        return None;
    }
    let index = gitdir.join("index");
    let stamp = modified(&index);
    // Use only names: no quoting, no interpretation of arbitrary values.
    let config = run(
        safe_command(&executable, dir).args([
            "config",
            "-z",
            "--show-scope",
            "--name-only",
            "--includes",
            "--get-regexp",
            r"^filter\.",
        ]),
        1024 * 1024,
    )?;
    let names = match config.status.code() {
        Some(0) => filters(&config.stdout)?,
        Some(1) if config.stdout.is_empty() && config.stderr.is_empty() => BTreeSet::new(),
        _ => return None,
    };
    let status = run(&mut status_command(&executable, dir, names), LIMIT)?;
    if !status.status.success() || stop.stopped() {
        return None;
    }
    Some(Answer {
        #[cfg(all(test, target_os = "linux"))]
        prefix: prefix.into(),
        marks: Marks::parse(prefix, &status.stdout),
        index: Some((index, stamp)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_unrepresentable_and_excess_filter_names_fail_closed() {
        assert_eq!(
            filters(b"local\0filter.lfs.process\0local\0filter.my-project.v2.clean\0local\0filter.lfs.required\0")
                .unwrap(),
            BTreeSet::from(["lfs", "my-project.v2"])
        );
        for bad in [
            b"local\0filter.bad name.clean\0".as_slice(),
            b"local\0filter.\xff.clean\0",
            b"local\0filter.foo.clean",
            b"local\0filter..clean\0",
            b"local\0filter.bad\nvalue.clean\0",
            b"local\0filter.unrecognized\0",
        ] {
            assert!(filters(bad).is_none());
        }
        let many: String = (0..65)
            .map(|i| format!("local\0filter.f{i}.clean\0"))
            .collect();
        assert!(filters(many.as_bytes()).is_none());
    }
}

#[cfg(test)]
#[path = "../../tests/original/badge_driver.rs"]
pub(crate) mod original_badge_driver;
