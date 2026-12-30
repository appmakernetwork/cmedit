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
        Self::for_document(e, e.doc())
    }
    fn for_document(e: &Editor, d: &crate::document::Document) -> Option<Self> {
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
    detection: Worker<Discovery>,
    checking: bool,
}
fn installed(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && process::executable(&m))
}
fn executable(path: &Path) -> bool {
    if !installed(path) {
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
/// Yarn Plug'n'Play has no node_modules/.bin. Its loader stands in for the
/// tool, which `node` then starts through PNP.
fn is_pnp(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == PNP_FILE)
}
const PNP_FILE: &str = ".pnp.cjs";
/// Exit status when the workspace itself does not depend on the tool.
const PNP_MISSING: i32 = 87;
const PNP: &str = r#"
const path=require('path'),fs=require('fs'),mod=require('module');
const {pathToFileURL}=require('url');
const file=process.argv[1],tool=process.argv[2],root=path.dirname(file)+path.sep;
const pnp=require(file);pnp.setup();
const loader=path.join(root,'.pnp.loader.mjs');
if(mod.register&&fs.existsSync(loader))mod.register(pathToFileURL(loader));
let pkg;
try{pkg=pnp.resolveRequest(tool+'/package.json',root)}catch(e){process.exit(87)}
let bin=require(pkg).bin;if(typeof bin!=='string')bin=bin[tool];
const main=path.join(path.dirname(pkg),bin);
process.argv=[process.argv[0],main,...process.argv.slice(3)];
if(main.endsWith('.mjs'))import(pathToFileURL(main).href);else require(main);
"#;
/// Reads the loader's package list. Nothing from the workspace runs here.
fn pnp(root: &Path, name: &str, paths: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let loader = root.join(PNP_FILE);
    if !loader.is_file() || on_path("node", paths).is_none() {
        return None;
    }
    let quoted = format!("\"{name}\"");
    let listed = [&loader, &root.join(".pnp.data.json")]
        .into_iter()
        .any(|file| {
            let mut text = Vec::new();
            File::open(file)
                .and_then(|f| f.take(32 << 20).read_to_end(&mut text))
                .is_ok_and(|_| String::from_utf8_lossy(&text).contains(&quoted))
        });
    listed.then_some(loader)
}
fn on_path(name: &str, paths: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    env::split_paths(paths?)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| installed(p))
}
fn detect(tool: Tool, root: &Path, local: bool) -> Option<PathBuf> {
    detect_in(tool, root, local, env::var_os("PATH").as_deref())
        .filter(|p| is_pnp(p) || executable(p))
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
        if installed(&bin) {
            return Some(bin);
        }
        if let Some(loader) = pnp(root, name, paths) {
            return Some(loader);
        }
    }
    on_path(name, paths)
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
struct Discovery {
    found: [Option<bool>; 6],
    versions: [Option<String>; 6],
}
/// Limit --version to installed PATH tools outside the workspace. Never
/// run local packages, package-manager shims or a shell to fill a label.
fn versions(
    root: &Path,
    local: bool,
    paths: Option<&std::ffi::OsStr>,
    found: [Option<bool>; 6],
    stop: &Cancellation,
) -> Option<Discovery> {
    let mut versions = std::array::from_fn(|_| None);
    let deadline = Instant::now() + Duration::from_secs(3);
    let root = root.canonicalize().ok()?;
    for tool in TOOLS {
        if stop.stopped() {
            return None;
        }
        if Instant::now() >= deadline {
            break;
        }
        let Some(file) = detect_in(tool, &root, local, paths) else {
            continue;
        };
        let Ok(real) = file.canonicalize() else {
            continue;
        };
        if file.starts_with(&root) || real.starts_with(&root) || !executable(&real) {
            continue;
        }
        let mut cmd = Command::new(&real);
        cmd.arg("--version")
            .current_dir(real.parent()?)
            .env("NO_COLOR", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("npm_config_offline", "true")
            .env("COREPACK_ENABLE_NETWORK", "0");
        let Ok(out) = process::filter_output(
            &mut cmd,
            &[],
            deadline.min(Instant::now() + Duration::from_millis(750)),
            8192,
            stop,
        ) else {
            continue;
        };
        if out.status.success() {
            let data = if out.stdout.is_empty() {
                out.stderr
            } else {
                out.stdout
            };
            let line = String::from_utf8_lossy(&data);
            let text: String = line
                .lines()
                .next()
                .unwrap_or_default()
                .trim()
                .chars()
                .filter(|&c| !c.is_control() && !crate::width::invisible(c))
                .take(96)
                .collect();
            if !text.is_empty() {
                versions[tool as usize] = Some(text);
            }
        }
    }
    Some(Discovery { found, versions })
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
        let zipped = is_pnp(&exe);
        let mut cmd = if zipped {
            let paths = env::var_os("PATH");
            let Some(node) = on_path("node", paths.as_deref()) else {
                continue;
            };
            let mut cmd = Command::new(node);
            cmd.arg("-e").arg(PNP).arg(exe).arg(tool.name());
            cmd
        } else {
            Command::new(exe)
        };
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
            if zipped && out.status.code() == Some(PNP_MISSING) {
                tools[tool as usize] = Some(false);
                continue;
            }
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
        // Keep the metadata pass separate from bounded version probes.
        // A listed tool is not automatically eligible for execution.
        if e.settings.is_some() && !self.checking {
            self.checking = true;
            e.issues.tools = [None; 6];
            e.issues.versions = Default::default();
            let root = e.root.clone();
            let local = e.config.lint_local;
            let enabled = e.config.lint;
            self.detection.start(move |stop, tx| {
                let paths = env::var_os("PATH");
                if let Some(found) = discover(&root, local, paths.as_deref(), &stop) {
                    let _ = tx.send(Discovery {
                        found,
                        versions: Default::default(),
                    });
                    if enabled
                        && let Some(info) = versions(&root, local, paths.as_deref(), found, &stop)
                    {
                        let _ = tx.send(info);
                    }
                }
            });
        }
        if e.settings.is_none() && self.checking {
            self.checking = false;
            self.detection.cancel();
        }
        while let Some(info) = self.detection.receive() {
            e.issues.tools = info.found;
            e.issues.versions = info.versions;
            changed = e.settings.is_some()
        }
        // Take a completed response before cancelling on tab switch.
        // Running jobs are still cancelled immediately on a new version.
        let ready = self.worker.receive();
        if !e.config.lint {
            e.issues.clear_parked();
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
        if let Some((v, items, available)) = ready {
            if Some(&v) != self.active.as_ref() {
                if let Some(d) = e.docs.iter().find(|d| d.id == v.id)
                    && Version::for_document(e, d).as_ref() == Some(&v)
                {
                    e.issues.park(v.id, v.revision, v.path, items);
                }
                return changed;
            }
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
