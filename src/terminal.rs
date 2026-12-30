//! The integrated terminal panel is global editor state. It is never stored
//! in a document, session or recovery file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Signal {
    Interrupt = 0,
    Terminate = 1,
    Kill = 2,
    Pause = 3,
    Resume = 4,
}

mod blocks;
mod links;
pub mod report;
mod stats;
use crate::{
    vt::{Event, Vt},
    width,
};
pub use blocks::{Block, Blocks};
pub use links::Link;
pub(crate) use links::alternatives;
#[cfg(target_os = "linux")]
pub(crate) use stats::Process;
pub(crate) use stats::Sample;
#[cfg(test)]
pub(crate) use stats::original_stats;
pub use stats::{Clock, Run, Stats};
use std::path::PathBuf;

pub const MAX_TABS: usize = 9;

/// Text sent as keystrokes must not contain terminal controls.
pub(crate) fn typeable(s: &str, keep: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || keep.contains(*c))
        .collect()
}

/// Keep the emulator's full title separate from the bounded, printable
/// label in the tab bar. A bidi override must not reorder other controls.
pub(crate) fn tab_title(text: &str) -> std::borrow::Cow<'_, str> {
    let safe =
        |c: char| !c.is_control() && !width::invisible(c) && !matches!(c, '\u{2066}'..='\u{2069}');
    if text.chars().all(safe) {
        return width::take_cells(text.trim_start_matches(' '), 28)
            .trim_end_matches(' ')
            .into();
    }
    let clean: String = text.chars().filter(|&c| safe(c)).collect();
    width::take_cells(clean.trim_start_matches(' '), 28)
        .trim_end_matches(' ')
        .to_owned()
        .into()
}
pub type Point = (usize, usize);

#[derive(Debug, PartialEq, Eq)]
pub struct Hover {
    pub tab: u64,
    pub row: usize,
    pub span: std::ops::Range<usize>,
    pub label: String,
    pub file: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Hover(std::sync::Arc<Hover>),
    Spawn(u64),
    CheckClose(u64),
    Close(u64),
    Write(u64, Vec<u8>),
    Rerun(u64, Vec<u8>),
    Signal(u64, Signal),
    SignalRun(u64, u64, Signal),
    Report,
}

pub(crate) const SPLIT: &str = "Open Terminal Here (Host Split)";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    Toggle,
    New,
    Hide,
    Maximize,
    Close,
    Restart,
    Rerun,
    PreviousCommand,
    NextCommand,
    Select(usize),
    Signal(Signal),
    Activity,
    Copy,
    Paste,
    SelectAll,
    OpenSelection,
    OpenOutput,
    OpenScrollback,
    HostSplit,
    Errors,
    Send,
    Clear,
    Find,
    Next,
    Previous,
}

#[derive(Default)]
pub struct Panel {
    pub(crate) unsupported: bool,
    pub tabs: Vec<Tab>,
    pub(crate) closed: std::collections::VecDeque<Closed>,
    pub active: usize,
    pub visible: bool,
    pub focused: bool,
    pub(crate) focus_sent: Option<u64>,
    pub maximized: bool,
    pub height: Option<usize>,
    pub drag: Drag,
    pub pointer: Option<Point>,
    pub rerun: Option<(u64, String)>,
    next_id: u64,
}
#[derive(Default, Clone, Copy, Debug)]
pub enum Drag {
    #[default]
    None,
    Resize,
    Scroll(usize),
    Selection(Point),
    Child(u64),
}

pub(crate) struct Closed {
    pub id: u64,
    pub number: usize,
    pub shell: String,
    pub cwd: PathBuf,
    pub stats: Stats,
}

pub struct Tab {
    pub id: u64,
    pub vt: Vt,
    pub blocks: Blocks,
    pub cwd: PathBuf,
    pub reported: Option<(String, PathBuf)>,
    pub shell: String,
    pub exit: Option<i32>,
    pub stats: Stats,
    pub paused: bool,
    pub offset: usize,
    pub selection: Option<(Point, Point)>, // absolute, inclusive, normalized
    pub attention: bool,
    pub(crate) last_notice: Option<u64>,
    pub(crate) hover: Option<(std::sync::Arc<Hover>, bool)>,
    pub search: String,
}

