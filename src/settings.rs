//! The same rows drive config writing, keyboard choices, hit testing, and
//! display. File-related settings are staged until Save, so previewing a
//! change to recovery never unlinks an active journal.
use crate::{
    config::{Config, TerminalKey},
    dialog::Rect,
    input::{Button, Key, Nav},
};
use std::borrow::Cow;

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
pub const THEMES: &[&str] = &[
    "auto",
    "dark-terminal",
    "light-terminal",
    "midnight",
    "graphite",
    "flashbang",
    "cherry-blossom",
];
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
pub const ROWS: &[Row] = &[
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
    toggle!(
        "auto-reload",
        "Auto-reload",
        "Reload clean text buffers after a change on disk.",
        auto_reload
    ),
    toggle!(
        "paged-view",
        "Large-file paging",
        "Use a read-only window for files over 100 MiB.",
        paged
    ),
    toggle!(
        "folder-view",
        "Folder View",
        "Show a file grid on terminals that support pixel images.",
        folder_view
    ),
    toggle!(
        "lint",
        "Check for problems",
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
    toggle!(
        "lint-local",
        "Workspace linters",
        "Allow running node_modules/.bin tools in trusted workspaces.",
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
        key: "folder-layout",
        label: "Folder layout",
        help: "Default layout of newly opened folders.",
        choices: &["grid", "details"],
        index: |c| usize::from(c.folder_details),
    },
    Row {
        key: "folder-font",
        label: "Folder font",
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
        "Folder Git badges",
        "U untracked, M modified, A staged, ! conflict. Hover for details.",
        folder_git
    ),
    Row {
        key: "folder-sort",
        label: "Folder sort",
        help: "Initial order of newly opened folders.",
        choices: &["name", "size", "date", "type"],
        index: |c| c.folder_order as usize,
    },
    toggle!(
        "folder-folders-first",
        "Folders first",
        "Keep folders ahead of files.",
        folder_dirs_first
    ),
    toggle!(
        "folder-sort-descending",
        "Descending folder sort",
        "Z to A, newest or largest first.",
        folder_descending
    ),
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
    Row {
        key: "svg-view",
        label: "SVG view",
        help: "Open SVG files as pictures or source code. Alt+T switches views.",
        choices: &["source", "picture"],
        index: |c| usize::from(c.svg_picture),
    },
    Row {
        key: "pdf-view",
        label: "PDF view",
        help: "Auto opens pages on a pixel terminal and reading view elsewhere.",
        choices: &["auto", "page", "reflow"],
        index: |c| c.pdf_view.index(),
    },
    Row {
        key: "docx-view",
        label: "Word view",
        help: "Choose page layout or reflowed text for Word documents.",
        choices: &["auto", "page", "reflow"],
        index: |c| c.docx_view.index(),
    },
    Row {
        key: "pdf-fit",
        label: "Page fit",
        help: "Fit a whole page or scroll a column of pages. W switches.",
        choices: &["page", "width"],
        index: |c| usize::from(c.page_width),
    },
    Row {
        key: "pdf-drag",
        label: "Page drag",
        help: "Drag to zoom or select page text. S switches tools.",
        choices: &["zoom", "select"],
        index: |c| usize::from(c.page_select),
    },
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
    Preview,
    Save,
    Cancel,
}
pub struct Geometry {
    pub area: Rect,
    pub first: usize,
    pub count: usize,
    pub value_x: usize,
    pub buttons: usize,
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
    pub fn layout(&self, rows: usize, cols: usize) -> Geometry {
        let area = Rect::centered(rows, cols, ROWS.len() + 6, 68);
        let count = area.h.saturating_sub(6).clamp(1, ROWS.len());
        let first = self
            .selected
            .saturating_sub(count / 2)
            .min(ROWS.len() - count);
        Geometry {
            area,
            first,
            count,
            value_x: area.x + area.w.saturating_sub(23).max(area.w / 2),
            buttons: area.x + area.w.saturating_sub(20) / 2,
        }
    }
    pub fn popup_rect(&self, rows: usize, cols: usize) -> (Rect, usize) {
        let h = ROWS[self.selected].choices.len();
        let area = Rect::centered(rows, cols, h + 2, 24);
        let n = area.h.saturating_sub(2).clamp(1, h);
        (
            area,
            self.popup.unwrap_or(0).saturating_sub(n / 2).min(h - n),
        )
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
    pub fn update(&mut self, key: Key, rows: usize, cols: usize) -> Decision {
        use Decision::*;
        let r = &ROWS[self.selected];
        let n = r.choices.len();
        let current = r.current(&self.draft);
        if let Some(i) = self.popup {
            match key {
                Key::Esc => self.popup = None,
                Key::Enter | Key::Char(' ') => {
                    self.choose(i);
                    self.popup = None;
                }
                Key::Nav(Nav::Up | Nav::Left, _) => self.popup = Some((i + n - 1) % n),
                Key::Nav(Nav::Down | Nav::Right, _) => self.popup = Some((i + 1) % n),
                Key::Nav(Nav::Home, _) => self.popup = Some(0),
                Key::Nav(Nav::End, _) => self.popup = Some(n - 1),
                Key::Mouse(m) if m.pressed && m.button == Button::Left => {
                    let (a, first) = self.popup_rect(rows, cols);
                    if a.contains(m.x, m.y) && m.y > a.y && m.y + 1 < a.y + a.h {
                        self.choose(first + m.y - a.y - 1);
                    }
                    self.popup = None;
                }
                _ => {}
            }
            return Preview;
        }
        let g = self.layout(rows, cols);
        let a = g.area;
        match key {
            Key::Ctrl('s') | Key::Alt('s') => return Save,
            Key::Esc | Key::Alt('c') => return Cancel,
            Key::Enter if self.button == Some(1) => return Cancel,
            Key::Enter => return Save,
            Key::Tab | Key::BackTab => {
                let i =
                    (self.button.map_or(0, |i| i + 1) + if key == Key::Tab { 1 } else { 2 }) % 3;
                self.button = i.checked_sub(1)
            }
            Key::Nav(Nav::Down, m) if m.alt => {
                self.button = None;
                self.popup = Some(current)
            }
            Key::Nav(Nav::Down, _) => {
                self.button = None;
                self.selected = (self.selected + 1) % ROWS.len()
            }
            Key::Nav(Nav::Up, _) => {
                self.button = None;
                self.selected = (self.selected + ROWS.len() - 1) % ROWS.len()
            }
            Key::Nav(Nav::PageDown, _) => {
                self.button = None;
                self.selected = (self.selected + g.count).min(ROWS.len() - 1)
            }
            Key::Nav(Nav::PageUp, _) => {
                self.button = None;
                self.selected = self.selected.saturating_sub(g.count)
            }
            Key::Nav(Nav::Home, _) => {
                self.button = None;
                self.selected = 0
            }
            Key::Nav(Nav::End, _) => {
                self.button = None;
                self.selected = ROWS.len() - 1
            }
            Key::Nav(Nav::Left | Nav::Right, _) if self.button.is_some() => {
                self.button = self.button.map(|v| 1 - v)
            }
            Key::Nav(Nav::Left, _) => self.choose((current + n - 1) % n),
            Key::Nav(Nav::Right, _) | Key::Char(' ') => self.choose((current + 1) % n),
            Key::Mouse(m) if m.pressed && !m.drag && a.contains(m.x, m.y) => {
                self.button = None;
                match m.button {
                    Button::WheelUp => self.selected = self.selected.saturating_sub(1),
                    Button::WheelDown => self.selected = (self.selected + 1).min(ROWS.len() - 1),
                    Button::Left if m.y + 2 == a.y + a.h => {
                        if (g.buttons..g.buttons + 8).contains(&m.x) {
                            return Save;
                        }
                        if (g.buttons + 10..g.buttons + 20).contains(&m.x) {
                            return Cancel;
                        }
                    }
                    Button::Left if (a.y + 2..a.y + 2 + g.count).contains(&m.y) => {
                        self.selected = g.first + m.y - a.y - 2;
                        let r = &ROWS[self.selected];
                        let i = r.current(&self.draft);
                        if m.x >= g.value_x {
                            if r.choices.len() == 2 {
                                self.choose(1 - i)
                            } else {
                                self.popup = Some(i)
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Preview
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
