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
pub(crate) use folder::FolderHover;
#[cfg(test)]
pub(crate) use folder::original_file_clip;
mod follow;
pub use code::Completion;
pub use filter::Filter;
mod graphics;
mod hints;
pub use hints::hint_positions;
#[cfg(test)]
pub(crate) use hints::{original_hint_bar, test_hints};
mod image;
pub(crate) use image::Playback;
mod lifecycle;
mod location;
mod menus;
mod mouse;
pub use mouse::PasteTarget;
mod naming;
mod navigation;
#[cfg(test)]
pub(crate) use navigation::original_navigation;
mod pager;
mod pages;
mod photo;
mod picker;
mod picture;
mod preview;
mod problems;
mod prose;
mod reader;
pub(crate) mod scroll;
pub use problems::{Issues, covering};
mod activity;
mod settings;
mod table;
mod terminal;
mod transfer;
mod tree;
pub(crate) mod vector;
mod workspace;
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
    KeepBoth(Vec<crate::browser::Operation>, Vec<usize>),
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
    HostSplit(PathBuf),
    OpenLink(String),
    ScanErrors,
    Copy,
    Paste,
    PasteMenu(PasteTarget),
    Quit,
    QuitConfirmed,
    Terminal(crate::terminal::Request),
    Jump(PathBuf, crate::buffer::Pos, usize),
    DocumentMatch(PathBuf, crate::search_panel::documents::Destination),
    Search(crate::search_panel::Query),
    Stage(Option<usize>),
    ReplaceOnDisk,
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
impl Layout {
    /// Physical tracks in terminal cells. The document viewport can contain
    /// fewer columns and rows when the text is zoomed.
    pub(crate) fn body_height(self) -> usize {
        self.terminal_top
            .saturating_sub(self.top + usize::from(self.hbar))
            .max(1)
    }
    pub(crate) fn body_width(self) -> usize {
        self.cols
            .saturating_sub(self.left + usize::from(self.vbar))
            .max(1)
    }
}

pub struct Editor {
    pub docs: Vec<Document>,
    next_id: u64,
    pub(crate) retired_large_document: bool,
    pub root: PathBuf,
    pub home: Option<PathBuf>,
    pub sessions: Vec<(PathBuf, String)>,
    /// Newest unique project folders, with one spare if the active
    /// workspace is among them. No per-document session state is retained.
    pub(crate) session_choices: Vec<(PathBuf, PathBuf, String)>,
    pub snapshots: Vec<crate::persistence::Journal>,
    pub explorer: Explorer,
    pub recents: std::collections::VecDeque<PathBuf>,
    /// Last known text positions for paths in the bounded recent menu.
    /// Live document cursors take precedence at persistence time.
    pub(crate) recent_positions: std::collections::BTreeMap<PathBuf, crate::buffer::Pos>,
    pub picker: Option<crate::picker::Picker>,
    pub active: usize,
    pub config: Config,
    pub settings: Option<crate::settings::Settings>,
    pub light_background: bool,
    pub caps: crate::caps::Caps,
    pub saving: Option<bool>,
    pub transfer: crate::transfer::Ui,
    pub file_work: bool,
    pub(crate) file_stopping: bool,
    pub(crate) file_skipped: usize,
    pub follow_override: Option<bool>,
    pub picture_busy: bool,
    pub focused: bool,
    /// Desktop notifications waiting for the driver. See `notify`.
    pub(crate) notices: Vec<String>,
    /// The multiplexer or terminal around us that can split a pane.
    pub split_host: Option<&'static str>,
    pub hint_hover: bool,
    // A click alone does not tell us that the host reports pointer motion.
    motion_seen: bool,
    pointer_alt: bool,
    pub(crate) folder_hover: Option<FolderHover>,
    pub(crate) folder_tip_visible: bool,
    pub text_zoom: usize,
    prose_cache: crate::prose::Cache,
    prose_column: Option<i64>,
    pub faces: crate::vector::font::text::TextFaces,
    pub hover_url: Option<String>,
    pub caret_visible: bool,
    raster: Option<crate::picture::Work>,
    after_raster: Option<picture::AfterRaster>,
    raw_pixel: Option<(usize, usize)>,
    pub loading: Option<(String, usize)>,
    pub rows: usize,
    pub cols: usize,
    pub status: String,
    pub(crate) stats_line: String,
    pub clipboard: String,
    pub dialog: Option<Dialog>,
    pub menu: Option<crate::menu::Menu>,
    pub completion: Option<Completion>,
    drag: mouse::Drag,
    navigation: navigation::Navigation,
    pub search: Search,
    pub issues: Issues,
    pub filters: filter::Filters,
    pub terminal: crate::terminal::Panel,
    pub panel: crate::search_panel::Panel,
    after: After,
}