impl Tab {
    pub fn top(&self) -> usize {
        self.vt.live_top() - self.offset.min(self.vt.max_scroll())
    }
    pub fn scroll(&mut self, n: isize) {
        self.hover = None;
        self.blocks.jump = None;
        self.offset = self
            .offset
            .saturating_add_signed(n)
            .min(self.vt.max_scroll())
    }
    pub fn selected(&self) -> Option<String> {
        let (a, (y, x)) = self.selection?;
        Some(self.vt.range(a, (y, x + 1)))
    }
    pub fn select_word(&mut self, (y, x): Point) {
        let Some(line) = self.vt.cells(y) else { return };
        let Some(head) = line.get(x) else { return };
        let group = |c: char| {
            if c.is_whitespace() {
                0
            } else if c.is_alphanumeric() || "_./:~-".contains(c) {
                1
            } else {
                2
            }
        };
        let class = group(head.ch);
        let (mut a, mut b) = (x, x);
        while a > 0 && group(line[a - 1].ch) == class {
            a -= 1
        }
        while b + 1 < line.len() && group(line[b + 1].ch) == class {
            b += 1
        }
        self.selection = Some(((y, a), (y, b)))
    }
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.feed_at(bytes, Clock::default())
    }
    pub fn feed_at(&mut self, bytes: &[u8], now: Clock) -> Vec<Event> {
        let alt = self.vt.alternate();
        let top = self.top();
        if !bytes.is_empty() {
            self.hover = None;
        }
        let mut events = self.vt.feed(bytes);
        // A single read can contain a directory change and the next
        // command. Record its reported directory in order. The driver
        // separately checks the host before following it on disk.
        let mut directory = None;
        events.retain(|ev| {
            if matches!(ev, Event::Clipboard(_)) {
                return false;
            }
            if let Event::Mark {
                line,
                col,
                kind,
                value,
            } = ev
            {
                self.blocks.mark_at(*line, *col, *kind, value, now.ms);
                self.stats.mark(
                    now,
                    directory.as_deref().unwrap_or(&self.cwd),
                    *kind,
                    self.blocks.rows.front(),
                );
                false
            } else {
                if let Event::Cwd(_, path) = ev
                    && std::path::Path::new(path).is_absolute()
                {
                    directory = Some(PathBuf::from(path));
                }
                true
            }
        });
        if alt != self.vt.alternate() || self.vt.live_top() < top {
            self.offset = 0;
            self.selection = None
        } else {
            if self.offset > 0 {
                self.offset = (self.vt.live_top() - top).min(self.vt.max_scroll())
            }
            if self.selection.is_some_and(|(a, _)| a.0 < self.vt.first()) {
                self.selection = None
            }
        }
        events
    }
}
impl Panel {
    pub(crate) fn for_host() -> Self {
        Self {
            unsupported: cfg!(windows),
            ..Self::default()
        }
    }
    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }
    pub fn by_id(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn add(&mut self, cwd: PathBuf, vt: Vt) -> u64 {
        let tab = self.fresh_tab(cwd, vt);
        self.active = self.tabs.len();
        self.tabs.push(tab);
        self.next_id
    }

    fn fresh_tab(&mut self, cwd: PathBuf, vt: Vt) -> Tab {
        self.next_id += 1;
        Tab {
            id: self.next_id,
            vt,
            blocks: Default::default(),
            cwd,
            reported: None,
            shell: "shell".into(),
            exit: None,
            stats: Stats::default(),
            paused: false,
            offset: 0,
            selection: None,
            attention: false,
            last_notice: None,
            hover: None,
            search: String::new(),
        }
    }

    /// Keep the tab's position and history, but give the replacement PTY
    /// its own ID so queued effects and observations cannot target it.
    pub(crate) fn restart(&mut self, scrollback: usize) -> u64 {
        let old = &self.tabs[self.active];
        let id = old.id;
        let vt = Vt::new(old.vt.rows(), old.vt.cols(), scrollback);
        let mut tab = self.fresh_tab(old.cwd.clone(), vt);
        let old = &mut self.tabs[self.active];
        old.stats.end(old.exit);
        tab.stats = old.stats.restart();
        *old = tab;
        if self.rerun.as_ref().is_some_and(|(tid, _)| *tid == id) {
            self.rerun = None;
        }
        self.next_id
    }
    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            let mut tab = self.tabs.remove(i);
            tab.stats.end(Some(129));
            if tab.stats.finished != 0 {
                self.closed.truncate(7);
                self.closed.push_front(Closed {
                    id,
                    number: i + 1,
                    shell: tab.shell,
                    cwd: tab.cwd,
                    stats: tab.stats,
                });
            }
            if i < self.active || self.active >= self.tabs.len() {
                self.active = self.active.saturating_sub(1)
            }
        }
        if self.tabs.is_empty() {
            self.visible = false;
            self.focused = false;
        }
        if self.rerun.as_ref().is_some_and(|(tid, _)| *tid == id) {
            self.rerun = None
        }
        self.drag = Drag::None;
    }
    pub fn rows(&self, total: usize, percent: usize) -> usize {
        if !self.visible || total < 9 {
            return 0;
        }
        let max = total - 6;
        if self.maximized {
            max
        } else {
            self.height
                .unwrap_or(((total - 3) * percent + 50) / 100)
                .clamp(3, max)
        }
    }
    pub fn resize(&mut self, h: usize, w: usize, caps: crate::caps::Caps) {
        if h < 2 || w < 2 {
            self.focused = false;
            self.drag = Drag::None;
            return;
        }
        for t in &mut self.tabs {
            let top = t.top();
            t.vt.set_host(
                caps.cell_size(),
                !caps.windowed() && caps.pixels().is_some(),
            );
            t.vt.resize(h - 1, w - 1 - t.blocks.gutter());
            if t.offset > 0 {
                t.offset = t.vt.live_top().saturating_sub(top).min(t.vt.max_scroll());
            }
        }
    }
    /// Shared by painting, mouse buttons and the header's drag region.
    pub fn header(
        &self,
        cols: usize,
        key: crate::config::TerminalKey,
    ) -> Vec<(usize, String, Action)> {
        let mut items = Vec::new();
        let toggle = format!(
            " {} {} ",
            key.label(true),
            if self.focused { "Editor" } else { "Terminal" }
        );
        let mut right = cols;
        for (label, action) in [
            (" ✕ ", Action::Close),
            (" – ", Action::Hide),
            (if self.maximized { " ▾ " } else { " ▴ " }, Action::Maximize),
            (" + ", Action::New),
            (" ≡ ", Action::Activity),
            (toggle.as_str(), Action::Toggle),
        ] {
            let len = width::cells(label);
            if right < len + 6 {
                break;
            }
            right -= len;
            items.push((right, label.into(), action));
        }
        let mut x = 0;
        let n = self.tabs.len();
        let short = right.saturating_sub(1) / n.max(1) < 8;
        for (i, t) in self.tabs.iter().enumerate() {
            let title = tab_title(&t.vt.title);
            let label: &str = if title.is_empty() { &t.shell } else { &title };
            let space = right.saturating_sub(x + 3 * (n - i - 1));
            let mut text = format!("{}{}:", if t.attention { '!' } else { ' ' }, i + 1);
            if !short && space > 5 {
                text.push_str(width::take_cells(
                    label,
                    (space - 4).min(if n == 1 { 20 } else { 10 }),
                ));
                text.push(' ');
            }
            if width::cells(&text) > space {
                break;
            }
            items.push((x, text, Action::Select(i)));
            x += width::cells(&items.last().unwrap().1);
        }
        items
    }
}

impl Tab {
    pub fn runs(&self) -> impl Iterator<Item = &Run> {
        self.stats.runs()
    }
    pub fn pipe_title(&self) -> String {
        if let Some(b) = self.blocks.rows.front()
            && !b.command.is_empty()
        {
            return b
                .command
                .rsplit_once('|')
                .filter(|(_, s)| s.trim_start().starts_with("cmedit"))
                .map_or(&*b.command, |(name, _)| name)
                .trim()
                .into();
        }
        // Shells without command marks may have echoed the pipeline.
        let line = self.vt.live_top() + self.vt.cursor().unwrap_or_default().0;
        for y in (line.saturating_sub(3)..=line).rev() {
            if let Some((s, _)) = self.vt.line(y)
                && let Some((before, after)) = s.rsplit_once('|')
                && after.trim_start().starts_with("cmedit")
            {
                return before
                    .rsplit_once("$ ")
                    .map_or(before, |(_, s)| s)
                    .trim()
                    .into();
            }
        }
        "stdin".into()
    }
}
