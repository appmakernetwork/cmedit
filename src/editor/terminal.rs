//! Panel gestures, terminal selection and dispatch. The driver owns PTY
//! descriptors. A tab ID is never reused, even after a failed spawn.
use super::{Editor, Effect, thumb};
use crate::{
    buffer::Buffer,
    dialog::{Dialog, Kind},
    document::Document,
    input::{Button, Key, Mouse, Nav},
    menu::{Action as MenuAction, Item, Menu},
    terminal::{Action, Drag, MAX_TABS, Request},
    vt::Vt,
    width,
};

fn request(r: Request) -> Vec<Effect> {
    vec![Effect::Terminal(r)]
}

impl Editor {
    pub fn menu_count(&self) -> usize {
        6 + usize::from(self.terminal.unsupported || !self.terminal.tabs.is_empty())
    }

    pub(crate) fn terminal_pixels(&self) -> bool {
        self.terminal.visible
            && self.terminal.tab().is_some_and(|t| {
                t.exit.is_none() && t.vt.modes.mouse != 0 && t.vt.modes.pixel_mouse
            })
    }
    pub(super) fn layout_terminal(&mut self) {
        if self.terminal.visible {
            let h = self.terminal.rows(self.rows, self.config.terminal_height);
            self.terminal.resize(h, self.cols, self.caps);
        }
        self.ensure_visible()
    }
    pub(super) fn child_has_keys(&self) -> bool {
        self.terminal.focused
            && self.terminal.visible
            && self.menu.is_none()
            && self.dialog.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && self.completion.is_none()
            && self.explorer.modal.is_none()
    }

    /// Track the tab that actually has the keyboard across popups, header
    /// clicks and asynchronous tab changes. A child may opt into focus
    /// reports after it started, so track the id even while ?1004 is off.
    pub(crate) fn sync_terminal_focus(&mut self, effects: &mut Vec<Effect>) {
        if self.terminal.tabs.is_empty() {
            self.terminal.focus_sent = None;
            return;
        }
        let next = if self.child_has_keys() {
            self.terminal
                .tab()
                .filter(|t| t.exit.is_none())
                .map(|t| t.id)
        } else {
            None
        };
        let old = self.terminal.focus_sent;
        if old == next {
            return;
        }
        self.terminal.focus_sent = next;
        for (id, wire) in [(old, b"\x1b[O"), (next, b"\x1b[I")] {
            if let Some(id) = id
                && self
                    .terminal
                    .tabs
                    .iter()
                    .any(|t| t.id == id && t.exit.is_none() && t.vt.modes.focus)
            {
                effects.push(Effect::Terminal(Request::Write(id, wire.to_vec())));
            }
        }
    }

