//! The same rows drive config writing, keyboard choices, hit testing, and
//! display. File-related settings are staged until Save, so previewing a
//! change to recovery never unlinks an active journal.
use crate::{
    config::{Config, TerminalKey},
    input::{Button, Key, Nav},
};
use std::borrow::Cow;

mod layout;
pub use layout::Geometry;
pub(crate) use layout::Line;

#[derive(Clone, Copy)]
pub struct Row {
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub choices: &'static [&'static str],
    index: fn(&Config) -> usize,
}
impl Row {
    pub fn current(&self, cfg: &Config) -> usize {
        (self.index)(cfg).min(self.choices.len() - 1)
    }
    pub fn section(&self) -> Option<&'static str> {
        Some(match self.key {
            "tab-width" => "Editing",
            "theme" => "Display",
            "trim-trailing-whitespace" => "Files",
            "lint" => "Linting",
            "paged-view" => "Advanced",
            "terminal-shell" => "Terminal",
            _ => return None,
        })
    }
    pub fn toggle(&self) -> bool {
        self.choices == BOOL
    }
    /// User-facing labels are independent of config-file spellings.
    pub fn display(&self, index: usize) -> &'static str {
        match (self.key, self.choices[index]) {
            ("pdf-view" | "docx-view", "page") => "pages",
            ("pdf-fit", "page") => "fit page",
            ("pdf-fit", "width") => "fit width",
            ("pdf-drag", "select") => "selects text",
            ("pdf-drag", "zoom") => "zooms",
            ("folder-font", "fine") => "CMeDit Fine",
            ("folder-sort", "date") => "date modified",
            ("text-font", "builtin") => "CMeDit Mono",
            (_, value) => value,
        }
    }
    pub fn shown<'a>(&self, cfg: &'a Config) -> &'a str {
        if self.key == "text-font" && !self.choices.contains(&cfg.text_font.as_str()) {
            &cfg.text_font
        } else {
            self.display(self.current(cfg))
        }
    }
    /// Labels can show a nearby preset or "custom". Saving another row
    /// must leave the exact configured value intact.
    fn persisted<'a>(&self, cfg: &'a Config) -> Cow<'a, str> {
        match self.key {
            "terminal-shell" => cfg.terminal_shell.as_str().into(),
            "terminal-key" => cfg.terminal_key.spelling().into(),
            "terminal-height" => format!("{}%", cfg.terminal_height).into(),
            "terminal-scrollback" => cfg.terminal_scrollback.to_string().into(),
            "terminal-notify-after" => cfg.terminal_notify_after.to_string().into(),
            _ => self.value(cfg).into(),
        }
    }
    pub fn value<'a>(&self, cfg: &'a Config) -> &'a str {
        if self.key == "text-font" {
            &cfg.text_font
        } else {
            self.choices[self.current(cfg)]
        }
    }
}
const HEIGHTS: [usize; 5] = [20, 25, 30, 40, 50];
const HISTORY: [usize; 5] = [1000, 5000, 10000, 50000, 100000];
const NOTIFY: [usize; 6] = [0, 5, 10, 30, 60, 300];
const KEYS: [TerminalKey; 3] = [
    TerminalKey::Ctrl('`'),
    TerminalKey::Alt('`'),
    TerminalKey::Ctrl('\\'),
];
const SHELLS: [&str; 5] = ["", "bash", "zsh", "fish", "sh"];
fn nearest(values: &[usize], target: usize) -> usize {
    values
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| v.abs_diff(target))
        .map_or(0, |(i, _)| i)
}

