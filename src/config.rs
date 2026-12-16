//! User preferences. Parsing does not touch the filesystem.
mod terminal_key;
pub use terminal_key::TerminalKey;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PageMode {
    #[default]
    Auto,
    Page,
    Reflow,
}
impl PageMode {
    pub fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::Page => 1,
            Self::Reflow => 2,
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Self::Auto,
            "page" => Self::Page,
            "reflow" => Self::Reflow,
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub tab_width: usize,
    pub spaces: bool,
    pub auto_indent: bool,
    pub wrap: bool,
    pub numbers: bool,
    pub whitespace: bool,
    pub vertical_bar: bool,
    pub horizontal_bar: bool,
    pub debug_stats: bool,
    pub trim: bool,
    pub final_newline: bool,
    pub readonly: bool,
    pub auto_reload: bool,
    pub journal: bool,
    pub freeze: bool,
    pub paged: bool,
    pub restore: bool,
    pub folder_view: bool,
    pub folder_details: bool,
    pub folder_dirs_first: bool,
    pub folder_order: crate::folder::Order,
    pub folder_descending: bool,
    pub folder_font: bool,
    pub folder_git: bool,
    pub folder_follow: bool,
    pub graphics: bool,
    pub text_font: String,
    pub prose: bool,
    pub prose_preview: bool,
    pub svg_picture: bool,
    pub pdf_view: PageMode,
    pub docx_view: PageMode,
    pub page_width: bool,
    pub page_select: bool,
    pub lint: bool,
    pub lint_tools: [bool; 6],
    pub lint_local: bool,
    pub terminal_key: TerminalKey,
    pub terminal_integration: bool,
    pub terminal_height: usize,
    pub terminal_shell: String,
    pub terminal_scrollback: usize,
    pub terminal_notify_after: usize,
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tab_width: 4,
            spaces: false,
            auto_indent: true,
            wrap: false,
            numbers: false,
            whitespace: false,
            vertical_bar: true,
            horizontal_bar: true,
            debug_stats: false,
            trim: false,
            final_newline: false,
            readonly: false,
            auto_reload: true,
            journal: true,
            freeze: true,
            paged: true,
            restore: false,
            folder_view: true,
            folder_details: false,
            folder_dirs_first: true,
            folder_font: true,
            folder_git: true,
            folder_follow: false,
            folder_order: crate::folder::Order::Name,
            folder_descending: false,
            graphics: false,
            text_font: "builtin".into(),
            prose: false,
            prose_preview: true,
            svg_picture: true,
            pdf_view: PageMode::Auto,
            docx_view: PageMode::Auto,
            page_width: false,
            page_select: false,
            lint: true,
            lint_tools: [true, true, true, true, false, true],
            lint_local: false,
            terminal_key: TerminalKey::default(),
            terminal_integration: true,
            terminal_height: 30,
            terminal_shell: String::new(),
            terminal_scrollback: 10_000,
            terminal_notify_after: 10,
            theme: "auto".into(),
        }
    }
}