    pub(super) fn child_focus(&self, on: bool) -> Vec<Effect> {
        if self.child_has_keys()
            && let Some(t) = self.terminal.tab()
            && t.vt.modes.focus
            && t.exit.is_none()
        {
            return request(Request::Write(
                t.id,
                if on { b"\x1b[I" } else { b"\x1b[O" }.to_vec(),
            ));
        }
        vec![]
    }
    pub(super) fn focus_terminal(&mut self) {
        self.explorer.focused = false;
        self.terminal.visible = true;
        self.terminal.focused = true;
        if let Some(t) = self.terminal.tab_mut() {
            t.attention = false
        }
    }
    pub(super) fn close_terminal(&mut self, id: u64) -> Vec<Effect> {
        self.terminal.remove(id);
        self.layout_terminal();
        request(Request::Close(id))
    }
    pub fn terminal_close_checked(&mut self, id: u64, busy: bool) -> Vec<Effect> {
        if self.terminal.tab().is_none_or(|t| t.id != id) {
            return vec![];
        }
        if busy {
            self.dialog = Some(Dialog::new(
                Kind::TerminalClose(id),
                "Running Command",
                "This terminal is running a command. Close it?",
                &["Close", "Cancel"],
            ));
            vec![]
        } else {
            self.close_terminal(id)
        }
    }
    fn can_send_text(&self) -> bool {
        let d = self.doc();
        d.table.is_none()
            && d.reader.is_none()
            && d.image.is_none()
            && d.folder.is_none()
            && !d.showing_vector()
            && d.pager.is_none()
    }
    pub(super) fn terminal_items(&self, header: bool) -> Vec<Item> {
        use Action::*;
        let mut items = Vec::new();
        let mut add = |label: &str, hint: &str, a| {
            items.push(Item::new(label, hint, MenuAction::Terminal(a)))
        };
        let activity_key = if self.terminal.focused {
            "Shift+F9"
        } else {
            "F9"
        };
        let Some(t) = self.terminal.tab() else {
            add("Terminal &Activity", activity_key, Activity);
            add(crate::terminal::SPLIT, "", HostSplit);
            return items;
        };
        if !header {
            add(
                if self.terminal.focused {
                    "Focus &Editor"
                } else {
                    "Focus &Terminal"
                },
                &self.config.terminal_key.label(false),
                Toggle,
            );
            if t.selection.is_some() {
                add("&Open Selection as Document", "", OpenSelection);
                add("&Copy Selection", "Ctrl+C", Copy);
            }
            add("Open Out&put as Document", "", OpenOutput);
            add("Open Scrollback as &Document", "", OpenScrollback);
            add("Errors from Output", "", Errors);
            if self.can_send_text() {
                add(
                    if self.doc().selection().is_some() {
                        "Send Selection to Terminal"
                    } else {
                        "Send Current Line to Terminal"
                    },
                    "",
                    Send,
                )
            }
            add("Select A&ll", "", SelectAll);
            if t.blocks.gutter() != 0 || !t.blocks.rows.is_empty() {
                if t.blocks.gutter() != 0 {
                    add(
                        if self.terminal.rerun.is_some() {
                            "&Rerun on Save: on"
                        } else {
                            "&Rerun on Save: off"
                        },
                        "",
                        Rerun,
                    );
                }
                add(
                    "Previous Command",
                    if self.terminal.focused {
                        "Ctrl+Shift+↑"
                    } else {
                        ""
                    },
                    PreviousCommand,
                );
                add(
                    "Next Command",
                    if self.terminal.focused {
                        "Ctrl+Shift+↓"
                    } else {
                        ""
                    },
                    NextCommand,
                );
            }
            if t.exit.is_none() {
                add("Paste from Clip&board", "", Paste)
            }
            add("&Find in Terminal…", "", Find);
            if !t.search.is_empty() {
                add("Find Ne&xt", "", Next);
                add("Find Pre&vious", "", Previous);
            }
        }
        if t.exit.is_none() {
            use crate::terminal::Signal::*;
            add("&Interrupt (SIGINT)", "", Signal(Interrupt));
            if t.stats.job.is_some() && !t.paused {
                add("Terminate (SIGTERM)", "", Signal(Terminate));
                add("&Kill (SIGKILL)", "", Signal(Kill));
                add("Pause (SIGSTOP)", "", Signal(Pause));
            }
            if t.paused {
                add("&Resume (SIGCONT)", "", Signal(Resume))
            }
        } else if !header {
            add("&Restart Terminal", "Enter", Restart)
        }
        add("Terminal &Activity", activity_key, Activity);
        if self.terminal.tabs.len() < MAX_TABS {
            add(
                "&New Terminal",
                if self.caps.extended_keys {
                    "Ctrl+Shift+`"
                } else {
                    ""
                },
                New,
            )
        }
        if header {
            add("Clo&se Terminal", "", Close);
            return items;
        }
        if self.terminal.visible {
            add(
                if self.terminal.maximized {
                    "Un&maximize Panel"
                } else {
                    "&Maximize Panel"
                },
                "",
                Maximize,
            );
            add("&Hide Panel", "", Hide);
        }
        add("Clear Scrollback", "", Clear);
        add(crate::terminal::SPLIT, "", HostSplit);
        add("Clo&se Terminal", "", Close);
        if self.terminal.tabs.len() > 1 {
            for (i, t) in self.terminal.tabs.iter().enumerate() {
                let next = (self.terminal.active + 1) % self.terminal.tabs.len();
                let prev = (self.terminal.active + self.terminal.tabs.len() - 1)
                    % self.terminal.tabs.len();
                let hint = if !self.terminal.focused {
                    ""
                } else if i == next {
                    "Ctrl+PgDn"
                } else if i == prev {
                    "Ctrl+PgUp"
                } else {
                    ""
                };
                add(&format!("&{}  {}", i + 1, t.shell), hint, Select(i))
            }
        }
        items
    }
    pub(super) fn terminal_action(&mut self, a: Action) -> Vec<Effect> {
        use Action::*;
        let p = &mut self.terminal;
        p.drag = Drag::None;
        if p.unsupported && !matches!(a, Activity | HostSplit) {
            self.status =
                "The terminal panel needs a pseudo-terminal, which this platform does not have yet"
                    .into();
            return vec![];
        }
        match a {
            Toggle if p.focused => {
                self.terminal.focused = false;
            }
            Toggle | Open if !p.tabs.is_empty() => {
                self.focus_terminal();
                self.layout_terminal();
            }
            Errors => return vec![Effect::ScanErrors],
            Activity => return self.open_activity(),
            HostSplit => {
                let dir = p.tab().map_or(&self.root, |t| &t.cwd);
                return vec![Effect::HostSplit(dir.clone())];
            }
            Send => {
                if !self.can_send_text() {
                    self.status = "Send Selection works on a text document".into();
                    return vec![];
                }
                let d = self.doc();
                let selection = d.selection();
                let line = d.cursor.line;
                let (a, b) = selection
                    .unwrap_or_else(|| (crate::buffer::Pos::start(line), d.buffer.eol(line)));
                if d.buffer.byte(b).saturating_sub(d.buffer.byte(a)) > 32 << 20 {
                    self.status = "Terminal input queue full".into();
                    return vec![];
                }
                let text = crate::terminal::typeable(&d.buffer.range(a, b), "\n\t");
                let body = text.trim_end_matches('\n');
                let mut effects = vec![];
                if self.terminal.tab().is_none_or(|t| t.exit.is_some()) {
                    effects = self.terminal_action(New);
                    if effects.is_empty() {
                        return effects;
                    }
                }
                let Some(t) = self.terminal.tab_mut().filter(|t| t.exit.is_none()) else {
                    return effects;
                };
                let mut bytes = t.vt.paste(body);
                bytes.push(b'\r');
                effects.push(Effect::Terminal(Request::Write(t.id, bytes)));
                t.offset = 0;
                self.terminal.focused = false;
                self.terminal.visible = true;
                self.layout_terminal();
                if selection.is_none() {
                    let last = self.doc().buffer.lines().saturating_sub(1);
                    self.doc_mut()
                        .goto_text(crate::buffer::Pos::start((line + 1).min(last)));
                }
                self.ensure_visible();
                let n = body.lines().count();
                self.status = format!(
                    "Sent {n} line{} to the terminal",
                    if n == 1 { "" } else { "s" }
                );
                return effects;
            }
            New | Toggle | Open => {
                if p.tabs.len() >= MAX_TABS {
                    self.status = "Maximum of nine terminals".into();
                    return vec![];
                }
                if self.rows < 9 || self.cols < 8 {
                    self.status = "Enlarge the window for a terminal".into();
                    return vec![];
                }
                p.visible = true;
                let vt = Vt::new(
                    p.rows(self.rows, self.config.terminal_height) - 1,
                    self.cols - 1,
                    self.config.terminal_scrollback,
                );
                let cwd = p
                    .tab()
                    .map(|t| t.cwd.clone())
                    .unwrap_or_else(|| self.root.clone());
                let id = p.add(cwd, vt);
                self.focus_terminal();
                self.layout_terminal();
                self.status.clear();
                return request(Request::Spawn(id));
            }
            Hide => {
                self.terminal.visible = false;
                self.terminal.focused = false;
                self.layout_terminal();
            }
            Maximize => {
                p.maximized = !p.maximized;
                self.layout_terminal()
            }
            Select(i) if i < p.tabs.len() => {
                self.terminal.active = i;
                self.focus_terminal();
                self.layout_terminal();
            }
            _ => {
                let Some(t) = p.tab_mut() else { return vec![] };
                let id = t.id;
                match a {
                    Close if t.stats.job.is_some() || t.paused => {
                        return self.terminal_close_checked(id, true);
                    }
                    Close if t.exit.is_none() => return request(Request::CheckClose(id)),
                    Close => return self.close_terminal(id),
                    Restart if t.exit.is_some() => {
                        let next = p.restart(self.config.terminal_scrollback);
                        self.focus_terminal();
                        self.layout_terminal();
                        self.status.clear();
                        return vec![
                            Effect::Terminal(Request::Close(id)),
                            Effect::Terminal(Request::Spawn(next)),
                        ];
                    }
                    Signal(sig) if t.exit.is_none() => {
                        use crate::terminal::Signal::*;
                        match sig {
                            Resume if !t.paused => self.status = "Nothing is paused".into(),
                            Terminate | Kill | Pause if t.stats.job.is_none() || t.paused => {
                                self.status = "Nothing is running".into()
                            }
                            _ => return request(Request::Signal(id, sig)),
                        }
                    }
                    Copy => {
                        if let Some(s) = t.selected() {
                            t.selection = None;
                            self.clipboard = s;
                            self.status = "Copied".into();
                            return vec![Effect::Copy];
                        }
                        self.status = "Nothing is selected in the terminal".into()
                    }
                    Paste if t.exit.is_none() => {
                        self.focus_terminal();
                        self.layout_terminal();
                        return vec![Effect::Paste];
                    }
                    Clear => {
                        t.vt.clear_scrollback();
                        t.offset = 0;
                        t.selection = None
                    }
                    PreviousCommand | NextCommand => {
                        if let Some(label) = t.command_jump(a == PreviousCommand) {
                            self.status = label
                        }
                    }
                    Rerun => self.toggle_rerun(),
                    SelectAll => {
                        t.selection = Some((
                            (t.vt.live_top() - t.vt.max_scroll(), 0),
                            (t.vt.live_top() + t.vt.rows() - 1, t.vt.cols() - 1),
                        ))
                    }
                    OpenSelection | OpenOutput | OpenScrollback => {
                        let name = if a == OpenScrollback {
                            format!("Terminal {} scrollback", t.id)
                        } else {
                            "Terminal output".into()
                        };
                        let text = if a == OpenSelection {
                            t.selected().unwrap_or_default()
                        } else if a == OpenScrollback {
                            t.vt.all_text()
                        } else {
                            t.last_output(100_000)
                                .or_else(|| t.selected())
                                .unwrap_or_else(|| t.vt.all_text())
                        };
                        p.focused = false;
                        self.panel.visible = false;
                        self.explorer.focused = false;
                        let (buffer, final_newline) = Buffer::from_file(&text);
                        let mut doc = Document::new(
                            buffer,
                            crate::document::Format {
                                final_newline,
                                ..Default::default()
                            },
                        );
                        doc.label = Some(format!("{name}.txt"));
                        doc.readonly = true;
                        self.loaded(doc);
                        self.status = name
                    }
                    Find => {
                        self.dialog = Some(
                            Dialog::new(
                                Kind::TerminalFind,
                                "Find in Terminal",
                                "",
                                &["Find", "Cancel"],
                            )
                            .field("Find:", &t.search),
                        )
                    }
                    Next | Previous => {
                        let s = t.search.clone();
                        self.terminal_find(&s, a == Previous)
                    }
                    _ => {}
                }
            }
        }
        vec![]
    }

