//! Two front ends drive the same editor. A repaint of an unchanged native
//! window is free unless its contents were exposed by the window manager.
use super::{Decoder, Editor, Input, Key, Renderer, Terminal, terminal::Shells};
use crate::{
    platform::{
        gui::{self, Event, Window},
        pty,
    },
    render::gui::Surface,
};
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};

pub(super) enum Display {
    /// The last member is the window title the terminal was given.
    Tty(Terminal, Box<Renderer>, String),
    Native {
        window: Window,
        surface: Box<Surface>,
        expose: bool,
        pending: bool,
    },
}
pub(super) enum Batch {
    Keys(Vec<Key>),
    Refresh,
    Idle,
    End,
}

/// Coalesce large disposals into one trim after repaint. Keep the
/// directory check constant-time, even during a large tree scan.
#[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
#[derive(Default)]
pub(super) struct Reclaim {
    files: usize,
}

#[cfg(any(test, all(target_os = "linux", target_env = "gnu")))]
impl Reclaim {
    pub(super) fn after_frame(&mut self, editor: &mut Editor) -> bool {
        let doc = editor.doc();
        let files = editor.explorer.modal.as_ref().map_or(0, |t| t.rows.len())
            + editor.explorer.panel.as_ref().map_or(0, |t| t.rows.len())
            + editor.picker.as_ref().map_or(0, |p| p.entries.len())
            + doc
                .folder
                .as_ref()
                .and_then(|f| f.search.as_ref())
                .map_or(0, |s| s.picker.entries.len());
        let dismissed = std::mem::replace(&mut self.files, files) >= files + 4096;

        let closed = std::mem::take(&mut editor.retired_large_document);
        let discarded = std::mem::take(&mut editor.doc_mut().discarded_large_redo);
        closed || discarded || dismissed
    }
}

/// A poll may end early for a frame, a child PTY or a worker wakeup.
/// Only elapsed time since the last input can resolve an ambiguous key.
#[derive(Default)]
pub(super) struct Reader {
    decoder: Decoder,
    deadline: Option<Instant>,
    eof: bool,
}

impl Reader {
    pub fn pending_escape(&self) -> bool {
        self.decoder.pending_escape()
    }
    /// A completed result can still be cancelled until the editor takes
    /// it. In particular a prepared picture owns an unpublished temp file.
    pub fn cancellable<T>(&self, worker: &mut crate::jobs::Worker<T>) -> Option<T> {
        if self.pending_escape() {
            None
        } else {
            worker.receive()
        }
    }
    fn timeout(&self, budget: i32, now: Instant) -> i32 {
        let Some(end) = self.deadline else {
            return budget;
        };
        let ns = end.saturating_duration_since(now).as_nanos();
        budget.min(ns.div_ceil(1_000_000) as i32)
    }
    fn bytes(&mut self, b: &[u8], transferring: bool, now: Instant) -> Batch {
        let keys = self.decoder.feed(b, false);
        self.deadline = self
            .decoder
            .delay_ms(transferring)
            .map(|ms| now + Duration::from_millis(ms));
        Batch::Keys(keys)
    }
    fn finish(&mut self) -> Batch {
        self.eof = true;
        self.deadline = None;
        let keys = self.decoder.finish();
        if keys.is_empty() {
            Batch::End
        } else {
            Batch::Keys(keys)
        }
    }
    fn idle(&mut self, now: Instant) -> Batch {
        if self.deadline.is_some_and(|end| now >= end) {
            self.deadline = None;
            Batch::Keys(self.decoder.feed(&[], true))
        } else {
            Batch::Idle
        }
    }
}