impl Editor {
    /// Tell the desktop about finished work, but only while the user is
    /// looking at another window. A terminal that never reports focus
    /// counts as focused and stays quiet.
    pub(crate) fn notify(&mut self, message: impl Into<String>) {
        if !self.focused && self.notices.len() < 16 {
            self.notices.push(message.into())
        }
    }
    /// What the window around the editor is called.
    pub fn window_title(&self) -> String {
        let prefix = if self.doc().modified() { "● " } else { "" };
        format!("{prefix}{} — CMeDit", self.doc().name())
    }
    pub fn new(rows: usize, cols: usize, config: Config) -> Self {
        Self {
            docs: vec![Document::default()],
            next_id: 2,
            retired_large_document: false,
            root: PathBuf::from("."),
            home: None,
            sessions: vec![],
            session_choices: vec![],
            snapshots: vec![],
            explorer: Default::default(),
            recents: Default::default(),
            recent_positions: Default::default(),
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
            file_stopping: false,
            file_skipped: 0,
            follow_override: None,
            picture_busy: false,
            focused: true,
            notices: vec![],
            split_host: None,
            hint_hover: false,
            motion_seen: false,
            pointer_alt: false,
            folder_hover: None,
            folder_tip_visible: false,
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
            stats_line: String::new(),
            dialog: None,
            menu: None,
            completion: None,
            drag: Default::default(),
            navigation: Default::default(),
            search: Search::default(),
            issues: Default::default(),
            filters: Default::default(),
            terminal: crate::terminal::Panel::for_host(),
            panel: Default::default(),
            after: After::Stay,
            clipboard: String::new(),
        }
    }
    #[cfg(test)]
    pub(crate) fn selecting_text(&self) -> bool {
        matches!(self.drag, mouse::Drag::Text(_))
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
                wrap: (reading || cfg.wrap) && !table && pager.is_none() && !self.doc().laid_out(),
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
        let mut v = self.layout().view;
        if self.doc_mut().fit_reader(v) {
            if matches!(self.drag, mouse::Drag::Text(_)) {
                self.drag = mouse::Drag::None;
            }
            v = self.layout().view;
            if self.doc().anchor.is_some() {
                self.doc_mut().reveal_reader(v);
            }
        }
        let freeze = self.config.freeze;
        if let Some(t) = self.doc_mut().table.as_mut() {
            t.ensure_visible(v.width, v.height, freeze)
        } else {
            self.doc_mut().ensure_visible(v)
        }
    }
    pub fn resize(&mut self, rows: usize, cols: usize) {
        self.folder_hover = None;
        self.clear_brush_hover();
        if matches!(
            self.drag,
            mouse::Drag::Folder { .. } | mouse::Drag::Scroll(_)
        ) {
            self.drag = mouse::Drag::None;
        }
        self.rows = rows;
        self.cols = cols;
        self.layout_terminal();
    }

    pub fn update(&mut self, key: Key) -> Vec<Effect> {
        let previous = self.doc().id;
        let mut effects = self.dispatch(key, true);
        self.on_switch(previous, &mut effects);
        self.check_brush_hover();
        self.sync_terminal_focus(&mut effects);
        effects
    }