    pub(super) fn terminal_find(&mut self, needle: &str, back: bool) {
        let Some(t) = self.terminal.tab_mut() else {
            return;
        };
        if needle.is_empty() {
            return;
        }
        let vt = &t.vt;
        let first = vt.live_top() - vt.max_scroll();
        let n = vt.max_scroll() + vt.rows();
        let old = t.selection.filter(|_| needle == t.search);
        let start = old
            .map_or(t.top(), |(a, _)| a.0)
            .saturating_sub(first)
            .min(n - 1);
        t.search = needle.to_owned();
        let mut found = None;
        for i in 0..=n {
            let y = first
                + if back {
                    (start + n - i) % n
                } else {
                    (start + i) % n
                };
            let Some((line, _)) = vt.line(y) else {
                continue;
            };
            for (byte, s) in line.match_indices(needle) {
                let x = width::cells(&line[..byte]);
                if i == 0
                    && let Some((a, _)) = old
                    && if back { x >= a.1 } else { x <= a.1 }
                {
                    continue;
                }
                found = Some(((y, x), (y, x + width::cells(s).saturating_sub(1))));
                if !back {
                    break;
                }
            }
            if found.is_some() {
                break;
            }
        }
        if let Some((a, b)) = found {
            t.selection = Some((a, b));
            t.offset = (vt.live_top() + vt.rows() / 2)
                .saturating_sub(a.0)
                .min(vt.max_scroll());
            self.status = "Found in terminal".into();
            self.focus_terminal();
            self.layout_terminal()
        } else {
            self.status = "Text not found in terminal".into()
        }
    }