const BOOL: &[&str] = &["off", "on"];
pub const THEMES: &[&str] = &crate::dialog::THEME_CHOICES;
const TABS: &[&str] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
];
macro_rules! toggle {
    ($key:literal,$label:literal,$help:literal,$field:ident) => {
        Row {
            key: $key,
            label: $label,
            help: $help,
            choices: BOOL,
            index: |c| usize::from(c.$field),
        }
    };
}
macro_rules! tool {
    ($name:literal,$help:literal,$tool:ident) => {
        Row {
            key: concat!("lint-", $name),
            label: $name,
            help: $help,
            choices: BOOL,
            index: |c| usize::from(c.lint_tools[crate::lint::Tool::$tool as usize]),
        }
    };
}
/// Standard settings in the same order as the reference editor.
pub const SPEC: &[Row] = &[
    Row {
        key: "tab-width",
        label: "Tab width",
        help: "Columns per tab stop, from 1 to 16.",
        choices: TABS,
        index: |c| c.tab_width.saturating_sub(1),
    },
    Row {
        key: "indent",
        label: "Indent with",
        help: "Choose what the Tab key inserts.",
        choices: &["tabs", "spaces"],
        index: |c| usize::from(c.spaces),
    },
    toggle!(
        "auto-indent",
        "Auto-indent",
        "Copy the previous line's indentation on Enter.",
        auto_indent
    ),
    Row {
        key: "theme",
        label: "Theme",
        help: "Auto follows a terminal that reports its background.",
        choices: THEMES,
        index: |c| THEMES.iter().position(|&v| v == c.theme).unwrap_or(0),
    },
    toggle!(
        "word-wrap",
        "Word wrap",
        "Wrap long lines to the available width. Alt+Z also toggles it.",
        wrap
    ),
    toggle!(
        "line-numbers",
        "Line numbers",
        "Show a line-number gutter at the left edge. Alt+L toggles it.",
        numbers
    ),
    toggle!(
        "whitespace",
        "Whitespace markers",
        "Show spaces and tabs in the text view.",
        whitespace
    ),
    toggle!(
        "scrollbar-vertical",
        "Vertical scroll bar",
        "Show a draggable bar along the right edge.",
        vertical_bar
    ),
    toggle!(
        "scrollbar-horizontal",
        "Horizontal scroll bar",
        "Show a bar below unwrapped text and tables.",
        horizontal_bar
    ),
    toggle!(
        "trim-trailing-whitespace",
        "Trim trailing whitespace",
        "Strip spaces and tabs at the end of each line on save.",
        trim
    ),
    toggle!(
        "final-newline",
        "Final newline",
        "Ensure saved files end in a newline.",
        final_newline
    ),
    toggle!(
        "freeze-header",
        "Freeze CSV header",
        "Pin the first record while scrolling through a table.",
        freeze
    ),
    toggle!(
        "journal",
        "Crash-recovery journal",
        "Store unsaved text and session snapshots in the local cache.",
        journal
    ),
    toggle!(
        "restore-session",
        "Restore session on start",
        "Reopen the previous session when started with no files.",
        restore
    ),
    Row {
        key: "svg-view",
        label: "Open SVG files as",
        help: "Open SVG files as pictures or source code. Alt+T switches views.",
        choices: &["source", "picture"],
        index: |c| usize::from(c.svg_picture),
    },
    Row {
        key: "pdf-view",
        label: "Open PDF files as",
        help: "Auto opens pages on a pixel terminal and reading view elsewhere.",
        choices: &["auto", "page", "reflow"],
        index: |c| c.pdf_view.index(),
    },
    Row {
        key: "pdf-fit",
        label: "Page view layout",
        help: "Fit a whole page or scroll a column of pages. W switches.",
        choices: &["page", "width"],
        index: |c| usize::from(c.page_width),
    },
    Row {
        key: "pdf-drag",
        label: "Dragging over a page",
        help: "Drag to zoom or select page text. S switches tools.",
        choices: &["zoom", "select"],
        index: |c| usize::from(c.page_select),
    },
    Row {
        key: "docx-view",
        label: "Open DOCX files as",
        help: "Choose page layout or reflowed text for Word documents.",
        choices: &["auto", "page", "reflow"],
        index: |c| c.docx_view.index(),
    },
    toggle!(
        "auto-reload",
        "Reload files changed on disk",
        "Reload clean text buffers after a change on disk.",
        auto_reload
    ),
    toggle!(
        "folder-view",
        "Folder view",
        "Show a file grid on terminals that support pixel images.",
        folder_view
    ),
    Row {
        key: "folder-font",
        label: "Folder view font",
        help: "Draw labels and menus in CMeDit Fine or terminal cells.",
        choices: &["terminal", "fine"],
        index: |c| usize::from(c.folder_font),
    },
    toggle!(
        "folder-follow-terminal",
        "Folder view follows terminal",
        "Follow directory changes from the active local terminal (OSC 7).",
        folder_follow
    ),
    toggle!(
        "folder-git",
        "Folder view git status",
        "U untracked, M modified, A staged, ! conflict. Hover for details.",
        folder_git
    ),
    Row {
        key: "folder-layout",
        label: "Folder view layout",
        help: "Default layout of newly opened folders.",
        choices: &["grid", "details"],
        index: |c| usize::from(c.folder_details),
    },
    Row {
        key: "folder-sort",
        label: "Folder view sort",
        help: "Initial order of newly opened folders.",
        choices: &["name", "date", "size", "type"],
        index: |c| {
            use crate::folder::Order::*;
            match c.folder_order {
                Name => 0,
                Date => 1,
                Size => 2,
                Type => 3,
            }
        },
    },
    toggle!(
        "folder-sort-descending",
        "Folder view sort descending",
        "Z to A, newest or largest first.",
        folder_descending
    ),
    toggle!(
        "folder-folders-first",
        "Folder view folders first",
        "Keep folders ahead of files.",
        folder_dirs_first
    ),
    toggle!(
        "lint",
        "Linting",
        "Run installed linters after editing and immediately on save.",
        lint
    ),
    tool!("ruff", "Python. Install with pip install ruff.", Ruff),
    tool!(
        "flake8",
        "Python fallback. Install with pip install flake8.",
        Flake8
    ),
    tool!(
        "eslint",
        "JavaScript and TypeScript. Install with npm install -D eslint.",
        Eslint
    ),
    tool!(
        "stylelint",
        "Stylesheets. Install with npm install -D stylelint.",
        Stylelint
    ),
    tool!(
        "pyright",
        "Python types on save only. Install with npm install pyright.",
        Pyright
    ),
    tool!(
        "shellcheck",
        "Shell scripts. Install with apt install shellcheck.",
        Shellcheck
    ),
    Row {
        key: "terminal-shell",
        label: "Shell",
        help: "Program for new terminals. Set a custom path in the config.",
        choices: &["$SHELL", "bash", "zsh", "fish", "sh", "custom"],
        index: |c| {
            SHELLS
                .iter()
                .position(|&s| s == c.terminal_shell)
                .unwrap_or(SHELLS.len())
        },
    },
    Row {
        key: "terminal-height",
        label: "Panel height",
        help: "Panel share of the window until you drag its top edge.",
        choices: &["20%", "25%", "30%", "40%", "50%"],
        index: |c| nearest(&HEIGHTS, c.terminal_height),
    },
    Row {
        key: "terminal-scrollback",
        label: "Scrollback lines",
        help: "Lines kept above the grid in each new terminal.",
        choices: &["1000", "5000", "10000", "50000", "100000"],
        index: |c| nearest(&HISTORY, c.terminal_scrollback),
    },
    toggle!(
        "terminal-integration",
        "Shell integration",
        "Show command marks and exit status in new Bash, Zsh and fish terminals.",
        terminal_integration
    ),
    Row {
        key: "terminal-key",
        label: "Terminal key",
        help: "Move between the editor and shell. Set custom keys in config.",
        choices: &["Ctrl+`", "Alt+`", "Ctrl+\\", "custom"],
        index: |c| {
            KEYS.iter()
                .position(|&k| k == c.terminal_key)
                .unwrap_or(KEYS.len())
        },
    },
    Row {
        key: "terminal-notify-after",
        label: "Notify after",
        help: "Report commands that finish while the terminal is out of sight.",
        choices: &["off", "5 s", "10 s", "30 s", "1 min", "5 min"],
        index: |c| nearest(&NOTIFY, c.terminal_notify_after),
    },
];