    fn dispatch(&mut self, mut key: Key, shortcuts: bool) -> Vec<Effect> {
        if matches!(key, Key::PasteFailed) {
            self.status = "Not enough memory to paste".into();
            if let Some(d) = self.dialog.as_mut() {
                d.note.clone_from(&self.status);
            }
            return Vec::new();
        }
        if matches!(key, Key::Unknown) {
            return Vec::new();
        }
        let cell = self.pixel_to_cell(&key);
        if let Key::CellMouse(m) = key {
            key = Key::Mouse(m)
        }
        if matches!(
            self.drag,
            mouse::Drag::Folder { .. } | mouse::Drag::Scroll(_)
        ) && !matches!(key, Key::Mouse(_) | Key::Reply(_))
        {
            self.drag = mouse::Drag::None;
            if key == Key::Esc {
                return vec![];
            }
        }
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
        if let (Key::Mouse(m), Some(cell)) = (&mut key, cell) {
            self.raw_pixel = Some((m.x, m.y));
            (m.x, m.y) = cell;
        }
        if let Key::Mouse(m) = key {
            self.terminal.pointer = Some((m.x, m.y));
            self.pointer_alt = m.mods.alt;
            self.motion_seen |= m.drag && m.button == crate::input::Button::None;
            // Hits on chrome and side panels can consume the event
            // before it reaches the canvas.
            if m.button == crate::input::Button::None
                || m.pressed
                    && !m.drag
                    && matches!(
                        m.button,
                        crate::input::Button::Left
                            | crate::input::Button::Middle
                            | crate::input::Button::Right
                    )
            {
                self.clear_brush_hover();
            }
            self.hint_hover =
                m.y + 1 == self.rows && self.hints_active() && self.hint_at(m.x).is_some();
        } else if !matches!(key, Key::Reply(_)) {
            self.hint_hover = false
        }
        if !matches!(key, Key::Reply(_)) && self.folder_motion(&key) {
            return vec![];
        }
        if let Key::Reply(reply) = &key {
            let old = self.caps.pixels();
            self.caps.screen_reply(reply, self.rows, self.cols);
            self.auto_pages();
            if self.terminal.visible || old != self.caps.pixels() {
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
            && self.caps.pixels().is_some()
            && self.loading.is_none()
            && self.dialog.is_none()
        {
            return self.offer_folder();
        }
        if let Key::Focus(on) = key {
            self.focused = on;
            if on {
                self.notices.clear();
                if self.child_has_keys()
                    && let Some(t) = self.terminal.tab_mut()
                {
                    t.attention = false
                }
            }
            self.caret_visible = on;
            if !on && let Some(p) = self.doc_mut().picture.as_mut() {
                p.hover = None
            }
            return self.child_focus(on);
        }
        if matches!(key, Key::Reply(_)) {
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
            .is_some_and(|p| p.pending == Some(crate::picture::Action::Edit))
            && (matches!(key,Key::Char(c) if crate::picture::Tool::key(c).is_some())
                || matches!(key,Key::Mouse(m) if m.button==crate::input::Button::Left && m.pressed && !m.drag && m.y>=self.layout().top && m.x>=self.layout().left))
        {
            let p = self.doc_mut().photo.as_mut().unwrap();
            p.pending = None;
            p.annotating = true;
            self.picture_action(crate::picture::Action::Edit);
        }
        if self
            .doc()
            .photo
            .as_ref()
            .is_some_and(|p| p.pending.is_some())
        {
            if matches!(key, Key::Esc | Key::Ctrl('q')) {
                let p = self.doc_mut().photo.as_mut().unwrap();
                p.pending = None;
                p.cancelled = true;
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
            if let Key::Mouse(m) = key
                && m.y + 1 == self.rows
                && self.hints_active()
                && m.pressed
                && !m.drag
                && m.button == crate::input::Button::Left
                && let Some(press) = self.hint_at(m.x)
            {
                return self.settings_key(press);
            }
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
            let effects = self.menu_key(key);
            if self.menu.is_none()
                && let Some(f) = self.doc_mut().folder.as_mut()
            {
                f.drop_pending = false;
            }
            return effects;
        }
        if let Key::Mouse(m) = key
            && self.explorer.modal.is_none()
            && (self.folder_bar_mouse(m) || self.scrollbar_mouse(m))
        {
            return vec![];
        }
        if let Key::Mouse(m) = key
            && m.y + 1 == self.rows
            && self.hints_active()
        {
            if m.pressed
                && !m.drag
                && m.button == crate::input::Button::Left
                && let Some(press) = self.hint_at(m.x)
            {
                return self.dispatch(press, shortcuts);
            }
            return vec![];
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
        if !self.explorer.focused
            && self.explorer.modal.is_none()
            && !self.panel.visible
            && !self.terminal.focused
            && self
                .doc()
                .folder
                .as_ref()
                .is_some_and(|f| f.search_focused())
            && let Some(mut effects) = self.folder_query(&key)
        {
            if self
                .doc()
                .folder
                .as_ref()
                .is_some_and(|f| f.searching() && !f.search_focused())
            {
                effects.extend(self.sync_folder_selection());
            }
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
        if let Some(stop) = self.work_escape()
            && (key == Key::Esc
                || matches!(&key,Key::Mouse(m) if m.pressed && m.y+1==self.rows && m.x<if stop==Effect::CancelFiles {12}else{21}))
        {
            return vec![stop];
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
        if let Some(mut effects) = self.tree_dispatch(&key) {
            if self.explorer.focused
                && self.explorer.modal.is_none()
                && self.doc().folder.is_some()
                && effects.is_empty()
                && self.menu.is_none()
                && matches!(key, Key::Nav(_, _) | Key::Mouse(_))
            {
                effects.extend(self.follow_tree_selection());
            }
            return effects;
        }
        if self.doc().folder.is_some()
            && let Some(mut effects) = self.folder_key(&key)
        {
            effects.extend(self.sync_folder_selection());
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
            self.status = if d.table.is_some() {
                d.close_table();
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
        // Only edits, cursor movement and layout actions follow the
        // caret. Copy and an empty undo stack must not pan the viewport.
        let revision = doc.revision;
        let mut desired = false;
        let mut follow = false;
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
            Key::Ctrl('a') => {
                doc.select_all();
                follow = true;
            }
            Key::Ctrl('c') => {
                if doc.copy_clipboard(&mut self.clipboard).is_err() {
                    self.status = "Not enough memory to copy".into();
                    return effects;
                }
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
                // Wrapped rows use their own horizontal origin. Keep
                // both offsets so toggling back restores the same view.
                doc.top.segment = 0;
                self.status = if self.config.wrap {
                    "Word wrap on"
                } else {
                    "Word wrap off"
                }
                .into();
            }
            Key::Alt('l' | 'L') => {
                self.config.numbers = !self.config.numbers;
                follow = true;
            }
            Key::Ctrl(']') => {
                if let Some((_, target)) = doc.buffer.brackets(doc.cursor) {
                    doc.move_to(target, false);
                    desired = true;
                    follow = true;
                } else {
                    self.status = "No matching bracket".into()
                }
            }
            Key::Nav(nav, m)
                if nav != Nav::Delete
                    && (m.ctrl || !(m.alt && matches!(nav, Nav::Up | Nav::Down))) =>
            {
                doc.navigate(nav, m, v);
                follow = !(m.ctrl && matches!(nav, Nav::Up | Nav::Down));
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
                if doc.copy_clipboard(&mut self.clipboard).is_err() {
                    self.status = "Not enough memory to cut".into();
                    return effects;
                }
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
                desired = doc.revision != revision;
            }
            Key::Ctrl(' ') => {
                self.start_completion();
                return vec![];
            }
            Key::Tab | Key::BackTab => {
                desired = key == Key::Tab && doc.selection().is_none();
                doc.tab(key == Key::BackTab, self.config.spaces, v)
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
            Key::Paste(ref mut s) | Key::Truncated(ref mut s) if !s.is_empty() => {
                match doc.paste(std::mem::take(s)) {
                    Err(msg) => self.status = msg.into(),
                    Ok(()) => {
                        desired = true;
                        self.status = if matches!(key, Key::Truncated(_)) {
                            "Paste was too large — only the first part was inserted"
                        } else {
                            "Pasted"
                        }
                        .into();
                    }
                }
            }
            Key::Ctrl('d') => {
                doc.duplicate(true);
                desired = true;
            }
            Key::CtrlShift('k') => {
                doc.delete_lines();
                desired = true;
            }
            Key::Alt('s' | 'S') => self.status = "Sort by column is available in table view".into(),
            Key::Alt('j' | 'J') | Key::Ctrl('j') => {
                doc.join_lines();
                desired = revision != doc.revision;
            }
            Key::Nav(nav @ (Nav::Up | Nav::Down), m) if m.alt => {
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
        if follow || doc.revision != revision {
            self.ensure_visible()
        }
        effects
    }
}

pub fn thumb(track: usize, total: usize, offset: usize) -> (usize, usize) {
    view_thumb(track, track, total, offset)
}
pub(crate) fn view_thumb(
    track: usize,
    shown: usize,
    total: usize,
    offset: usize,
) -> (usize, usize) {
    let len =
        ((track as u128 * shown as u128 / total.max(1) as u128) as usize).clamp(1, track.max(1));
    let max = total.saturating_sub(shown).max(1);
    let pos = ((offset.min(max) as u128 * track.saturating_sub(len) as u128 + (max / 2) as u128)
        / max as u128) as usize;
    (pos, len)
}

impl Editor {
    /// A command can temporarily displace an integrity warning. Restore
    /// it on the next idle status bar, including queued opens and tab
    /// switches, without copying the text every frame.
    pub(crate) fn status_message(&self) -> &str {
        if !self.status.is_empty() {
            return &self.status;
        }
        let d = self.doc();
        d.image_warning
            .or_else(|| d.reader.as_ref()?.note.as_deref())
            .unwrap_or_default()
    }

    /// Keep the clickable fields in sync with the status line. Give
    /// messages room before showing optional reader diagnostics.
    pub(crate) fn status_bar(&self) -> (String, usize, String) {
        let d = self.doc();
        let tabs = if self.docs.len() > 1 {
            format!("[{}/{}] ", self.active + 1, self.docs.len())
        } else {
            String::new()
        };
        let left = format!(
            " {} {}{}{}",
            if d.modified() { '●' } else { ' ' },
            tabs,
            d.name(),
            if d.readonly
                && (d.image.is_none() || self.image_protocol().is_none() || self.config.readonly)
            {
                " [RO]"
            } else {
                ""
            }
        );
        let mut right = self.status_right();
        if self.prose_view().is_some() {
            right = format!("Prose   {right}")
        }
        if self.strip_metrics().is_some() && self.text_zoom != 100 {
            right = format!("{}%   {right}", self.text_zoom)
        }
        let message = self.status_message();
        // A graphical Word page can still have a cached reflow layout.
        // Shorten only the text reader's diagnostics for a long message.
        if !d.showing_vector()
            && d.laid_out()
            && !message.is_empty()
            && crate::width::cells(&left)
                + crate::width::cells(&right)
                + crate::width::cells(message)
                + 4
                > self.cols
        {
            let reader = d.reader.as_ref().unwrap();
            let unit = d.unit_status(reader);
            right = format!(
                "{unit}Ln {} of {}   {} ",
                d.top.line + 1,
                d.buffer.lines(),
                reader.kind.name()
            );
        }
        (left, 3 + tabs.len(), right)
    }
    pub fn status_right(&self) -> String {
        let d = self.doc();
        if let Some(f) = &d.folder {
            let placeholder = f.naming.as_ref().and_then(|n| n.index);
            if placeholder == Some(f.selected) {
                return format!("{}   FOLDER ", crate::folder::details::counts(f.counts));
            }
            let total = f
                .entries
                .len()
                .saturating_sub(usize::from(placeholder.is_some()));
            let pos = (f.selected + 1 - usize::from(placeholder.is_some_and(|i| i < f.selected)))
                .min(total);
            let tail = format!("   {pos}/{total}   FOLDER ");
            let mut info = f.facts(true);
            // Repeating the breadcrumb may be clipped. Real messages,
            // including copy progress and its cancel key, take priority.
            let repeated = self
                .status
                .strip_prefix("Folder ")
                .is_some_and(|path| std::path::Path::new(path) == f.dir);
            let note = if repeated {
                0
            } else {
                crate::width::cells(&self.status)
            };
            let left = crate::width::cells(&d.name()) + if self.docs.len() > 1 { 18 } else { 12 };
            if note > 0 && note + left + tail.len() + crate::width::cells(&info) > self.cols {
                info = f.facts(false);
            }
            if self.config.folder_git
                && f.marks.len() < 2
                && let Some(badge) = f.active().and_then(|file| f.git.badge(file))
            {
                let git = badge.summary();
                let room = self
                    .cols
                    .saturating_sub(crate::width::cells(&git) + tail.len() + 3);
                if crate::width::cells(&info) > room {
                    info = f.facts(false);
                }
                if crate::width::cells(&info) > room {
                    return format!("{git}{tail}");
                }
                info.push_str(" · ");
                info.push_str(&git);
            }
            return format!("{info}{tail}");
        }
        if let Some(view) = d.vector.as_ref().filter(|v| v.visible) {
            return view.label_page(self.image_protocol().is_some(), self.vector_grid());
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
            let mut unit = d.unit_status(r);
            // This block shares its one-cell-per-character geometry with
            // status hit testing. The open/jump message retains the full title.
            let title = || {
                let s = crate::width::take_cells(&r.parts[r.current].title, 24);
                if s.is_empty() || !s.chars().all(|c| crate::width::char_width(c) == 1) {
                    String::new()
                } else {
                    format!("{s}   ")
                }
            };
            if let Some(t) = &d.table {
                return format!("Cell {}   {}{unit}{kind} ", t.current.name(), title());
            }
            if !r.show_listing
                && r.kind == crate::formats::Kind::Epub
                && self.cols >= 90
                && self.status.is_empty()
            {
                unit.push_str(&title());
            }
            if let Some(layout) = r
                .view()
                .formatted
                .as_ref()
                .filter(|l| l.ready() && !r.show_listing)
            {
                let sel = match d.selection() {
                    Some((a, b)) if a.line == b.line => format!("   {} sel", b.col - a.col),
                    Some((a, b)) => format!("   {} lines sel", b.line - a.line + 1),
                    None => String::new(),
                };
                let label = if d.is_rtf_preview() {
                    "FORMATTED"
                } else {
                    kind
                };
                return format!(
                    "{unit}Ln {} of {}{sel}   {} paras   {label} ",
                    d.top.line + 1,
                    d.buffer.lines(),
                    layout.count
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
            "{}{}Ln {}, Col {}{sel}   {}  {}  {} ",
            if self.config.debug_stats {
                &self.stats_line
            } else {
                ""
            },
            self.issues.badge,
            p.line + 1,
            p.col + 1,
            if d.overwrite { "OVR" } else { "INS" },
            if d.format.bom { "UTF-8-BOM" } else { "UTF-8" },
            d.format.eol.name()
        )
    }
}

#[test]
fn clipboard_reuses_a_large_selection_and_shrinks_when_copying_one_line() {
    let mut e = Editor::new(40, 120, Config::default());
    let text = format!("first 🐚\n{}", "note\n".repeat(180_000));
    e.doc_mut().buffer = crate::buffer::Buffer::new(&text);
    e.doc_mut().select_all();
    e.update(Key::Ctrl('c'));
    assert_eq!(e.clipboard, text);
    let storage = e.clipboard.as_ptr();
    e.update(Key::Ctrl('c'));
    assert_eq!(storage, e.clipboard.as_ptr());
    e.doc_mut().move_to(crate::buffer::Pos::ZERO, false);
    e.update(Key::Ctrl('c'));
    assert_eq!(e.clipboard, "first 🐚\n");
    assert!(e.clipboard.capacity() < 1024);
}

#[test]
fn a_large_paste_is_one_undoable_edit_and_failure_keeps_the_selection() {
    let mut e = Editor::new(40, 120, Config::default());
    e.doc_mut().buffer = crate::buffer::Buffer::new("original");
    e.doc_mut().select_all();
    let selection = e.doc().selection();
    let revision = e.doc().revision;
    e.update(Key::PasteFailed);
    assert_eq!(e.doc().selection(), selection);
    assert_eq!(e.doc().revision, revision);
    let pasted = "🐚\r\n".repeat(190_000);
    e.update(Key::Paste(pasted));
    assert_eq!(e.doc().cursor, crate::buffer::Pos::start(190_000));
    assert_eq!(e.doc().buffer.bytes(), 950_000);
    e.update(Key::Ctrl('z'));
    assert_eq!(e.doc().buffer.text(), "original");
    e.update(Key::Ctrl('y'));
    assert_eq!(e.doc().buffer.lines(), 190_001);
}

#[cfg(test)]
#[path = "../tests/original/picture_ui.rs"]
pub(crate) mod original_picture_ui;

#[cfg(test)]
#[path = "../tests/original/scroll.rs"]
pub(crate) mod original_scroll;

#[cfg(test)]
#[path = "../tests/original/doc_search.rs"]
pub(crate) mod original_doc_search;

#[cfg(test)]
#[path = "../tests/original/rtf.rs"]
pub(crate) mod original_rtf;

#[cfg(test)]
#[path = "../tests/original/readers.rs"]
pub(crate) mod original_readers;

#[cfg(test)]
#[path = "../tests/original/activity.rs"]
pub(crate) mod original_activity;
