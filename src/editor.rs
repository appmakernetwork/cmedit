//! Deterministic state machine. Only the driver interprets effects.
use crate::{
    config::Config,
    document::{Document, Edit, Viewport},
    input::{Key, Nav},
};
use crate::{dialog::Dialog, document::Stamp};
use std::path::PathBuf;
mod batch;
mod code;
pub use batch::{SaveResults, SaveTask};
mod filter;
mod find;
mod folder;
mod follow;
pub use code::Completion;
pub use filter::Filter;
mod graphics;
mod image;
pub(crate) use image::Playback;
mod lifecycle;
mod location;
mod menus;
mod mouse;
mod naming;
mod navigation;
mod pager;
mod pages;
mod photo;
mod picker;
mod picture;
mod preview;
mod problems;
mod prose;
mod reader;
pub use problems::{Issues, covering};
mod settings;
mod table;
mod terminal;
mod transfer;
mod tree;
mod vector;
mod workspace;
pub use crate::browser::FileAction;
pub use find::Search;
use lifecycle::After;
pub use tree::Explorer;

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Open(PathBuf),
    CancelLoad,
    CancelFiles,
    CancelTransfer,
    Transfer(crate::transfer::Task),
    DropOffer(Vec<String>, PathBuf),
    KeepBoth(Vec<crate::browser::Operation>, usize, PathBuf),
    Reload(PathBuf),
    Walk(PathBuf),
    CancelWalk,
    Definitions(String, PathBuf),
    DefinitionJump(
        PathBuf,
        crate::buffer::Pos,
        usize,
        crate::search_panel::Version,
    ),
    List(crate::browser::Target, PathBuf, bool),
    FileBatch(Vec<crate::browser::Operation>),
    Folder(PathBuf, crate::folder::Visit),
    Inspect(crate::folder::location::Request),
    FileOp(crate::browser::Operation),
    CloseFolder,
    Recover(usize),
    Restore(PathBuf),
    PictureOut(Option<(PathBuf, Option<Stamp>)>),
    CancelPicture,
    Raster(crate::picture::Work),
    Save(PathBuf, Option<Stamp>),
    Batch(Vec<SaveTask>),
    SaveSettings,
    Filter(Filter),
    Problem(PathBuf, crate::buffer::Pos),
    OpenLink(String),
    ScanErrors,
    Copy,
    Paste,
    Quit,
    QuitConfirmed,
    Terminal(crate::terminal::Request),
    Jump(PathBuf, crate::buffer::Pos, usize),
    Search(crate::search_panel::Query),
    Stage(Option<usize>),
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub rows: usize,
    pub cols: usize,
    pub top: usize,
    pub terminal_top: usize,
    pub left: usize,
    pub gutter: usize,
    pub sidebar: usize,
    pub view: Viewport,
    pub hbar: bool,
    pub vbar: bool,
}

pub struct Editor {
    pub docs: Vec<Document>,
    next_id: u64,
    pub root: PathBuf,
    pub home: Option<PathBuf>,
    pub sessions: Vec<(PathBuf, String)>,
    pub snapshots: Vec<crate::persistence::Journal>,
    pub explorer: Explorer,
    pub recents: std::collections::VecDeque<PathBuf>,
    pub picker: Option<crate::picker::Picker>,
    pub active: usize,
    pub config: Config,
    pub settings: Option<crate::settings::Settings>,
    pub light_background: bool,
    pub caps: crate::caps::Caps,
    pub saving: Option<bool>,
    pub transfer: crate::transfer::Ui,
    pub file_work: bool,
    pub follow_override: Option<bool>,
    pub picture_busy: bool,
    pub focused: bool,
    pub hint_hover: bool,
    pub text_zoom: usize,
    prose_cache: crate::prose::Cache,
    prose_column: Option<i64>,
    pub faces: crate::vector::font::text::TextFaces,
    pub hover_url: Option<String>,
    pub caret_visible: bool,
    raster: Option<crate::picture::Work>,
    after_raster: Option<Key>,
    raw_pixel: Option<(usize, usize)>,
    pub loading: Option<(String, usize)>,
    pub rows: usize,
    pub cols: usize,
    pub status: String,
    pub clipboard: String,
    pub dialog: Option<Dialog>,
    pub menu: Option<crate::menu::Menu>,
    pub completion: Option<Completion>,
    drag: mouse::Drag,
    navigation: navigation::Navigation,
    pub last_active: usize,
    pub search: Search,
    pub issues: Issues,
    pub filters: filter::Filters,
    pub terminal: crate::terminal::Panel,
    pub panel: crate::search_panel::Panel,
    after: After,
}