/// Additional Rust controls share the same layout and persistence code.
pub const ADVANCED: &[Row] = &[
    toggle!(
        "paged-view",
        "Large-file paging",
        "Use a read-only window over 100 MiB or when text won’t fit.",
        paged
    ),
    toggle!(
        "lint-local",
        "Workspace linters",
        "Allow node_modules/.bin and Yarn PnP tools in trusted workspaces.",
        lint_local
    ),
    Row {
        key: "text-render",
        label: "Text rendering",
        help: "Use graphical text on Kitty terminals with known cell size.",
        choices: &["terminal", "kitty"],
        index: |c| usize::from(c.graphics),
    },
    Row {
        key: "text-font",
        label: "Text font",
        help: "Choose CMeDit Mono or the system monospace face. Set a family name in the config file.",
        choices: &["builtin", "system"],
        index: |c| usize::from(c.text_font == "system"),
    },
    toggle!(
        "prose-mode",
        "Prose View",
        "Proportional text and Markdown on graphical displays.",
        prose
    ),
    toggle!(
        "prose-live-preview",
        "Live Markdown preview",
        "Hide Markdown syntax away from the cursor line in Prose View.",
        prose_preview
    ),
    toggle!(
        "debug-stats",
        "Live statistics",
        "Show mean and peak frame time, resident memory and background job count.",
        debug_stats
    ),
];