    fn is_terminal_toggle(&self, key: &Key) -> bool {
        self.config
            .terminal_key
            .matches(key, self.terminal.visible, self.caps.extended_keys)
    }
    /// A background load or picture write blocks document changes. The
    /// shell stays usable, but may not open a document, popup or another job.
    pub(super) fn held_terminal(&mut self, key: &Key) -> Option<Vec<Effect>> {
        if self.menu.is_some()
            || self.dialog.is_some()
            || self.picker.is_some()
            || self.settings.is_some()
            || self.explorer.modal.is_some()
        {
            return None;
        }
        if self.is_terminal_toggle(key) {
            return Some(self.terminal_action(Action::Toggle));
        }
        if let Key::Mouse(m) = key {
            if !self.terminal.visible {
                return None;
            }
            if !matches!(self.terminal.drag, Drag::None) {
                return self.terminal_mouse(*m);
            }
            let top = self.layout().terminal_top;
            if m.y <= top
                || m.y >= self.rows.saturating_sub(2)
                || self
                    .doc()
                    .picture
                    .as_ref()
                    .is_some_and(|p| p.dragging || p.panel.drag.is_some())
            {
                return None;
            }
            if m.pressed
                && !m.drag
                && (m.mods.ctrl && m.button == Button::Left
                    || matches!(m.button, Button::Middle | Button::Right)
                        && self
                            .terminal
                            .tab()
                            .is_none_or(|t| t.vt.modes.mouse == 0 || m.mods.shift || t.offset > 0))
            {
                return Some(vec![]);
            }
            return self.terminal_mouse(*m);
        }
        if !self.child_has_keys() {
            return None;
        }
        match key {
            Key::CtrlShift('`') => Some(vec![]),
            Key::Function(9, m) if m.shift => Some(vec![]),
            Key::Function(10, m)
                if m.shift || self.terminal.tab().is_none_or(|t| !t.vt.alternate()) =>
            {
                Some(vec![])
            }
            _ => self.terminal_key(key),
        }
    }
    pub(super) fn terminal_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use Action::*;
        match key {
            k if self.is_terminal_toggle(k) => return Some(self.terminal_action(Toggle)),
            Key::CtrlShift('`') => return Some(self.terminal_action(New)),
            Key::Mouse(m) => return self.terminal_mouse(*m),
            Key::Function(9, m) if !m.ctrl && !m.alt && (m.shift || !self.terminal.focused) => {
                return Some(self.terminal_action(Activity));
            }
            _ => {}
        }
        if !self.terminal.focused {
            if !self.explorer.focused && !self.panel.visible && self.doc().is_activity() {
                return self.activity_key(key);
            }
            return None;
        }
        let p = &mut self.terminal;
        let n = p.tabs.len();
        let t = p.tab_mut()?;
        let page = t.vt.rows().saturating_sub(1).max(1) as isize;
        match key {
            Key::Function(10, m) if m.shift => {
                let y = self.layout().terminal_top;
                self.menu = Some(Menu::popup(self.terminal_items(true), 0, y))
            }
            Key::Function(10, _) if !t.vt.alternate() => self.open_menu(0, false),
            Key::Nav(nav @ (Nav::PageUp | Nav::PageDown | Nav::Home | Nav::End), m)
                if m.shift && !m.alt && !m.ctrl =>
            {
                t.scroll(match nav {
                    Nav::PageUp => page,
                    Nav::PageDown => -page,
                    Nav::Home => isize::MAX,
                    _ => isize::MIN,
                })
            }
            Key::Nav(nav @ (Nav::PageUp | Nav::PageDown), m) if m.ctrl && !m.shift && n > 1 => {
                let i = (p.active + if *nav == Nav::PageDown { 1 } else { n - 1 }) % n;
                return Some(self.terminal_action(Select(i)));
            }
            Key::Nav(nav @ (Nav::Up | Nav::Down), m)
                if m.shift
                    && m.ctrl
                    && !m.alt
                    && !t.vt.alternate()
                    && !t.blocks.rows.is_empty() =>
            {
                if let Some(label) = t.command_jump(*nav == Nav::Up) {
                    self.status = label
                }
            }
            Key::Ctrl('c') if t.selection.is_some() => return Some(self.terminal_action(Copy)),
            Key::Enter if t.exit.is_some() => return Some(self.terminal_action(Restart)),
            Key::Ctrl('d' | 'w') if t.exit.is_some() => return Some(self.terminal_action(Close)),
            _ if t.exit.is_none() => {
                let bytes = t.vt.encode(key);
                if !bytes.is_empty() {
                    t.blocks.jump = None;
                    t.offset = 0;
                    t.selection = None;
                    return Some(request(Request::Write(t.id, bytes)));
                }
            }
            _ => {}
        }
        Some(vec![])
    }
}

