//! One replaceable diagnostic pass. A new revision cancels the previous
//! process immediately. Saves bypass the edit-time debounce and rate floor.
use crate::{
    buffer::Buffer,
    document::Stamp,
    editor::Editor,
    jobs::{Cancellation, Worker},
    lint::{self, Diagnostic, TOOLS, Tool},
    platform::process,
};
use std::{
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const DEBOUNCE: Duration = Duration::from_millis(500);
const MIN_INTERVAL: Duration = Duration::from_secs(2);
const PER_TOOL: Duration = Duration::from_secs(10);
const PASS: Duration = Duration::from_secs(20);
const MAX_INPUT: usize = 16 * 1024 * 1024;

#[derive(PartialEq, Eq, Clone)]
struct Version {
    id: u64,
    revision: u64,
    stamp: Option<Stamp>,
    path: PathBuf,
    cwd: PathBuf,
    enabled: [bool; 6],
    local: bool,
}
impl Version {
    fn applies(&self, tool: Tool, on_save: bool, tools: &[Option<bool>; 6]) -> bool {
        self.enabled[tool as usize]
            && tool.matches(&self.path)
            && (tool != Tool::Pyright || on_save)
            && (tool != Tool::Flake8 || tools[Tool::Ruff as usize] != Some(true))
    }
    fn get(e: &Editor) -> Option<Self> {
        let d = e.doc();
        if !e.config.lint
            || d.table.is_some()
            || d.reader.is_some()
            || d.image.is_some()
            || d.pager.is_some()
            || d.buffer.bytes() > MAX_INPUT
        {
            return None;
        }
        let path = d.path.as_ref()?;
        if path.to_str().is_some_and(|p| p.starts_with("cmedit://")) {
            return None;
        }
        let enabled = e.config.lint_tools;
        if !TOOLS
            .iter()
            .any(|&tool| enabled[tool as usize] && tool.matches(path))
        {
            return None;
        }
        let root = e
            .explorer
            .panel
            .as_ref()
            .map(|t| &t.root)
            .filter(|root| path.starts_with(root));
        let cwd = root
            .cloned()
            .or_else(|| path.parent().map(Path::to_owned))?;
        Some(Self {
            id: d.id,
            revision: d.revision,
            stamp: d.stamp,
            path: path.clone(),
            cwd,
            enabled,
            local: e.config.lint_local,
        })
    }
}
#[derive(Default)]
pub(super) struct Lint {
    active: Option<Version>,
    started: Option<Instant>,
    due: Option<Instant>,
    pub saved: Option<u64>,
    worker: Worker<(Version, Vec<Diagnostic>, [Option<bool>; 6])>,
    detection: Worker<[Option<bool>; 6]>,
    checking: bool,
}
fn executable(path: &Path) -> bool {
    let Ok(m) = fs::metadata(path) else {
        return false;
    };
    if !m.is_file() || !process::executable(&m) {
        return false;
    }
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let mut bytes = [0; 4096];
    File::open(&real)
        .and_then(|mut f| f.read(&mut bytes))
        .is_ok_and(|n| !lint::may_fetch(&real, &bytes[..n]))
}
fn detect(tool: Tool, root: &Path, local: bool) -> Option<PathBuf> {
    detect_in(tool, root, local, env::var_os("PATH").as_deref())
}
fn detect_in(
    tool: Tool,
    root: &Path,
    local: bool,
    paths: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let name = tool.name();
    if local && matches!(tool, Tool::Eslint | Tool::Stylelint) {
        let bin = root.join("node_modules/.bin").join(name);
        if executable(&bin) {
            return Some(bin);
        }
    }
    env::split_paths(paths?)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| executable(p))
}
fn discover(
    root: &Path,
    local: bool,
    paths: Option<&std::ffi::OsStr>,
    stop: &Cancellation,
) -> Option<[Option<bool>; 6]> {
    let mut found = [None; 6];
    for tool in TOOLS {
        if stop.stopped() {
            return None;
        }
        found[tool as usize] = Some(detect_in(tool, root, local, paths).is_some())
    }
    Some(found)
}
fn args(cmd: &mut Command, tool: Tool, path: &Path) {
    use Tool::*;
    match tool {
        Ruff => cmd
            .args([
                "check",
                "--output-format",
                "concise",
                "--force-exclude",
                "--stdin-filename",
            ])
            .arg(path)
            .arg("-"),
        Flake8 => cmd.arg("--stdin-display-name").arg(path).arg("-"),
        Eslint => cmd
            .args([
                "--format",
                "stylish",
                "--no-color",
                "--stdin",
                "--stdin-filename",
            ])
            .arg(path),
        Stylelint => cmd
            .args(["--stdin", "--stdin-filename"])
            .arg(path)
            .args(["--formatter", "unix"]),
        Pyright => cmd.arg(path),
        Shellcheck => cmd.args(["--format", "gcc", "-"]),
        Terminal => unreachable!(),
    };
}
fn check(
    v: &Version,
    buffer: &Buffer,
    on_save: bool,
    stop: &Cancellation,
) -> (Vec<Diagnostic>, [Option<bool>; 6]) {
    let mut tools = [None; 6];
    let mut result = Vec::new();
    let deadline = Instant::now() + PASS;
    for tool in TOOLS {
        if stop.stopped() || Instant::now() >= deadline {
            break;
        }
        if !v.applies(tool, on_save, &tools) {
            continue;
        }
        let Some(exe) = detect(tool, &v.cwd, v.local) else {
            tools[tool as usize] = Some(false);
            continue;
        };
        tools[tool as usize] = Some(true);
        let mut cmd = Command::new(exe);
        cmd.current_dir(&v.cwd)
            .env("NO_COLOR", "1")
            .env("npm_config_offline", "true")
            .env("PYTHONDONTWRITEBYTECODE", "1");
        args(&mut cmd, tool, &v.path);
        let text = if tool == Tool::Pyright {
            Default::default()
        } else {
            buffer.text()
        };
        if let Ok(out) = process::capture(
            &mut cmd,
            text.as_bytes(),
            deadline.min(Instant::now() + PER_TOOL),
            4 * 1024 * 1024,
            stop,
        ) {
            let bytes = if out.stdout.is_empty() {
                out.stderr
            } else {
                out.stdout
            };
            result.extend(lint::parse(tool, &String::from_utf8_lossy(&bytes)))
        }
    }
    result.sort_by_key(|d| d.pos);
    result.truncate(lint::MAX_DIAGS);
    (result, tools)
}
impl Lint {
    pub fn running(&self) -> bool {
        self.worker.running() || self.detection.running()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let mut changed = false;
        // Settings discovery reads metadata and a short prefix only. Never
        // execute a package manager, installer or an unknown --version shim.
        if e.settings.is_some() && !self.checking {
            self.checking = true;
            let root = e.root.clone();
            let local = e.config.lint_local;
            self.detection.start(move |stop, tx| {
                if let Some(found) = discover(&root, local, env::var_os("PATH").as_deref(), &stop) {
                    let _ = tx.send(found);
                }
            });
        }
        if e.settings.is_none() {
            self.checking = false
        }
        if let Some(found) = self.detection.receive() {
            e.issues.tools = found;
            changed = e.settings.is_some()
        }
        let version = Version::get(e);
        let saved = self.saved.take() == Some(e.doc().id);
        let now = Instant::now();
        if self.active != version || saved {
            self.worker.cancel();
            self.active = version;
            self.due = self.active.as_ref().map(|_| {
                if saved {
                    now
                } else {
                    let when = now + DEBOUNCE;
                    self.started.map_or(when, |s| when.max(s + MIN_INTERVAL))
                }
            });
            if e.issues.attached.iter().any(|d| d.tool != Tool::Terminal) {
                e.attach_issues(vec![]);
                changed = true
            }
        }
        if self.due.is_some_and(|d| now >= d)
            && let Some(v) = self.active.clone()
        {
            self.started = Some(now);
            self.due = None;
            let buffer = e.doc().buffer.clone();
            self.worker.start(move |stop, tx| {
                let (items, availability) = check(&v, &buffer, saved, &stop);
                if !stop.stopped() {
                    let _ = tx.send((v, items, availability));
                }
            })
        }
        if let Some((v, items, available)) = self.worker.receive()
            && Some(&v) == self.active.as_ref()
        {
            for (known, found) in e.issues.tools.iter_mut().zip(available) {
                if found.is_some() {
                    *known = found
                }
            }
            e.attach_issues(items);
            changed = true
        }
        changed
    }
}

#[cfg(test)]
#[path = "../../tests/original/lint.rs"]
pub(crate) mod original_lint;