pub const ROWS: &[Row] = &{
    let mut all = [SPEC[0]; SPEC.len() + ADVANCED.len()];
    let mut i = 0;
    while i < all.len() {
        all[i] = if i < SPEC.len() {
            SPEC[i]
        } else {
            ADVANCED[i - SPEC.len()]
        };
        i += 1;
    }
    all
};

/// Preserve comment text, blank lines, spacing, unknown keys and line endings.
/// Rewrite repeated keys consistently so that the last mention still wins.
pub fn rewrite(text: &str, cfg: &Config) -> String {
    let mut out = String::new();
    let mut seen = [false; ROWS.len()];
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    for line in text.split_inclusive('\n') {
        let before = line
            .trim_end_matches(['\r', '\n'])
            .split('#')
            .next()
            .unwrap();
        if let Some((key, value)) = before.split_once('=')
            && let Some(i) = ROWS.iter().position(|r| r.key == key.trim())
        {
            seen[i] = true;
            let start = before.len() - value.trim_start().len();
            let end = before.trim_end().len().max(start);
            out.push_str(&line[..start]);
            out.push_str(&ROWS[i].persisted(cfg));
            out.push_str(&line[end..]);
        } else {
            out.push_str(line)
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol)
    }
    let defaults = Config::default();
    let mut separate = !out.trim().is_empty()
        && out
            .lines()
            .next_back()
            .is_some_and(|line| !line.trim().is_empty());
    for (row, seen) in ROWS.iter().zip(seen) {
        if !seen && row.persisted(cfg) != row.persisted(&defaults) {
            if separate {
                out.push_str(eol);
                separate = false;
            }
            out.push_str(row.key);
            out.push_str(" = ");
            out.push_str(&row.persisted(cfg));
            out.push_str(eol)
        }
    }
    out
}