impl Display {
    pub fn open(native: bool) -> io::Result<Self> {
        if native {
            Ok(Self::Native {
                window: Window::open()?,
                surface: Box::default(),
                expose: true,
                pending: false,
            })
        } else {
            Ok(Self::Tty(Terminal::enter()?, Box::default(), String::new()))
        }
    }
    /// The ioctl provides a fallback cell size even on a silent host.
    /// Prefer an explicit CSI 16t answer and never infer graphics support.
    pub fn resize(&self, e: &mut Editor) -> bool {
        let old = e.caps.cell_size();
        let (rows, cols) = match self {
            Self::Tty(term, ..) => {
                let (grid, cell) = term.geometry();
                e.caps.set_fallback_cell(cell);
                grid
            }
            Self::Native { window, .. } => {
                let (w, h) = window.size();
                ((h / gui::CELL.1).max(1), (w / gui::CELL.0).max(1))
            }
        };
        let changed = (rows, cols) != (e.rows, e.cols) || old != e.caps.cell_size();
        if changed {
            e.resize(rows, cols);
        }
        changed
    }
    pub fn invalidate(&mut self) {
        match self {
            Self::Tty(_, r, _) => r.invalidate(),
            Self::Native { expose, .. } => *expose = true,
        }
    }
    pub fn refocus(&mut self) {
        match self {
            Self::Tty(_, r, _) => r.refocus(),
            Self::Native { expose, .. } => *expose = true,
        }
    }
    pub fn highlighting(&mut self) -> &mut crate::render::highlight::Highlight {
        match self {
            Self::Tty(_, r, _) => &mut r.highlight,
            Self::Native { surface, .. } => &mut surface.highlight,
        }
    }
    pub fn needs_glyphs(&self) -> bool {
        match self {
            Self::Tty(_, r, _) => r.needs_glyphs(),
            Self::Native { surface, .. } => surface.needs_glyphs(),
        }
    }
    pub fn pending(&self) -> bool {
        matches!(self, Self::Native { pending: true, .. })
    }
    pub fn graphics_stats(&self) -> crate::render::transport::Stats {
        match self {
            Self::Tty(_, r, _) => r.graphics_stats,
            Self::Native { .. } => Default::default(),
        }
    }
    pub fn frame(
        &mut self,
        e: &Editor,
        out: &mut impl Write,
        local: Option<&mut dyn crate::render::transport::Local>,
    ) -> io::Result<usize> {
        match self {
            Self::Tty(_, r, shown) => {
                let title = e.window_title();
                if *shown != title {
                    Terminal::title(out, &title)?;
                    *shown = title;
                }
                let bytes = r.write_frame(e, out, local)?;
                out.flush()?;
                Ok(bytes)
            }
            Self::Native {
                window,
                surface,
                expose,
                pending,
            } => {
                window.title(&e.window_title());
                let size = window.size();
                let damage = surface.frame(e, size, *expose || *pending);
                *expose = false;
                if !damage.is_empty() {
                    *pending = !window.present(surface.image(), &damage)?;
                    if !*pending {
                        return Ok(damage.iter().map(|r| r.w * r.h * 4).sum());
                    }
                }
                Ok(0)
            }
        }
    }
    pub fn finish(&self, out: &mut impl Write) {
        if let Self::Tty(_, r, _) = self {
            let _ = out.write_all(r.teardown().as_bytes());
        }
    }
    pub fn read(
        &mut self,
        reader: &mut Reader,
        data: &mut [u8],
        timeout: i32,
        shells: &Shells,
        transferring: bool,
    ) -> io::Result<Batch> {
        match self {
            Self::Tty(term, ..) => {
                if reader.eof {
                    return Ok(Batch::End);
                }
                // On expiry poll once without blocking. A continuation
                // may already be queued after a slow frame.
                let wait = reader.timeout(timeout, Instant::now());
                Ok(match pty::wait(term, data, wait, shells.streams())? {
                    Input::Eof => reader.finish(),
                    Input::Timeout | Input::Child => reader.idle(Instant::now()),
                    Input::Bytes(n) => reader.bytes(&data[..n], transferring, Instant::now()),
                })
            }
            Self::Native {
                window,
                expose,
                pending,
                ..
            } => {
                let wait = if *pending || shells.streams().next().is_some() {
                    timeout.min(8)
                } else {
                    timeout
                };
                Ok(match window.poll(wait) {
                    Event::Idle => Batch::Idle,
                    Event::Expose => {
                        *expose = true;
                        Batch::Refresh
                    }
                    Event::Disconnect => Batch::End,
                    Event::Input(key) => Batch::Keys(vec![key]),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_tabs_does_not_release_an_open_picture() {
        let mut editor = Editor::new(40, 120, crate::config::Config::default());
        let mut view = crate::vector::view::View::svg(false);
        view.scene_bytes = 2 << 20;
        let old = editor.doc().id;
        editor.doc_mut().vector = Some(view);
        let mut reclaim = Reclaim::default();
        assert!(!reclaim.after_frame(&mut editor));
        assert!(!reclaim.after_frame(&mut editor));
        let mut text = crate::document::Document::default();
        text.id = old + 1;
        editor.docs.push(text);
        editor.active = 1;
        assert!(!reclaim.after_frame(&mut editor));
        editor.active = 0;
        assert!(!reclaim.after_frame(&mut editor));
        editor.update(Key::Ctrl('w'));
        assert!(reclaim.after_frame(&mut editor));
        assert!(!reclaim.after_frame(&mut editor));
    }

    #[test]
    fn one_batch_can_switch_and_close_or_undo_and_discard_before_repaint() {
        let mut e = Editor::new(40, 120, crate::config::Config::default());
        let mut reclaim = Reclaim::default();
        e.update(Key::Ctrl('n'));
        e.doc_mut().buffer = crate::buffer::Buffer::new(&"x".repeat(600_000));
        e.doc_mut().mark_saved();
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Alt('1'));
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Alt('2'));
        e.update(Key::Ctrl('w'));
        assert_eq!(e.docs.len(), 1);
        assert!(reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Paste("x".repeat(600_000)));
        e.update(Key::Ctrl('z'));
        e.update(Key::Char('y'));
        assert!(reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
    }

    #[test]
    fn closing_a_large_paste_after_undo_releases_pages_once() {
        let mut e = Editor::new(40, 120, crate::config::Config::default());
        let mut reclaim = Reclaim::default();
        for _ in 0..2 {
            e.update(Key::Ctrl('n'));
            assert!(!reclaim.after_frame(&mut e));
            e.update(Key::Ctrl('w'));
            assert!(!reclaim.after_frame(&mut e));
        }
        e.update(Key::Ctrl('n'));
        e.update(Key::Paste("ě".repeat(300_000)));
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Ctrl('z'));
        assert!(e.doc().buffer.is_empty());
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Ctrl('y'));
        assert_eq!(e.doc().buffer.bytes(), 600_000);
        e.update(Key::Ctrl('z'));
        e.update(Key::Ctrl('w'));
        assert!(reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
    }

    #[test]
    fn a_new_edit_discards_a_large_redo_but_redo_itself_does_not() {
        let mut e = Editor::new(40, 120, crate::config::Config::default());
        let mut reclaim = Reclaim::default();
        e.update(Key::Paste("a".repeat(600_000)));
        assert!(!reclaim.after_frame(&mut e));
        for key in [Key::Ctrl('z'), Key::Ctrl('y'), Key::Ctrl('z')] {
            e.update(key);
            assert!(!reclaim.after_frame(&mut e));
        }
        e.update(Key::Char('x'));
        assert_eq!(e.doc().history_depths().1, 0);
        assert!(reclaim.after_frame(&mut e));
        e.update(Key::Char('y'));
        assert!(!reclaim.after_frame(&mut e));
    }

    #[test]
    fn release_large_file_lists_only_when_dismissed_or_collapsed() {
        use crate::browser::{Entry, Target};
        let mut e = Editor::new(40, 120, crate::config::Config::default());
        let mut reclaim = Reclaim::default();
        let files = vec![
            Entry {
                path: "/w/path".into(),
                dir: false,
                bytes: 0
            };
            4096
        ];
        e.listed(Target::Open, "/w".into(), files, true);
        assert!(!reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Esc);
        assert!(reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
        e.folder_ready("/w".into(), vec![], crate::folder::Visit::Open);
        let folder = e.doc_mut().folder.as_mut().unwrap();
        folder.start_search();
        let search = folder.search.as_mut().unwrap();
        search
            .picker
            .add_files((0..4096).map(|i| format!("/w/{i}").into()).collect());
        assert!(!reclaim.after_frame(&mut e));
        e.doc_mut().folder.as_mut().unwrap().close_search();
        assert!(reclaim.after_frame(&mut e));
        assert!(!reclaim.after_frame(&mut e));
    }

    #[test]
    fn a_reader_can_have_a_small_visible_section_and_a_large_archive() {
        use crate::formats::{Kind, Reader, Section};
        let mut e = Editor::new(40, 120, crate::config::Config::default());
        let mut reclaim = Reclaim::default();
        let mut doc = crate::document::Document::reader(Reader::new(
            Kind::Zip,
            vec![Section::text("Root", "contents")],
        ));
        doc.id = e.doc().id + 1;
        e.docs.push(doc);
        e.active = 1;
        assert!(!reclaim.after_frame(&mut e));
        e.update(Key::Ctrl('w'));
        assert!(reclaim.after_frame(&mut e));
    }

    #[test]
    fn eof_drains_an_unterminated_paste_once() {
        let mut r = Reader::default();
        r.bytes(b"\x1b[200~tail", false, Instant::now());
        assert!(matches!(r.finish(),Batch::Keys(v) if v==[Key::Paste("tail".into())]));
        assert!(r.eof && matches!(r.finish(), Batch::End));
    }
    #[test]
    fn repaint_budgets_do_not_expire_or_extend_the_escape_timer() {
        let mut r = Reader::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        r.bytes(b"\x1b", false, start);
        assert_eq!(r.timeout(1, start), 1);
        for ms in 1..25 {
            assert!(matches!(r.idle(at(ms)), Batch::Idle));
            assert_eq!(r.timeout(100, at(ms)), 25 - ms as i32);
        }
        assert!(matches!(r.idle(at(25)), Batch::Keys(keys) if keys == [Key::Esc]));
        assert_eq!(r.timeout(100, at(25)), 100);
        assert!(matches!(r.idle(at(26)), Batch::Idle));
    }

    #[test]
    fn escape_disambiguation_precedes_publishing_a_finished_job() {
        let mut r = Reader::default();
        let now = Instant::now();
        let mut worker = crate::jobs::Worker::default();
        let (signal, ready) = std::sync::mpsc::channel();
        worker.start(move |_, tx| {
            tx.send(17).unwrap();
            signal.send(()).unwrap();
        });
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        r.bytes(b"\x1b", false, now);
        assert!(matches!(
            r.idle(now + Duration::from_millis(10)),
            Batch::Idle
        ));
        assert_eq!(r.cancellable(&mut worker), None);
        r.bytes(b"[2", false, now);
        assert_eq!(r.cancellable(&mut worker), None);
        r.bytes(b"7;", false, now);
        assert_eq!(r.cancellable(&mut worker), None);
        // A modified letter, not an Esc. The result is still available.
        r.bytes(b"5;115~", false, now);
        assert_eq!(r.cancellable(&mut worker), Some(17));
        r.bytes(b"\x1b[<35;", false, now);
        assert!(!r.pending_escape());
        r.bytes(b"12;12M\x1b", false, now);
        assert!(r.pending_escape());
        assert!(
            matches!(r.idle(now + Duration::from_millis(25)), Batch::Keys(keys) if keys == [Key::Esc])
        );
        assert!(!r.pending_escape());
    }

    #[test]
    fn mouse_and_transfer_deadlines_follow_input_progress() {
        let mut r = Reader::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        r.bytes(b"\x1b[", false, start);
        assert!(matches!(r.idle(at(200)), Batch::Idle));
        r.bytes(b"<35;", false, at(200));
        assert!(matches!(r.idle(at(980)), Batch::Idle));
        assert!(matches!(r.bytes(b"2;3M", false, at(990)), Batch::Keys(keys)
                         if matches!(&keys[..], [Key::Mouse(m)] if (m.x, m.y) == (1, 2))));
        r.bytes(b"\x1b", true, at(1000));
        assert_eq!(r.timeout(5000, at(1000)), 250);
        r.bytes(b"]5113;", true, at(1200));
        assert_eq!(r.timeout(5000, at(1200)), 3000);
        assert!(matches!(r.idle(at(4199)), Batch::Idle));
        assert!(matches!(r.idle(at(4200)), Batch::Keys(keys) if keys == [Key::Unknown]));
        assert!(
            matches!(r.bytes(b"q", false, at(4201)), Batch::Keys(keys) if keys == [Key::Char('q')])
        );
    }
}