impl Editor {
    pub(crate) fn terminal_link_resolved(
        &mut self,
        req: &std::sync::Arc<crate::terminal::Hover>,
        found: bool,
    ) -> bool {
        if self.terminal.visible
            && let Some(t) = self.terminal.tab_mut()
            && let Some((current, active)) = &mut t.hover
            && std::sync::Arc::ptr_eq(current, req)
        {
            *active = found;
            if found {
                self.status = format!("Ctrl+Click to open {}", req.label);
            } else if self.status.starts_with("Ctrl+Click to open ") {
                self.status.clear();
            }
            true
        } else {
            false
        }
    }
    fn terminal_mouse(&mut self, mut m: Mouse) -> Option<Vec<Effect>> {
        use Action::*;
        if !self.terminal.visible {
            return None;
        }
        let h = self.terminal.rows(self.rows, self.config.terminal_height);
        if h < 2 || self.cols < 2 {
            return None;
        }
        let top = self.rows - 2 - h;
        let grid = top + 1;
        let mut drag = self.terminal.drag;
        if let Drag::Child(id) = drag {
            if matches!(
                m.button,
                Button::WheelUp | Button::WheelDown | Button::WheelLeft | Button::WheelRight
            ) {
                return Some(vec![]);
            }
            if m.pressed && !m.drag
                || self
                    .terminal
                    .tab()
                    .is_none_or(|t| t.id != id || t.exit.is_some())
            {
                drag = Drag::None;
                self.terminal.drag = Drag::None;
            }
        }
        if !m.pressed && !m.drag {
            self.terminal.drag = Drag::None
        }
        let gutter = self.terminal.tab()?.blocks.gutter();
        let p = &mut self.terminal;
        let t = p.tab_mut()?;
        let x = m.x.saturating_sub(gutter).min(t.vt.cols() - 1);
        let y = m.y.saturating_sub(grid).min(t.vt.rows() - 1);
        let pixels = t.vt.cell_size.map(|(cw, ch)| {
            let Some((px, py)) = self.raw_pixel else {
                return (x * cw + cw / 2, y * ch + ch / 2);
            };
            (
                px.saturating_sub(gutter * cw).min(t.vt.cols() * cw - 1),
                py.saturating_sub(grid * ch).min(t.vt.rows() * ch - 1),
            )
        });
        let point = (t.top() + y, x);
        match drag {
            Drag::Resize => {
                p.height = Some(self.rows.saturating_sub(2 + m.y).clamp(3, self.rows - 6));
                p.maximized = false;
                self.layout_terminal();
                return Some(vec![]);
            }
            Drag::Child(_) => {
                m.x = x;
                m.y = y;
                return Some(request(Request::Write(t.id, t.vt.mouse_at(m, pixels))));
            }
            Drag::Selection(anchor) => {
                if m.y < grid {
                    t.scroll(1)
                } else if m.y > grid + h - 2 {
                    t.scroll(-1)
                }
                let target = (t.top() + y, x);
                if anchor != target || t.selection.is_some() {
                    t.selection = Some((anchor.min(target), anchor.max(target)))
                }
                return Some(vec![]);
            }
            Drag::Scroll(grab) => {
                let max = t.vt.max_scroll();
                let (_, len) = thumb(h - 1, h - 1 + max, max.saturating_sub(t.offset));
                let range = (h - 1 - len).max(1);
                t.offset = max - (y.saturating_sub(grab).min(range) * max + range / 2) / range;
                return Some(vec![]);
            }
            Drag::None => {}
        }
        if m.button == Button::None
            && (m.x < gutter
                || m.x >= self.cols - 1
                || !(grid..self.rows - 2).contains(&m.y)
                || t.vt.modes.mouse != 0)
        {
            t.hover = None;
            if self.status.starts_with("Ctrl+Click to open ") {
                self.status.clear();
            }
        }
        if !(top..self.rows - 2).contains(&m.y) {
            if m.pressed && !m.drag && m.y != 0 && matches!(m.button, Button::Left | Button::Right)
            {
                p.focused = false
            }
            return None;
        }
        if m.y == top {
            if m.pressed && !m.drag {
                match m.button {
                    Button::Right => {
                        self.menu = Some(Menu::popup(self.terminal_items(true), m.x, top))
                    }
                    Button::Left => {
                        if let Some((_, _, a)) = p
                            .header(self.cols, self.config.terminal_key)
                            .into_iter()
                            .find(|(x, s, _)| (*x..*x + width::cells(s)).contains(&m.x))
                        {
                            return Some(self.terminal_action(a));
                        }
                        if m.clicks >= 2 {
                            return Some(self.terminal_action(Maximize));
                        }
                        p.drag = Drag::Resize
                    }
                    _ => {}
                }
            }
            return Some(vec![]);
        }
        if m.x >= gutter
            && m.x < self.cols - 1
            && t.vt.modes.mouse == 0
            && (m.button == Button::None
                || m.mods.ctrl && m.button == Button::Left && m.pressed && !m.drag)
        {
            if let Some((link, a, b)) = t.link_span(point) {
                if m.button == Button::None {
                    if let crate::terminal::Link::File(path, _) = &link {
                        let file = if path.starts_with("~/") {
                            path.into()
                        } else {
                            t.cwd.join(path)
                        };
                        let next = crate::terminal::Hover {
                            tab: t.id,
                            row: point.0,
                            span: a..b,
                            file,
                            label: link.label(),
                        };
                        if t.hover.as_ref().is_some_and(|(old, _)| **old == next) {
                            return Some(vec![]);
                        }
                        if self.status.starts_with("Ctrl+Click to open ") {
                            self.status.clear();
                        }
                        let req = std::sync::Arc::new(next);
                        t.hover = Some((req.clone(), false));
                        return Some(request(Request::Hover(req)));
                    }
                    t.hover = None;
                    self.status = format!("Ctrl+Click to open {}", link.label());
                    return Some(vec![]);
                }
                let effect = match link {
                    crate::terminal::Link::Url(s) => Effect::OpenLink(s),
                    crate::terminal::Link::File(path, pos) => {
                        let file = if path.starts_with("~/") {
                            path.into()
                        } else {
                            t.cwd.join(path)
                        };
                        Effect::Problem(file, pos)
                    }
                };
                return Some(vec![effect]);
            }
            t.hover = None;
            if self.status.starts_with("Ctrl+Click to open ") {
                self.status.clear()
            }
        }
        if m.x < gutter && !t.vt.alternate() {
            if let Some(b) = t.blocks.rows.iter().find(|b| b.prompt == point.0) {
                self.status = b.label_at(t.stats.job.as_ref());
                if m.pressed
                    && !m.drag
                    && m.button == Button::Left
                    && let Some(start) = b.output
                    && let Some(end) = b.end
                    && start < end
                {
                    t.selection = Some(((start, 0), (end - 1, t.vt.cols() - 1)));
                }
            }
            return Some(vec![]);
        }
        if m.x >= self.cols - 1 && m.button == Button::Left && m.pressed {
            let max = t.vt.max_scroll();
            let (pos, len) = thumb(h - 1, h - 1 + max, max.saturating_sub(t.offset));
            if (pos..pos + len).contains(&y) {
                p.drag = Drag::Scroll(y - pos)
            } else {
                t.scroll(if y < pos {
                    h as isize - 1
                } else {
                    1 - h as isize
                })
            }
            return Some(vec![]);
        }
        if t.vt.modes.mouse != 0
            && !m.mods.shift
            && t.exit.is_none()
            && t.offset == 0
            && m.x < self.cols - 1
        {
            m.x = x;
            m.y = y;
            let bytes = t.vt.mouse_at(m, pixels);
            let id = t.id;
            if m.pressed
                && !m.drag
                && matches!(m.button, Button::Left | Button::Middle | Button::Right)
            {
                p.drag = Drag::Child(id);
                self.focus_terminal()
            }
            return Some(request(Request::Write(id, bytes)));
        }
        if m.pressed && !m.drag {
            match m.button {
                Button::WheelUp => t.scroll(3),
                Button::WheelDown => t.scroll(-3),
                Button::Left => {
                    if m.clicks >= 3 {
                        t.selection = Some(((point.0, 0), (point.0, t.vt.cols() - 1)))
                    } else if m.clicks == 2 {
                        t.select_word(point)
                    } else {
                        t.selection = None;
                        p.drag = Drag::Selection(point)
                    }
                    self.focus_terminal()
                }
                Button::Right if t.selection.is_some() => return Some(self.terminal_action(Copy)),
                Button::Right => {
                    self.menu = Some(Menu::popup(self.terminal_items(false), m.x, m.y))
                }
                Button::Middle => return Some(self.terminal_action(Paste)),
                _ => {}
            }
        }
        Some(vec![])
    }
}

