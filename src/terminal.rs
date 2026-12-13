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
use crate::{
    vt::{Event, Vt},
    width,
};
pub use blocks::{Block, Blocks};
pub use links::Link;
use std::path::PathBuf;

pub const MAX_TABS: usize = 9;
pub type Point = (usize, usize);

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Spawn(u64),
    Close(u64),
    Write(u64, Vec<u8>),
    Rerun(u64, Vec<u8>),
    Signal(u64, Signal),
}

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
    Errors,
    Send,
    Clear,
    Find,
    Next,
    Previous,
}

#[derive(Default)]
pub struct Panel {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub visible: bool,
    pub focused: bool,
    pub(crate) focus_sent: Option<u64>,
    pub maximized: bool,
    pub height: Option<usize>,
    pub drag: Drag,
    pub pointer: Option<Point>,
    pub activity: Option<usize>,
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

pub struct Tab {
    pub id: u64,
    pub vt: Vt,
    pub blocks: Blocks,
    pub cwd: PathBuf,
    pub reported: Option<(String, PathBuf)>,
    pub shell: String,
    pub exit: Option<i32>,
    pub job: Option<Run>,
    pub history: std::collections::VecDeque<Run>,
    pub serial: u64,
    pub paused: bool,
    pub offset: usize,
    pub selection: Option<(Point, Point)>, // absolute, inclusive, normalized
    pub attention: bool,
    pub search: String,
}

impl Tab {
    pub fn top(&self) -> usize {
        self.vt.live_top() - self.offset.min(self.vt.max_scroll())
    }
    pub fn scroll(&mut self, n: isize) {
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
        let alt = self.vt.alternate();
        let top = self.top();
        let mut events = self.vt.feed(bytes);
        events.retain(|ev| {
            if let Event::Mark {
                line,
                col,
                kind,
                value,
            } = ev
            {
                self.blocks.mark(*line, *col, *kind, value);
                false
            } else {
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
        self.next_id += 1;
        self.active = self.tabs.len();
        self.tabs.push(Tab {
            id: self.next_id,
            vt,
            blocks: Default::default(),
            cwd,
            reported: None,
            shell: "shell".into(),
            exit: None,
            job: None,
            history: Default::default(),
            serial: 0,
            paused: false,
            offset: 0,
            selection: None,
            attention: false,
            search: String::new(),
        });
        self.next_id
    }
    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
            self.tabs.remove(i);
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
        self.activity = None;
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
            let label = if !t.vt.title.is_empty() {
                &t.vt.title
            } else {
                &t.shell
            };
            let space = right.saturating_sub(x + 3 * (n - i - 1));
            let mut text = format!("{}{} ", if t.attention { '!' } else { ' ' }, i + 1);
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

/// A snapshot of one foreground process group. Times come from the driver.
/// No commands or arguments enter the persistent document/session store.
pub struct Run {
    pub id: u64,
    pub group: u32,
    pub name: String,
    pub start: u64,
    pub ms: u64,
    pub peak_kib: u64,
    pub result: &'static str,
}
impl Run {
    pub fn duration(&self) -> String {
        if self.ms < 1000 {
            format!("{} ms", self.ms)
        } else {
            format!("{:.1} s", self.ms as f64 / 1000.)
        }
    }
    pub fn memory(&self) -> String {
        if self.peak_kib >= 1024 {
            format!("{:.1} MiB", self.peak_kib as f64 / 1024.)
        } else {
            format!("{} KiB", self.peak_kib)
        }
    }
    pub fn clock(&self) -> String {
        format!(
            "{:02}:{:02}:{:02}",
            self.start / 3600 % 24,
            self.start / 60 % 60,
            self.start % 60
        )
    }
}
impl Tab {
    pub fn runs(&self) -> impl Iterator<Item = &Run> {
        self.job.iter().chain(self.history.iter())
    }
    pub fn export(&self) -> String {
        use std::fmt::Write;
        let mut out = String::from("id,start_utc,duration_s,result,peak_kib,command");
        for r in self.runs() {
            let _ = write!(
                out,
                "\n{},{},{:.3},{},{},\"{}\"",
                r.id,
                r.clock(),
                r.ms as f64 / 1000.,
                r.result,
                r.peak_kib,
                r.name.replace('"', "\"\"")
            );
        }
        out
    }
}

impl Tab {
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