pub struct Settings {
    pub original: Config,
    pub panel_height: Option<usize>,
    pub draft: Config,
    pub selected: usize,
    pub button: Option<usize>,
    pub popup: Option<usize>,
    pub error: String,
}
pub enum Decision {
    Stay,
    Preview,
    Save,
    Cancel,
}
impl Settings {
    pub fn new(cfg: &Config) -> Self {
        Self {
            original: cfg.clone(),
            panel_height: None,
            draft: cfg.clone(),
            selected: 0,
            button: None,
            popup: None,
            error: String::new(),
        }
    }
    fn choose(&mut self, i: usize) {
        let r = &ROWS[self.selected];
        if r.key.starts_with("terminal-") && r.current(&self.draft) == i {
            return;
        }
        match r.key {
            "terminal-shell" => {
                if let Some(&shell) = SHELLS.get(i) {
                    self.draft.terminal_shell = shell.into()
                } else if r.current(&self.original) == i {
                    self.draft.terminal_shell = self.original.terminal_shell.clone();
                }
            }
            "terminal-key" => {
                if let Some(&key) = KEYS.get(i) {
                    self.draft.terminal_key = key
                } else if r.current(&self.original) == i {
                    self.draft.terminal_key = self.original.terminal_key;
                }
            }
            "terminal-height" => self.draft.terminal_height = HEIGHTS[i],
            "terminal-scrollback" => self.draft.terminal_scrollback = HISTORY[i],
            "terminal-notify-after" => self.draft.terminal_notify_after = NOTIFY[i],
            _ => {
                let _ = self.draft.set(r.key, r.choices[i]);
            }
        }
        self.error.clear()
    }
    fn focus(&mut self, index: usize) {
        self.button = index.checked_sub(ROWS.len());
        if self.button.is_none() {
            self.selected = index;
        }
    }
    fn step(&mut self, forward: bool) {
        let n = ROWS.len() + 2;
        let index = self.button.map_or(self.selected, |i| ROWS.len() + i);
        self.focus((index + if forward { 1 } else { n - 1 }) % n);
    }
    fn apply(&mut self, i: usize) -> Decision {
        self.popup = None;
        self.choose(i);
        Decision::Preview
    }
    fn cycle(&mut self, next: bool) -> Decision {
        let row = &ROWS[self.selected];
        let n = row.choices.len();
        self.apply(crate::dialog::cycle_index(
            row.current(&self.draft),
            n,
            next,
        ))
    }
    fn open_list(&mut self, rows: usize, cols: usize) -> bool {
        let i = ROWS[self.selected].current(&self.draft);
        self.popup = self.layout(rows, cols).dropdown(self, i).map(|_| i);
        self.popup.is_some()
    }
    pub fn update(&mut self, key: Key, rows: usize, cols: usize) -> Decision {
        use Decision::*;
        if let Some(i) = self.popup {
            let n = ROWS[self.selected].choices.len();
            let Some((a, first)) = self.layout(rows, cols).dropdown(self, i) else {
                self.popup = None;
                return if key == Key::Esc {
                    Stay
                } else {
                    self.update(key, rows, cols)
                };
            };
            self.popup = match key {
                Key::Esc => None,
                Key::Enter | Key::Char(' ') => return self.apply(i),
                Key::Nav(Nav::Up, _) => Some((i + n - 1) % n),
                Key::Nav(Nav::Down, _) => Some((i + 1) % n),
                Key::Nav(Nav::Home, _) => Some(0),
                Key::Nav(Nav::End, _) => Some(n - 1),
                Key::Mouse(m) if m.pressed && !m.drag => match m.button {
                    Button::WheelUp => Some((i + n - 1) % n),
                    Button::WheelDown => Some((i + 1) % n),
                    Button::Left if a.contains(m.x, m.y) => return self.apply(first + m.y - a.y),
                    Button::Left => None,
                    _ => Some(i),
                },
                Key::Mouse(_) | Key::Focus(_) | Key::Reply(_) | Key::Unknown => Some(i),
                _ => {
                    self.popup = None;
                    return self.update(key, rows, cols);
                }
            };
            return Stay;
        }
        match key {
            Key::Ctrl('s') | Key::Alt('s') => return Save,
            Key::Esc | Key::Alt('c') => return Cancel,
            Key::Enter | Key::Char(' ') => {
                return match self.button {
                    Some(0) => Save,
                    Some(_) => Cancel,
                    None => self.cycle(true),
                };
            }
            Key::Nav(Nav::Down, m) if m.alt && self.open_list(rows, cols) => {}
            Key::Tab | Key::Nav(Nav::Down, _) => self.step(true),
            Key::BackTab | Key::Nav(Nav::Up, _) => self.step(false),
            Key::Nav(nav @ (Nav::PageDown | Nav::PageUp), _) => {
                let i = self
                    .layout(rows, cols)
                    .page(self.selected, nav == Nav::PageDown);
                self.focus(i);
            }
            Key::Nav(Nav::Home, _) => self.focus(0),
            Key::Nav(Nav::End, _) => self.focus(ROWS.len() - 1),
            Key::Nav(nav @ (Nav::Left | Nav::Right), _) => {
                if self.button.is_some() {
                    self.step(nav == Nav::Right);
                } else {
                    return self.cycle(nav == Nav::Right);
                }
            }
            Key::Mouse(m) if m.pressed && !m.drag => {
                let g = self.layout(rows, cols);
                if !g.area.contains(m.x, m.y) {
                    return Stay;
                }
                match m.button {
                    Button::WheelUp if self.button.is_some() || self.selected > 0 => {
                        self.step(false)
                    }
                    Button::WheelDown if self.button != Some(1) => self.step(true),
                    Button::Left => match g.hit(m.x, m.y) {
                        Some(Line::Buttons) => {
                            if g.buttons[0].contains(m.x, m.y) {
                                return Save;
                            }
                            if g.buttons[1].contains(m.x, m.y) {
                                return Cancel;
                            }
                        }
                        Some(Line::Choice(i)) => {
                            self.focus(i);
                            if let Some(control) = g.control(self, i)
                                && control.contains(m.x, m.y)
                            {
                                let x = m.x - control.x;
                                if x >= 2 && x + 1 < control.w && self.open_list(rows, cols) {
                                    return Stay;
                                }
                                return self.cycle(x >= 2);
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            _ => {}
        }
        Stay
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_choice_round_trips() {
        for (row, r) in ROWS.iter().enumerate() {
            for (i, value) in r.choices.iter().enumerate() {
                let mut settings = Settings::new(&Config::default());
                settings.selected = row;
                settings.choose(i);
                let c = settings.draft;
                if *value == "custom" {
                    assert_eq!(c, Config::default());
                } else {
                    assert_eq!(r.value(&c), *value);
                }
                let mut d = Config::default();
                let s = rewrite("", &c);
                assert!(d.apply(&s).is_empty());
                assert_eq!(c, d);
                assert_eq!(rewrite(&s, &d), s);
            }
        }
    }
    #[test]
    fn only_non_default_preferences_are_appended() {
        let mut cfg = Config::default();
        assert_eq!(rewrite("", &cfg), "");
        cfg.terminal_notify_after = 30;
        let expected = "# Personal settings\r\n\r\nterminal-notify-after = 30\r\n";
        assert_eq!(rewrite("# Personal settings\r\n", &cfg), expected);
        assert_eq!(rewrite(expected, &cfg), expected);
        cfg.terminal_notify_after = 10;
        assert_eq!(
            rewrite(expected, &cfg),
            "# Personal settings\r\n\r\nterminal-notify-after = 10\r\n"
        );
    }
    #[test]
    fn preserve_surroundings() {
        let c = Config::default();
        let s = rewrite(
            "# Notes\r\n   theme  =  midnight  # hi\r\nunknown = xyz\r\ntheme=\r\n",
            &c,
        );
        assert!(
            s.starts_with("# Notes\r\n   theme  =  auto  # hi\r\nunknown = xyz\r\ntheme=auto\r\n")
        );
        assert!(!s.replace("\r\n", "").contains('\n'));
    }
}

#[cfg(test)]
#[path = "../tests/original/lint_settings.rs"]
pub(crate) mod original_lint_settings;
