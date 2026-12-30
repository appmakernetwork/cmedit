//! Ask the multiplexer or terminal around the editor for another pane with
//! a shell in it. The innermost one wins: tmux inside kitty splits tmux.
use crate::{editor::Editor, jobs::Worker, platform::process};
use std::{
    env,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

struct Host {
    name: &'static str,
    program: &'static str,
    args: Vec<OsString>,
    /// The host gives no answer, so a refusal cannot be reported.
    silent: bool,
}

fn joined(before: &str, dir: &Path) -> OsString {
    let mut s = OsString::from(before);
    s.push(dir);
    s
}
/// tmux expands formats in the directory, and `#(...)` would run a command.
/// Windows Terminal separates its commands with semicolons.
fn escaped(dir: &Path, from: &str, to: &str) -> OsString {
    dir.to_str()
        .map_or_else(|| dir.into(), |s| s.replace(from, to).into())
}

fn host(var: impl Fn(&str) -> bool, dir: &Path) -> Option<Host> {
    let new = |name, program, args: &[&OsStr]| {
        Some(Host {
            name,
            program,
            args: args.iter().map(|&s| s.to_owned()).collect(),
            silent: false,
        })
    };
    let s = OsStr::new;
    if var("TMUX") {
        let dir = escaped(dir, "#", "##");
        new("tmux", "tmux", &[s("split-window"), s("-v"), s("-c"), &dir])
    } else if var("ZELLIJ") {
        new(
            "zellij",
            "zellij",
            &[
                s("action"),
                s("new-pane"),
                s("--direction"),
                s("down"),
                s("--cwd"),
                dir.as_os_str(),
            ],
        )
    } else if var("WEZTERM_PANE") {
        new(
            "WezTerm",
            "wezterm",
            &[
                s("cli"),
                s("split-pane"),
                s("--bottom"),
                s("--cwd"),
                dir.as_os_str(),
            ],
        )
    } else if var("KITTY_WINDOW_ID") {
        new(
            "kitty",
            "kitty",
            &[
                s("@"),
                s("launch"),
                s("--location=hsplit"),
                &joined("--cwd=", dir),
            ],
        )
        .map(|mut h| {
            // Without a socket kitty would answer on the terminal, where
            // the editor is reading keys.
            if !var("KITTY_LISTEN_ON") {
                h.args.insert(2, "--no-response".into());
                h.silent = true;
            }
            h
        })
    } else if var("WT_SESSION") {
        let dir = escaped(dir, ";", "\\;");
        new(
            "Windows Terminal",
            if cfg!(windows) { "wt" } else { "wt.exe" },
            &[s("-w"), s("0"), s("split-pane"), s("-H"), s("-d"), &dir],
        )
    } else {
        None
    }
}
fn present(name: &str) -> bool {
    env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// A native window has no terminal around it, whatever it inherited.
pub(super) fn name(native: bool) -> Option<&'static str> {
    if native {
        return None;
    }
    host(present, Path::new("/")).map(|h| h.name)
}

pub(super) fn start(e: &mut Editor, dir: PathBuf, worker: &mut Worker<String>) {
    if worker.running() {
        return;
    }
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    let Some(h) = e.split_host.and_then(|_| host(present, &dir)) else {
        e.status =
            "No host to split: run cmedit inside tmux, zellij, WezTerm, kitty or Windows Terminal"
                .into();
        return;
    };
    e.status = format!("Opening a {} pane…", h.name);
    worker.start(move |stop, tx| {
        let mut cmd = Command::new(h.program);
        cmd.args(&h.args).current_dir(&dir);
        let name = h.name;
        let deadline = Instant::now() + Duration::from_secs(5);
        let note = match process::capture(&mut cmd, &[], deadline, 65536, &stop) {
            Ok(out) if out.status.success() && h.silent => {
                format!("Asked {name} for a pane (it needs allow_remote_control)")
            }
            Ok(out) if out.status.success() => {
                format!("Opened a {name} pane in {}", dir.display())
            }
            Ok(out) => {
                let why = String::from_utf8_lossy(&out.stderr);
                let why: String = why
                    .trim()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                let code = out.status.code().map_or("signal".into(), |n| n.to_string());
                format!("{name} split failed ({code}): {why}")
            }
            Err(_) if Instant::now() >= deadline => format!("{name} did not answer"),
            Err(err) => format!("{name}: {err}"),
        };
        let _ = tx.send(note);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(vars: &[&str], dir: &str) -> Option<(&'static str, Vec<String>)> {
        let h = host(|v| vars.contains(&v), Path::new(dir))?;
        let args = h.args.iter().map(|s| s.to_str().unwrap().into());
        Some((h.program, args.collect()))
    }
    #[test]
    fn the_innermost_host_splits_in_the_literal_directory() {
        let all = ["KITTY_WINDOW_ID", "WT_SESSION", "ZELLIJ", "TMUX"];
        let (program, a) = args(&all, "/w/#(touch x)").unwrap();
        assert_eq!(
            (program, a.last().unwrap().as_str()),
            ("tmux", "/w/##(touch x)")
        );
        let (program, a) = args(&all[..3], "/w/a b").unwrap();
        assert_eq!((program, a.last().unwrap().as_str()), ("zellij", "/w/a b"));
        let (program, a) = args(&all[..2], "/w/a b").unwrap();
        assert_eq!(program, "kitty");
        assert_eq!(
            a[2..],
            ["--no-response", "--location=hsplit", "--cwd=/w/a b"]
        );
        let (_, a) = args(&["KITTY_WINDOW_ID", "KITTY_LISTEN_ON"], "/w").unwrap();
        assert_eq!(a, ["@", "launch", "--location=hsplit", "--cwd=/w"]);
        assert_eq!(args(&["WT_SESSION"], "/a;b").unwrap().1[5], "/a\\;b");
        assert!(args(&[], "/w").is_none());
    }
}
