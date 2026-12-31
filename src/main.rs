use cmedit::{app, config::Config, file};
use std::{
    env,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

const HELP: &str = include_str!("help.txt");

#[cfg(unix)]
unsafe extern "C" {
    fn cm_startup_memory();
    fn cm_display_memory();
}

fn run() -> Result<(), String> {
    if cmedit::platform::control::client()? {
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
                    print!("{HELP}");
                    return Ok(());
                }
                "--version" | "-v" => {
                    println!("CMeDit {}", env!("CARGO_PKG_VERSION"));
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
            if let Some(description) = file::convert_to(&path, sheet, &mut out)
                .map_err(|e| format!("{}: {e}", path.display()))?
            {
                eprintln!("{} → {description}", path.display());
            }
        }
        return out.flush().map_err(|e| e.to_string());
    }
    if !gui && !io::stdin().is_terminal() {
        return Err("Interactive editing requires a terminal on stdin".into());
    }
    // SAFETY: argument handling is single-threaded. Only interactive
    // sessions reach this point, before starting the display or workers.
    #[cfg(unix)]
    unsafe {
        cm_display_memory();
    }
    app::run_display(cfg, &paths, stats, gui).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    // SAFETY: configure the allocator before any threads can start.
    #[cfg(unix)]
    unsafe {
        cm_startup_memory();
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cmedit: {e}");
            ExitCode::FAILURE
        }
    }
}
