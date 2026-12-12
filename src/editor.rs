//! Deterministic state machine. Only the driver interprets effects.
use crate::{
    config::Config,
    document::{Document, Edit, Viewport},
    input::{Key, Nav},
};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Open(PathBuf),
    Save(PathBuf),
    Copy,
    Paste,
    Quit,
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub rows: usize,
    pub cols: usize,
    pub top: usize,
    pub left: usize,
    pub gutter: usize,
    pub view: Viewport,
    pub hbar: bool,
    pub vbar: bool,
}

pub struct Editor {
    pub docs: Vec<Document>,
    pub active: usize,
    pub config: Config,
    pub rows: usize,
    pub cols: usize,
    pub status: String,
    pub clipboard: String,
}

impl Editor {
    pub fn new(rows: usize, cols: usize, config: Config) -> Self {
        Self {
            docs: vec![Document::default()],
            active: 0,
            rows,
            cols,
            config,
            status: String::new(),
            clipboard: String::new(),
        }
    }
    pub fn doc(&self) -> &Document {
        &self.docs[self.active]
    }
    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.docs[self.active]
    }
    pub fn layout(&self) -> Layout {
        let cfg = &self.config;
        let gutter = if cfg.numbers {
            (self.doc().buffer.lines().ilog10() as usize + 3).max(4)
        } else {
            0
        };
        let hbar = cfg.horizontal_bar && !cfg.wrap && self.rows >= 5;
        let height = self.rows.saturating_sub(3 + usize::from(hbar)).max(1);
        let width = self
            .cols
            .saturating_sub(gutter + usize::from(cfg.vertical_bar))
            .max(1);
        Layout {
            rows: self.rows,
            cols: self.cols,
            top: 1,
            left: gutter,
            gutter,
            view: Viewport {
                width,
                height,
                tab: cfg.tab_width,
                wrap: cfg.wrap,
            },
            hbar,
            vbar: cfg.vertical_bar,
        }
    }
    pub fn ensure_visible(&mut self) {
        let v = self.layout().view;
        self.doc_mut().ensure_visible(v)
    }
    pub fn resize(&mut self, rows: usize, cols: usize) {
        self.rows = rows;
        self.cols = cols;
        self.ensure_visible();
    }

    pub fn update(&mut self, key: Key) -> Vec<Effect> {
        let v = self.layout().view;
        let doc = &mut self.docs[self.active];
        let mut effects = Vec::new();
        let mut desired = false;
        let mut follow = true;
        self.status.clear();
        match key {
            Key::Esc => doc.anchor = None,
            Key::Ctrl('a') => doc.select_all(),
            Key::Ctrl('c') => {
                self.clipboard = doc.clipboard_text();
                self.status = if doc.selection().is_some() {
                    "Copied"
                } else {
                    "Copied line"
                }
                .into();
                effects.push(Effect::Copy);
            }
            Key::Nav(Nav::Insert, _) => {
                doc.overwrite = !doc.overwrite;
                self.status = if doc.overwrite {
                    "Overwrite mode"
                } else {
                    "Insert mode"
                }
                .into()
            }
            Key::Alt('z' | 'Z') => {
                self.config.wrap = !self.config.wrap;
                doc.left = 0;
                doc.top.segment = 0;
            }
            Key::Alt('l' | 'L') => self.config.numbers = !self.config.numbers,
            Key::Ctrl(']') => {
                if let Some((_, target)) = doc.buffer.brackets(doc.cursor) {
                    doc.move_to(target, false);
                    desired = true;
                } else {
                    self.status = "No matching bracket".into()
                }
            }
            Key::Nav(nav, m)
                if nav != Nav::Delete && !(m.alt && matches!(nav, Nav::Up | Nav::Down)) =>
            {
                doc.navigate(nav, m, v);
                if m.ctrl && matches!(nav, Nav::Up | Nav::Down) {
                    follow = false
                }
            }
            Key::Unknown | Key::Reply(_) | Key::Focus(_) => return effects,
            _ if doc.readonly => self.status = "File is read-only".into(),
            Key::Ctrl('z' | 'y') => {
                let redo = key == Key::Ctrl('y');
                if !doc.undo(redo) {
                    self.status = if redo {
                        "Nothing to redo"
                    } else {
                        "Nothing to undo"
                    }
                    .into()
                }
            }
            Key::Ctrl('x' | 'k') => {
                self.clipboard = doc.clipboard_text();
                self.status = if doc.selection().is_some() {
                    "Cut"
                } else {
                    "Cut line"
                }
                .into();
                doc.cut();
                effects.push(Effect::Copy);
                desired = true;
            }
            Key::Ctrl('v') => effects.push(Effect::Paste),
            Key::Tab | Key::BackTab => {
                desired = key == Key::Tab && doc.selection().is_none();
                doc.tab(key == Key::BackTab, &self.config)
            }
            Key::Char(c) => {
                doc.insert(c.encode_utf8(&mut [0; 4]), Edit::Type);
                desired = true;
            }
            Key::Enter | Key::ModEnter => {
                doc.newline(self.config.auto_indent);
                desired = true;
            }
            Key::Backspace | Key::Ctrl('h') | Key::Alt('\x7f') => {
                doc.delete(true, key != Key::Backspace);
                desired = true;
            }
            Key::Nav(Nav::Delete, m) => {
                doc.delete(false, m.ctrl);
                desired = true;
            }
            Key::Paste(ref s) | Key::Truncated(ref s) if !s.is_empty() => {
                doc.insert(s, Edit::Other);
                desired = true;
                self.status = if matches!(key, Key::Truncated(_)) {
                    "Paste truncated to 32 MiB"
                } else {
                    "Pasted"
                }
                .into();
            }
            Key::Ctrl('d') => {
                doc.duplicate(true);
                desired = true;
            }
            Key::CtrlShift('k') => {
                doc.delete_lines();
                desired = true;
            }
            Key::Alt('j' | 'J') | Key::Ctrl('j') => {
                doc.join_lines();
                desired = true;
            }
            Key::Nav(nav @ (Nav::Up | Nav::Down), m) if m.alt => {
                if m.shift {
                    doc.duplicate(nav == Nav::Down)
                } else {
                    doc.move_lines(nav == Nav::Down)
                }
                desired = true;
            }
            _ => {}
        }
        if desired {
            doc.update_desired(v)
        }
        if follow {
            self.ensure_visible()
        }
        effects
    }
}