impl Editor {
    pub fn new(rows: usize, cols: usize, config: Config) -> Self {
        Self {
            docs: vec![Document::default()],
            next_id: 2,
            root: PathBuf::from("."),
            home: None,
            sessions: vec![],
            snapshots: vec![],
            explorer: Default::default(),
            recents: Default::default(),
            picker: None,
            active: 0,
            rows,
            cols,
            config,
            settings: None,
            light_background: false,
            caps: Default::default(),
            saving: None,
            transfer: Default::default(),
            file_work: false,
            follow_override: None,
            picture_busy: false,
            focused: true,
            hint_hover: false,
            text_zoom: 100,
            prose_cache: Default::default(),
            prose_column: None,
            faces: Default::default(),
            hover_url: None,
            caret_visible: true,
            raster: None,
            after_raster: None,
            raw_pixel: None,
            loading: None,
            status: "Welcome to CMeDit — press F1 for help".into(),
            dialog: None,
            menu: None,
            completion: None,
            drag: Default::default(),
            navigation: Default::default(),
            last_active: 0,
            search: Search::default(),
            issues: Default::default(),
            filters: Default::default(),
            terminal: Default::default(),
            panel: Default::default(),
            after: After::Stay,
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
        let sidebar = self.sidebar();
        let table = self.doc().table.is_some();
        let pager = self.doc().pager.as_ref();
        let reading = (self.doc().folder.is_some()
            || self.doc().reader.is_some()
            || self.doc().image.is_some()
            || self.doc().showing_vector())
            && !table;
        let gutter = if cfg.numbers && !table && !reading {
            (pager
                .map_or_else(|| self.doc().buffer.lines(), |p| p.total)
                .ilog10() as usize
                + 3)
            .max(4)
        } else {
            0
        };
        let hbar = !self.panel.visible
            && !reading
            && cfg.horizontal_bar
            && (pager.is_some() || table || !cfg.wrap)
            && self.rows >= 5;
        let terminal_top = self
            .rows
            .saturating_sub(2 + self.terminal.rows(self.rows, cfg.terminal_height));
        let top =
            1 + usize::from(self.editing_picture() && !self.floating_tools() && self.rows >= 5);
        let height = terminal_top.saturating_sub(top + usize::from(hbar)).max(1);
        let width = self
            .cols
            .saturating_sub(sidebar + gutter + usize::from(cfg.vertical_bar))
            .max(1);
        let (width, height) = if let Some((cw, ch, tw, th)) = self.strip_metrics() {
            ((width * cw / tw).max(1), (height * ch / th).max(1))
        } else {
            (width, height)
        };
        Layout {
            rows: self.rows,
            cols: self.cols,
            top,
            terminal_top,
            left: sidebar + gutter,
            sidebar,
            gutter,
            view: Viewport {
                width,
                height,
                tab: cfg.tab_width,
                wrap: (reading || cfg.wrap) && !table && pager.is_none(),
            },
            hbar,
            vbar: cfg.vertical_bar,
        }
    }
    pub fn ensure_visible(&mut self) {
        if self.doc().showing_vector() {
            return;
        }
        if let Some(g) = self.grid() {
            self.doc_mut().folder.as_mut().unwrap().ensure(g);
            return;
        }
        if let Some(view) = self.prose_view() {
            let pos = view.ensure();
            self.set_prose_position(pos, false);
            return;
        }
        let v = self.layout().view;
        let freeze = self.config.freeze;
        if let Some(t) = self.doc_mut().table.as_mut() {
            t.ensure_visible(v.width, v.height, freeze)
        } else {
            self.doc_mut().ensure_visible(v)
        }
    }
    pub fn resize(&mut self, rows: usize, cols: usize) {
        self.rows = rows;
        self.cols = cols;
        self.layout_terminal();
    }

    pub fn update(&mut self, key: Key) -> Vec<Effect> {
        let mut effects = self.dispatch(key, true);
        self.sync_terminal_focus(&mut effects);
        effects
    }

    fn dispatch(&mut self, mut key: Key, shortcuts: bool) -> Vec<Effect> {
        if !matches!(
            key,
            Key::Reply(_)
                | Key::Focus(_)
                | Key::Nav(Nav::Up | Nav::Down | Nav::PageUp | Nav::PageDown, _)
        ) {
            self.prose_column = None;
        }
        if !matches!(key, Key::Reply(_)) {
            self.hover_url = None
        }
        self.raw_pixel = None;
        if let Key::Mouse(m) = &mut key
            // A report outside the grid cannot be in cells. Some terminals
            // switch to pixels before acknowledging the DECRQM fence.
            && (self.caps.reports_pixels()
                || (self.caps.pixel_mode == Some(false) && (m.x >= self.cols || m.y >= self.rows)
                    && self.terminal_pixels()))
            && let Some((cw, ch)) = self.caps.cell_size()
        {
            self.raw_pixel = Some((m.x, m.y));
            m.x /= cw;
            m.y /= ch;
        }
        if let Key::Mouse(m) = key {
            self.terminal.pointer = Some((m.x, m.y));
            self.hint_hover = m.y + 1 == self.rows
                && self.menu.is_none()
                && self.dialog.is_none()
                && hint_positions(self).any(|(x, key, label)| {
                    (x..x + crate::width::cells(key) + 1 + label.len()).contains(&m.x)
                });
        } else if !matches!(key, Key::Reply(_)) {
            self.hint_hover = false
        }
        if let Key::Reply(reply) = &key {
            self.caps.receive(reply);
            self.auto_pages();
            if self.terminal.visible {
                self.layout_terminal()
            }
        }
        if let Key::Reply(reply) = &key
            && let Some(light) = settings::background(reply)
        {
            self.light_background = light;
        }
        if matches!(key, Key::Reply(_))
            && self.explorer.offer.is_some()
            && self.loading.is_none()
            && self.dialog.is_none()
        {
            return self.offer_folder();
        }
        if let Key::Focus(on) = key {
            self.focused = on;
            self.caret_visible = on;
            if !on && let Some(p) = self.doc_mut().picture.as_mut() {
                p.hover = None
            }
            return self.child_focus(on);
        }
        if matches!(key, Key::Reply(_) | Key::Unknown) {
            return vec![];
        }
        if (self.picture_busy || self.loading.is_some())
            && let Some(effects) = self.held_terminal(&key)
        {
            return effects;
        }
        if self.picture_busy {
            return self.busy_picture(key);
        }
        if self
            .doc()
            .photo
            .as_ref()
            .is_some_and(|p| p.pending.is_some())
        {
            if matches!(key, Key::Esc | Key::Ctrl('q')) {
                self.doc_mut().photo.as_mut().unwrap().pending = None;
                self.status = "Picture operation cancelled".into();
                if key == Key::Ctrl('q') {
                    return self.file_key(&key).unwrap_or_default();
                }
            }
            return vec![];
        }
        if self.loading.is_some() {
            if key == Key::Esc {
                return vec![Effect::CancelLoad];
            }
            if key == Key::Ctrl('q') && self.dialog.is_none() {
                let mut effects = vec![Effect::CancelLoad];
                effects.extend(self.file_key(&key).unwrap_or_default());
                return effects;
            }
            return vec![];
        }
        if let Key::Mouse(m) = key {
            if self.drag_table_size(m) {
                return vec![];
            }
        } else if let Some(t) = self.doc_mut().table.as_mut() {
            t.dragging = None;
        }
        if self.saving == Some(true)
            || self.saving.is_some()
                && matches!(key, Key::Ctrl('q' | 's' | 'w') | Key::CtrlShift('s'))
        {
            self.status = "Save All still running".into();
            return vec![];
        }
        if self.settings.is_some() {
            return self.settings_key(key);
        }
        if self.picker.is_some() {
            return self.picker_key(key);
        }
        if self.completion.is_some() {
            return self.completion_key(key);
        }
        if self.dialog.is_some() {
            if let Key::Mouse(m) = key {
                return self.dialog_mouse(m);
            }
            return self.dialog_key(key);
        }
        if self.menu.is_some() {
            return self.menu_key(key);
        }
        if self.naming().is_some()
            && !self.terminal.focused
            && !self.explorer.focused
            && self.explorer.modal.is_none()
            && !self.panel.visible
        {
            return self.name_key(&key);
        }
        if self.doc().folder.as_ref().is_some_and(|f| f.look.is_some())
            && let Some(effects) = self.preview_key(&key)
        {
            return effects;
        }
        if self
            .doc()
            .folder
            .as_ref()
            .is_some_and(|f| f.location.is_some())
            && let Some(effects) = self.location_key(&key)
        {
            return effects;
        }
        if self.doc().folder.as_ref().is_some_and(|f| f.drop_pending)
            && !matches!(key,Key::Mouse(m) if !m.pressed || m.button==crate::input::Button::None)
        {
            self.doc_mut().folder.as_mut().unwrap().drop_pending = false;
            if key == Key::Esc {
                return vec![];
            }
        }
        if self
            .doc()
            .picture
            .as_ref()
            .is_some_and(|p| p.dragging || p.panel.drag.is_some())
            && let Key::Mouse(m) = key
        {
            return self.picture_mouse(m).unwrap_or_default();
        }
        if self.file_work
            && !self.terminal.focused
            && self.explorer.modal.is_none()
            && (self.explorer.focused || self.doc().folder.is_some())
            && (key == Key::Esc
                || matches!(&key,Key::Mouse(m) if m.pressed && m.y+1==self.rows && m.x<12))
        {
            return vec![Effect::CancelFiles];
        }
        if self.transfer.active.is_some()
            && !self.terminal.focused
            && self.explorer.modal.is_none()
            && (self.explorer.focused || self.doc().folder.is_some())
            && (key == Key::Esc
                || matches!(&key,Key::Mouse(m) if m.pressed && m.y+1==self.rows && m.x<21))
        {
            return vec![Effect::CancelTransfer];
        }
        if shortcuts
            && self.explorer.modal.is_none()
            && let Some(effects) = self.terminal_key(&key)
        {
            return effects;
        }
        if key == Key::Ctrl(',') {
            return self.settings_key(key);
        }
        if let Some(effects) = self.workspace_key(&key) {
            return effects;
        }
        if matches!(key, Key::Mouse(_))
            && self.doc().folder.as_ref().is_some_and(|f| f.drag.is_some())
            && let Some(effects) = self.folder_key(&key)
        {
            return effects;
        }
        if let Some(effects) = self.tree_dispatch(&key) {
            if self.explorer.focused
                && self.doc().folder.is_some()
                && matches!(key, Key::Nav(_, _) | Key::Mouse(_))
                && let Some(node) = self.explorer.panel.as_ref().and_then(|tree| tree.node())
            {
                let path = node.entry.path.clone();
                if let Some(f) = self.doc_mut().folder.as_mut()
                    && f.naming.is_none()
                    && path.parent() == Some(&f.dir)
                {
                    f.reveal(&path);
                    self.ensure_visible()
                }
            }
            return effects;
        }
        if self.doc().folder.is_some()
            && let Some(effects) = self.folder_key(&key)
        {
            if let Some(f) = self.docs[self.active].folder.as_ref()
                && let Some(entry) = f.active()
                && f.naming.is_none()
                && entry.kind != crate::folder::Kind::Parent
                && let Some(tree) = self.explorer.panel.as_mut()
            {
                tree.reveal(&entry.path)
            }
            return effects;
        }
        if self.graphics_key(&mut key) {
            return vec![];
        }
        if let Some(effects) = self.page_key(&key) {
            return effects;
        }
        if let Some(effects) = self.vector_key(&key) {
            return effects;
        }
        if let Some(effects) = self.problem_key(&key) {
            return effects;
        }
        if matches!(key, Key::Function(12, _)) {
            return self.definition(self.doc().cursor);
        }
        if self.navigation_key(&key) {
            return vec![];
        }
        if self.doc().image.is_some()
            && let Some(effects) = self.image_key(&key)
        {
            return effects;
        }
        if let Some(effects) = self.reader_key(&key) {
            return effects;
        }
        if self.doc().pager.is_some()
            && let Some(effects) = self.pager_key(&key)
        {
            return effects;
        }
        if let Key::Alt('t' | 'T') = key {
            if self.doc().pager.is_some() {
                return vec![];
            }
            let d = self.doc_mut();
            d.commit_table_edit();
            self.status = if let Some(t) = d.table.take() {
                d.cursor = t.text_position(&d.buffer);
                "Plain-text mode".into()
            } else {
                d.open_table()
                    .map_or_else(String::from, |_| "Table mode".into())
            };
            self.ensure_visible();
            return vec![];
        }

        if self.doc().table.is_some()
            && let Some(effects) = self.table_key(&key)
        {
            return effects;
        }
        if let Key::Nav(n @ (Nav::Home | Nav::End), m) = key
            && m.ctrl
        {
            let line = if n == Nav::Home {
                0
            } else {
                self.doc().buffer.lines() - 1
            };
            if line.abs_diff(self.doc().cursor.line) > 5 {
                self.push_navigation()
            }
        }
        if let Key::Mouse(m) = key {
            return self.mouse(m);
        }
        if self.menu_shortcuts(&key) {
            return vec![];
        }
        if matches!(key, Key::Ctrl('p') | Key::CtrlShift('p') | Key::CtrlTab) {
            return self.start_picker(key == Key::CtrlShift('p'), key == Key::CtrlTab);
        }
        if let Some(effects) = self.file_key(&key) {
            return effects;
        }
        let v = self.layout().view;
        let doc = &mut self.docs[self.active];
        let mut effects = Vec::new();
        let mut desired = false;
        let mut follow = true;
        self.status.clear();
        match key {
            Key::Ctrl('r') if doc.readonly => self.status = "File is read-only".into(),
            Key::Ctrl('f' | 'r') => {
                self.open_find(key == Key::Ctrl('r'));
                return effects;
            }
            Key::Function(3, m) => {
                self.find(m.shift, false);
                return effects;
            }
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
            Key::Ctrl('_' | '/') => {
                if !doc.toggle_comment() {
                    self.status = "No comment syntax known for this file type".into()
                }
                desired = true;
            }
            Key::Ctrl(' ') => {
                self.start_completion();
                return vec![];
            }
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
                let revision = doc.revision;
                doc.join_lines();
                desired = revision != doc.revision;
            }
            Key::Nav(nav @ (Nav::Up | Nav::Down), m) if m.alt => {
                let revision = doc.revision;
                if m.shift {
                    doc.duplicate(nav == Nav::Down)
                } else {
                    doc.move_lines(nav == Nav::Down)
                }
                desired = revision != doc.revision;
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

pub fn thumb(track: usize, total: usize, offset: usize) -> (usize, usize) {
    let len = (track * track / total.max(1)).clamp(1, track.max(1));
    let max = total.saturating_sub(track).max(1);
    let pos = (offset.min(max) * track.saturating_sub(len) + max / 2) / max;
    (pos, len)
}

pub use crate::menu::positions as menu_positions;
pub const HINTS: [(&str, &str); 9] = [
    ("^S", "Save"),
    ("^O", "Open"),
    ("^F", "Find"),
    ("^G", "Go To"),
    ("^Z", "Undo"),
    ("^X", "Cut"),
    ("^V", "Paste"),
    ("^Q", "Quit"),
    ("F10", "Menu"),
];

pub fn hint_positions(
    e: &Editor,
) -> impl Iterator<Item = (usize, &'static str, &'static str)> + use<> {
    let mut x = 1;
    let hints = if let Some(field) = e.naming() {
        [
            ("Enter", if field.creating() { "Create" } else { "Rename" }),
            ("Esc", "Cancel"),
            ("^A", "Select All"),
            ("^X", "Cut"),
            ("^C", "Copy"),
            ("^V", "Paste"),
            ("^Z", "Reset"),
            ("Tab", "Accept"),
            ("F10", "Menu"),
        ]
    } else if let Some(upload) = e.transfer.active.filter(|_| !e.file_work) {
        [
            (
                "Esc",
                if upload {
                    "StopAfterFile"
                } else {
                    "StopTransfer"
                },
            ),
            ("^O", "Open"),
            ("^P", "Files"),
            ("^S", "Save"),
            ("^Z", "Undo"),
            ("^C", "Copy"),
            ("^V", "Paste"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else if e.file_work {
        [
            ("Esc", "Stop"),
            ("^O", "Open"),
            ("^P", "Files"),
            ("^S", "Save"),
            ("^Z", "Undo"),
            ("^C", "Copy"),
            ("^V", "Paste"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else if let Some(f) = e.doc().folder.as_ref() {
        if let Some(q) = &f.look {
            [
                ("Space", "Close"),
                ("Enter", "Open"),
                (if f.details { "↑" } else { "←" }, "Previous"),
                (if f.details { "↓" } else { "→" }, "Next"),
                if q.pages > 1 {
                    ("PgUp", "PrevPage")
                } else {
                    ("Home", "First")
                },
                if q.pages > 1 {
                    ("PgDn", "NextPage")
                } else {
                    ("End", "Last")
                },
                ("Esc", "Close"),
                ("^Q", "Quit"),
                ("F10", "Menu"),
            ]
        } else {
            [
                ("Enter", "Open"),
                ("Space", "QuickLook"),
                if f.marks.len() > 1 {
                    ("Esc", "Unmark")
                } else {
                    ("F2", "Rename")
                },
                ("^L", "Go To"),
                ("A+S", "Sort"),
                if f.details {
                    ("^1", "Icons")
                } else {
                    ("^2", "Details")
                },
                ("^V", "Paste"),
                ("^Q", "Quit"),
                ("F10", "Menu"),
            ]
        }
    } else if e.editing_picture() {
        let p = e.doc().picture.as_ref().unwrap();
        [
            (
                if p.text.is_some() || p.cropping {
                    "Enter"
                } else {
                    "E"
                },
                if p.text.is_some() {
                    "Place"
                } else if p.cropping {
                    "Apply"
                } else {
                    "Done"
                },
            ),
            ("^S", "Save"),
            ("^Z", "Undo"),
            ("^Y", "Redo"),
            ("Tab", "Tools"),
            ("^C", "Copy"),
            ("0", "Fit"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else if let Some(p) = e.doc().pages() {
        [
            ("Alt+T", "Text"),
            ("w", if p.width { "Page" } else { "Width" }),
            ("s", if p.select { "Zoom" } else { "Select" }),
            ("0", "Fit"),
            ("^G", "Page"),
            ("^F", "Find"),
            ("^C", "Copy"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else if e.doc().showing_vector() {
        [
            ("Alt+T", "Source"),
            ("0", "Fit"),
            ("w", "Width"),
            ("+", "Zoom In"),
            ("-", "Zoom Out"),
            ("a", "Mode"),
            ("^S", "Save"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else if let Some(img) = &e.doc().image {
        let pixels = e.image_protocol().is_some();
        let next = match img.mode.next(pixels) {
            crate::formats::image::Mode::Ascii => "ASCII",
            crate::formats::image::Mode::Colour => "Colour",
            crate::formats::image::Mode::Auto => "Pixels",
        };
        [
            ("a", next),
            if pixels && !e.config.readonly {
                ("E", "Edit")
            } else {
                ("w", "Width")
            },
            ("0", "Fit"),
            ("+", "Zoom In"),
            ("-", "Zoom Out"),
            ("^O", "Open"),
            ("^W", "Close"),
            ("^Q", "Quit"),
            ("F10", "Menu"),
        ]
    } else {
        HINTS
    };
    hints.into_iter().map(move |(key, s)| {
        let start = x;
        x += crate::width::cells(key) + s.len() + 3;
        (start, key, s)
    })
}

impl Editor {
    pub fn status_right(&self) -> String {
        let d = self.doc();
        if let Some(f) = &d.folder {
            if let Some(n) = &f.naming {
                return if n.creating() {
                    format!("{}   Folder ", crate::folder::details::counts(f.counts))
                } else {
                    format!(
                        "{}   {}/{}   Folder ",
                        f.facts(false),
                        f.selected + 1,
                        f.entries.len()
                    )
                };
            }
            let pos = (f.selected + 1).min(f.entries.len());
            let mut info = f.facts(self.status.is_empty() && self.cols >= 76);
            if self.config.folder_git
                && f.marks.len() < 2
                && let Some(badge) = f.active().and_then(|file| f.git.badge(file))
            {
                info.push_str(" · ");
                info.push_str(badge.label());
            }
            return format!(
                "{info}   {pos}/{}   {} ",
                f.entries.len(),
                if f.look.is_some() { "FOLDER" } else { "Folder" }
            );
        }
        if let Some(view) = d.vector.as_ref().filter(|v| v.visible) {
            return view.label_page(self.image_protocol().is_some());
        }
        if let Some(img) = &d.image {
            let mode = match img.zoom {
                0 => "Fit",
                1 => "Width",
                2 => "1:1",
                _ => "Zoom",
            };
            return format!(
                "{}×{} {}{}   {mode}   IMAGE/{} ",
                d.photo.as_ref().map_or(img.width, |p| p.full.0),
                d.photo.as_ref().map_or(img.height, |p| p.full.1),
                img.kind,
                self.photo_note(),
                img.mode.label(self.image_protocol().is_some())
            );
        }
        if let Some(r) = &d.reader {
            let kind = if r.show_listing { "ZIP" } else { r.kind.name() };
            let unit = d.unit().map_or_else(String::new, |unit| {
                format!("{unit} {} of {}   ", r.current + 1, r.parts.len())
            });
            if let Some(t) = &d.table {
                return format!(
                    "Cell {}   {}   {unit}{kind} ",
                    t.current.name(),
                    r.parts[r.current].title
                );
            }
            return format!(
                "{unit}Ln {} of {}   {kind} ",
                d.cursor.line + 1,
                d.buffer.lines()
            );
        }
        if let Some(p) = &d.pager {
            return format!(
                "Ln {} of {}   {} MiB   PAGED ",
                d.cursor.line + 1,
                p.total,
                p.bytes / (1024 * 1024)
            );
        }
        if let Some(t) = &d.table {
            let (a, b) = t.rect();
            let cell = if a == b {
                format!("Cell {}", t.current.name())
            } else {
                format!(
                    "{}:{}  {}×{} sel",
                    a.name(),
                    b.name(),
                    b.row - a.row + 1,
                    b.col - a.col + 1
                )
            };
            return format!(
                "{cell}   {} rows x {} cols   TABLE  {} ",
                t.rows(),
                t.cols(),
                d.format.eol.name()
            );
        }
        let p = d.cursor;
        let sel = match d.selection() {
            Some((a, b)) => format!("  Sel {}", d.buffer.offset(b) - d.buffer.offset(a)),
            _ => String::new(),
        };
        format!(
            "{}Ln {}, Col {}{sel}   {}  {}  {} ",
            self.issues.badge,
            p.line + 1,
            p.col + 1,
            if d.overwrite { "OVR" } else { "INS" },
            if d.format.bom { "UTF-8-BOM" } else { "UTF-8" },
            d.format.eol.name()
        )
    }
}