impl Editor {
    fn toggle_rerun(&mut self) {
        if self.terminal.rerun.take().is_some() {
            self.status = "Rerun on Save is off".into();
            return;
        }
        if let Some(t) = self.terminal.tab()
            && let Some(b) = t.blocks.completed()
            && b.trusted
        {
            let label = width::take_cells(&b.command, 60);
            let more = if label.len() < b.command.len() {
                "…"
            } else {
                ""
            };
            self.status = format!("Rerun on Save: “{label}{more}” runs again after every save");
            self.terminal.rerun = Some((t.id, b.command.clone()));
        } else {
            self.status = "Rerun on Save: last command not reported by shell integration".into()
        }
    }
    pub(super) fn rerun_saved(&mut self) -> Vec<Effect> {
        let Some((id, cmd)) = self.terminal.rerun.clone() else {
            return vec![];
        };
        let Some(t) = self.terminal.by_id(id) else {
            return vec![];
        };
        if t.exit.is_some() {
            self.terminal.rerun = None;
            self.status = "Rerun on Save is off: its terminal has closed".into()
        } else if t.blocks.rerunning || t.stats.job.is_some() {
            self.status = "Command is still running".into()
        } else if !t.empty_prompt() {
            self.status = "Rerun skipped: the prompt has input".into()
        } else {
            self.status = format!("Rerunning {}", width::take_cells(&cmd, 60));
            t.offset = 0;
            t.selection = None;
            t.blocks.rerunning = true;
            return request(Request::Rerun(id, format!("{cmd}\r").into_bytes()));
        }
        vec![]
    }
}