impl Config {
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        let raw = value.trim();
        let value = raw.to_ascii_lowercase();
        let err = || format!("Invalid {name} value '{value}'");
        let boolean = || match value.as_str() {
            "1" | "on" | "yes" | "true" => Ok(true),
            "0" | "off" | "no" | "false" => Ok(false),
            _ => Err(err()),
        };
        match name.trim() {
            "tab-width" => {
                self.tab_width = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=16).contains(n))
                    .ok_or_else(err)?
            }
            "indent" => {
                self.spaces = match value.as_str() {
                    "tabs" => false,
                    "spaces" => true,
                    _ => return Err(err()),
                }
            }
            "auto-indent" => self.auto_indent = boolean()?,
            "word-wrap" => self.wrap = boolean()?,
            "line-numbers" => self.numbers = boolean()?,
            "whitespace" => self.whitespace = boolean()?,
            "scrollbar-vertical" => self.vertical_bar = boolean()?,
            "scrollbar-horizontal" => self.horizontal_bar = boolean()?,
            "debug-stats" => self.debug_stats = boolean()?,
            "trim-trailing-whitespace" => self.trim = boolean()?,
            "final-newline" => self.final_newline = boolean()?,
            "paged-view" => self.paged = boolean()?,
            "freeze-header" => self.freeze = boolean()?,
            "journal" => self.journal = boolean()?,
            "restore-session" => self.restore = boolean()?,
            "auto-reload" => self.auto_reload = boolean()?,
            "folder-view" => self.folder_view = boolean()?,
            "folder-git" => self.folder_git = boolean()?,
            "folder-follow-terminal" => self.folder_follow = boolean()?,
            "pdf-view" => self.pdf_view = PageMode::parse(&value).ok_or_else(err)?,
            "docx-view" => self.docx_view = PageMode::parse(&value).ok_or_else(err)?,
            "pdf-fit" => {
                self.page_width = match value.as_str() {
                    "page" => false,
                    "width" => true,
                    _ => return Err(err()),
                }
            }
            "pdf-drag" => {
                self.page_select = match value.as_str() {
                    "zoom" => false,
                    "select" => true,
                    _ => return Err(err()),
                }
            }
            "svg-view" => {
                self.svg_picture = match value.as_str() {
                    "source" => false,
                    "picture" => true,
                    _ => return Err(err()),
                }
            }
            "prose-mode" => self.prose = boolean()?,
            "prose-live-preview" => self.prose_preview = boolean()?,
            "text-font" => {
                if raw.is_empty()
                    || raw.len() > 256
                    || raw.contains('#')
                    || raw.chars().any(char::is_control)
                {
                    return Err(err());
                }
                self.text_font = match value.as_str() {
                    "builtin" | "cmedit-mono" | "cmedit mono" => "builtin".into(),
                    "system" => "system".into(),
                    _ => raw.to_owned(),
                }
            }
            "text-render" => {
                self.graphics = match value.as_str() {
                    "kitty" | "graphics" => true,
                    "terminal" => false,
                    _ => return Err(err()),
                }
            }
            "folder-font" => {
                self.folder_font = match value.as_str() {
                    "fine" | "cmedit-fine" => true,
                    "terminal" => false,
                    _ => return Err(err()),
                }
            }
            "folder-layout" => {
                self.folder_details = match value.as_str() {
                    "grid" | "icons" => false,
                    "details" | "list" => true,
                    _ => return Err(err()),
                }
            }
            "folder-folders-first" => self.folder_dirs_first = boolean()?,
            "folder-sort-descending" => self.folder_descending = boolean()?,
            "folder-sort" => {
                use crate::folder::Order::*;
                self.folder_order = match value.as_str() {
                    "name" => Name,
                    "date" | "modified" => Date,
                    "size" => Size,
                    "type" => Type,
                    _ => return Err(err()),
                }
            }
            "lint" => self.lint = boolean()?,
            "lint-local" => self.lint_local = boolean()?,
            key if key.starts_with("lint-") => {
                let Some(tool) = crate::lint::TOOLS
                    .iter()
                    .find(|tool| tool.name() == &key[5..])
                else {
                    return Err(format!("Unknown option '{key}'"));
                };
                self.lint_tools[*tool as usize] = boolean()?
            }
            "terminal-integration" => self.terminal_integration = boolean()?,
            "terminal-key" => self.terminal_key = TerminalKey::parse(raw).ok_or_else(err)?,
            "terminal-shell" if !raw.contains(char::is_control) => {
                self.terminal_shell = raw.to_owned()
            }
            "terminal-height" => {
                let v = if let Some(s) = value.strip_suffix('%') {
                    s.parse::<f64>().map_err(|_| err())? / 100.
                } else {
                    value.parse().map_err(|_| err())?
                };
                if !(0.1..=0.9).contains(&v) {
                    return Err(err());
                }
                self.terminal_height = (100. * v).round() as usize;
            }
            "terminal-scrollback" => {
                self.terminal_scrollback = value
                    .parse()
                    .ok()
                    .filter(|n| (100..=100_000).contains(n))
                    .ok_or_else(err)?
            }
            "terminal-notify-after" => {
                self.terminal_notify_after = value
                    .parse()
                    .ok()
                    .filter(|n| *n <= 86_400)
                    .ok_or_else(err)?
            }
            "theme" => match value.as_str() {
                "dark" => self.theme = "dark-terminal".into(),
                "light" => self.theme = "light-terminal".into(),
                "cherry" | "cherryblossom" => self.theme = "cherry-blossom".into(),
                "auto" | "light-terminal" | "dark-terminal" | "midnight" | "graphite"
                | "flashbang" | "cherry-blossom" => self.theme = value,
                _ => return Err(err()),
            },
            _ => return Err(format!("Unknown option '{name}'")),
        }
        Ok(())
    }

    pub fn apply(&mut self, text: &str) -> Vec<String> {
        let mut errors = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap().trim();
            if line.is_empty() {
                continue;
            }
            let result = match line.split_once('=') {
                Some((k, v)) => self.set(k, v),
                None => Err("Expected key = value".into()),
            };
            if let Err(e) = result {
                errors.push(format!("line {}: {e}", i + 1))
            }
        }
        errors
    }
}
