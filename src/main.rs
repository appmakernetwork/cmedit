use cmedit_rs::{app, config::Config, file};
use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

const HELP: &str = "CMeDit Rust — modeless terminal editor

Usage: cmedit-rs [OPTIONS] [+LINE] [FILE ...]

  -h, --help                 Show this help
  -v, --version              Show the Rust port version
  -t, --tab-width N          Tab width in cells (1–16, default 4)
      --tabs / --spaces      Insert tabs (default) or spaces
      --theme NAME           Set the colour theme (default auto)
      --line-numbers         Show line numbers
      --no-line-numbers      Hide line numbers
      --no-auto-indent       Do not copy indentation on Enter
      --wrap                 Start with word wrap on
      --gui                  Open a native Linux window (Wayland or X11)
      --prose / --no-prose   Enable or disable proportional text and Markdown
      --text-font NAME       builtin, system, or a font family for graphical text
      --text-render MODE     terminal (default) or kitty for graphical rows
      --readonly             Open read-only
      --restore              Reopen the previous session
      --no-journal           Disable recovery files and recovery prompts
      --convert              Print document text to stdout
      --sheet N              Export workbook sheet N as CSV (default 1)
      --nested               Start a separate editor inside the panel
  -w, --wait                 In the panel, wait for the file tab to close
      --stats-on-exit        Report frames, bytes and graphics transport
      --                     Treat remaining arguments as paths

Ctrl+S Save   Ctrl+Shift+S Save As   Ctrl+O Open   Ctrl+N New
Ctrl+Z Undo   Ctrl+Y Redo   Ctrl+X/C/V Cut/Copy/Paste   Ctrl+A Select all
Ctrl+G Go to line   Alt+L Line numbers   Alt+Z Wrap   Ctrl+D Duplicate
Alt+Up/Down Move lines   Alt+J Join   Ctrl+Shift+K Delete lines
Ctrl+` Terminal   Ctrl+Shift+` New terminal   Shift+F9 Terminal activity
Alt+, / Alt+. Switch file   Ctrl+W Close   Ctrl+Q Quit

Set pdf-view or docx-view to auto, page or reflow. Use pdf-fit = page|width
and pdf-drag = zoom|select for the page layout and mouse tool.
Set svg-view = picture (default) or source to choose how SVG files open.
The terminal panel supports terminal-shell, terminal-height (30%),
terminal-scrollback (10000), terminal-integration (on), terminal-key
(ctrl+`, alt+`, ctrl+shift+t, F12 or Shift+F5) and terminal-notify-after
(seconds, default 10). Set terminal-shell to an empty value to use $SHELL.
Settings are read from $XDG_CONFIG_HOME/cmedit-rs/config or ~/.config/cmedit-rs/config.";

fn run() -> Result<(), String> {
    if cmedit_rs::platform::control::client()? {
        return Ok(());
    }
    let mut cfg = Config::default();
    match app::read_config() {
        Ok(s) => {
            for msg in cfg.apply(&s) {
                eprintln!("config: {msg}")
            }
        }
        Err(err) => eprintln!("Cannot read settings: {err}"),
    }
    let mut args = env::args_os().skip(1);
    let mut paths = Vec::new();
    let mut sheet = 1usize;
    let mut gui = false;
    let (mut flags, mut convert, mut stats, mut line) = (true, false, false, 0usize);
    while let Some(arg) = args.next() {
        if flags && let Some(s) = arg.to_str() {
            match s {
                "--help" | "-h" => {
                    println!("{HELP}");
                    return Ok(());
                }
                "--version" | "-v" => {
                    println!("CMeDit Rust {}", env!("CARGO_PKG_VERSION"));
                    return Ok(());
                }
                "-t" | "--tab-width" => cfg.set(
                    "tab-width",
                    &args.next().ok_or("Expected a tab width")?.to_string_lossy(),
                )?,
                "--theme" => cfg.set(
                    "theme",
                    &args.next().ok_or("Expected a theme")?.to_string_lossy(),
                )?,
                "--tabs" => cfg.spaces = false,
                "--spaces" => cfg.spaces = true,
                "--line-numbers" => cfg.numbers = true,
                "--no-line-numbers" => cfg.numbers = false,
                "--no-auto-indent" => cfg.auto_indent = false,
                "--wrap" => cfg.wrap = true,
                "--gui" => gui = true,
                "--prose" => {
                    cfg.prose = true;
                    cfg.graphics = true;
                }
                "--no-prose" => cfg.prose = false,
                "--text-font" => cfg.set(
                    "text-font",
                    &args.next().ok_or("Expected a font name")?.to_string_lossy(),
                )?,
                _ if s.starts_with("--text-font=") => {
                    cfg.set("text-font", &s["--text-font=".len()..])?
                }
                "--text-render" => cfg.set(
                    "text-render",
                    &args
                        .next()
                        .ok_or("Expected terminal or kitty")?
                        .to_string_lossy(),
                )?,
                _ if s.starts_with("--text-render=") => {
                    cfg.set("text-render", &s["--text-render=".len()..])?
                }
                "--readonly" => cfg.readonly = true,
                "--restore" => cfg.restore = true,
                "--no-journal" => cfg.journal = false,
                "--stats-on-exit" => stats = true,
                "--convert" => convert = true,
                "--sheet" => {
                    sheet = args
                        .next()
                        .and_then(|s| s.to_str()?.parse().ok())
                        .filter(|&i| i > 0)
                        .ok_or("Expected a positive sheet number")?
                }
                "--nested" | "--wait" | "-w" => {}
                "--" => flags = false,
                _ if s.starts_with('-') => return Err(format!("Unknown option {s}. Try --help.")),
                _ if s.starts_with('+') && s[1..].parse::<usize>().is_ok() => {
                    line = s[1..].parse().unwrap()
                }
                _ => {
                    paths.push((PathBuf::from(arg), line));
                    line = 0
                }
            }
        } else {
            paths.push((PathBuf::from(arg), line));
            line = 0
        }
    }
    if convert || !gui && !io::stdout().is_terminal() {
        if paths.is_empty() {
            return Err("Expected a file to convert or an interactive terminal".into());
        }
        let mut out = io::BufWriter::new(io::stdout().lock());
        for (path, _) in paths {
            let mut d = file::open_view(&path, true, false)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if d.image.is_some() {
                return Err(format!("{}: images have no text to export", path.display()));
            }
            if let Some(r) = d.reader.as_mut() {
                if r.sheet() {
                    if sheet > r.parts.len() {
                        return Err(format!("Sheet {sheet} is out of range"));
                    }
                    r.current = sheet - 1;
                }
                eprintln!("{} → {} text", path.display(), r.kind.name());
                if let Some(note) = r.formula_note() {
                    eprintln!("{note}")
                }
                d.buffer = r.export();
            }
            if d.stamp.is_none() {
                return Err(format!("{}: no such file", path.display()));
            }
            for chunk in d.buffer.chunks() {
                out.write_all(chunk.as_bytes()).map_err(|e| e.to_string())?
            }
            if d.format.final_newline {
                writeln!(out).map_err(|e| e.to_string())?
            }
        }
        return out.flush().map_err(|e| e.to_string());
    }
    if !gui && !io::stdin().is_terminal() {
        return Err("Interactive editing requires a terminal on stdin".into());
    }
    app::run_display(cfg, &paths, stats, gui).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cmedit-rs: {e}");
            ExitCode::FAILURE
        }
    }
}
