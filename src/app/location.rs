//! Latest-wins inspection for typed paths and breadcrumb menus. Never
//! install a result in a different document or after the field changed.
use crate::{
    editor::{Editor, FolderHover},
    folder::{
        Entry, Visit,
        location::{Candidate, Matches, Request, complete_fold},
    },
    jobs::{Cancellation, Worker},
};
use std::{
    fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};

enum Found {
    Matches(Matches),
    Children(PathBuf, Vec<PathBuf>),
    Directory(PathBuf, Vec<Entry>, Visit),
}
#[derive(Default)]
pub(super) struct Driver {
    job: Worker<io::Result<Found>>,
    target: Option<(u64, PathBuf, Option<String>)>,
    selected: Option<PathBuf>,
    typed: Option<(u64, u64, Instant)>,
    hover: Option<(FolderHover, Instant)>,
}
fn inspect(request: Request, stop: &Cancellation) -> io::Result<Found> {
    match request {
        Request::Visit(path) => {
            let path = path.canonicalize()?;
            let (dir, visit) = if path.is_dir() {
                (path, Visit::Push)
            } else {
                (
                    path.parent().unwrap_or(&path).to_owned(),
                    Visit::Select(path),
                )
            };
            let entries = super::folder::listing(&dir, &|| stop.stopped())?;
            Ok(Found::Directory(dir, entries, visit))
        }
        Request::Complete {
            dir,
            fragment,
            hidden,
            folded,
        } => {
            let mut items = Vec::new();
            for entry in fs::read_dir(dir)?.take(20_000).flatten() {
                if stop.stopped() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.chars().any(char::is_control) {
                    continue;
                }
                items.push(Candidate {
                    name,
                    folder: entry
                        .file_type()
                        .is_ok_and(|t| t.is_dir() || t.is_symlink() && entry.path().is_dir()),
                });
            }
            Ok(Found::Matches(complete_fold(
                items, &fragment, hidden, folded,
            )))
        }
        Request::Children { dir, hidden, keep } => {
            let mut paths = vec![];
            for entry in fs::read_dir(&dir)?.take(20_000).flatten() {
                if stop.stopped() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let path = entry.path();
                if !hidden
                    && entry.file_name().to_string_lossy().starts_with('.')
                    && keep.as_ref() != Some(&path)
                {
                    continue;
                }
                if entry
                    .file_type()
                    .is_ok_and(|t| t.is_dir() || t.is_symlink() && path.is_dir())
                {
                    paths.push(path);
                }
            }
            paths.sort_by_cached_key(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
            });
            if paths.len() > 500 {
                if let Some(index) = paths
                    .iter()
                    .position(|p| Some(p) == keep.as_ref())
                    .filter(|i| *i >= 500)
                {
                    paths.swap(index, 499);
                }
                paths.truncate(500);
            }
            Ok(Found::Children(dir, paths))
        }
    }
}
impl Driver {
    pub fn running(&self) -> bool {
        self.job.running()
    }
    pub fn start(&mut self, e: &Editor, request: Request) {
        let Some(f) = &e.doc().folder else { return };
        self.selected = super::folder::selection(e);
        self.target = Some((
            e.doc().id,
            f.dir.clone(),
            f.location.as_ref().map(|p| p.field.text.clone()),
        ));
        self.job.start(move |stop, tx| {
            let result = inspect(request, &stop);
            if !stop.stopped() {
                let _ = tx.send(result);
            }
        });
    }
    fn tick_hover(&mut self, e: &mut Editor, now: Instant) -> bool {
        let Some(hit) = e.folder_hover.filter(|_| !e.folder_tip_visible) else {
            self.hover = None;
            return false;
        };
        if let Some((last, since)) = self.hover
            && last == hit
        {
            if now.duration_since(since) >= Duration::from_millis(400) {
                e.folder_tip_visible = true;
                self.hover = None;
                return e.folder_tip().is_some();
            }
        } else {
            self.hover = Some((hit, now));
        }
        false
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let mut repaint = self.tick_hover(e, Instant::now());
        if let Some(f) = e.doc().folder.as_ref().filter(|f| !f.typeahead.is_empty()) {
            if let Some((id, generation, since)) = &self.typed
                && *id == e.doc().id
                && *generation == f.typed_generation
            {
                if since.elapsed() >= Duration::from_secs(1) {
                    e.doc_mut().folder.as_mut().unwrap().typeahead.clear();
                    self.typed = None;
                    repaint = true;
                }
            } else {
                self.typed = Some((e.doc().id, f.typed_generation, Instant::now()));
            }
        } else {
            self.typed = None;
        }
        let Some((id, dir, typed)) = &self.target else {
            return repaint;
        };
        if *id != e.doc().id
            || !e.doc().folder.as_ref().is_some_and(|f| {
                f.dir == *dir
                    && match typed {
                        Some(s) => f
                            .location
                            .as_ref()
                            .is_some_and(|p| p.pending && p.field.text == *s),
                        None => f.drop_pending,
                    }
            })
        {
            self.job.cancel();
            self.target = None;
            return repaint;
        }
        let Some(result) = self.job.receive() else {
            return repaint;
        };
        self.job.cancel();
        self.target = None;
        match result {
            Ok(Found::Matches(m)) => e.path_candidates(m),
            Ok(Found::Children(dir, paths)) => e.crumb_items(dir, paths),
            Ok(Found::Directory(dir, entries, visit)) => {
                if let Visit::Select(path) = &visit
                    && path
                        .file_name()
                        .is_some_and(|s| s.to_string_lossy().starts_with('.'))
                {
                    e.doc_mut().folder.as_mut().unwrap().hidden = true;
                }
                super::folder::install_at(e, dir, entries, visit, self.selected.take());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                e.path_error("No such file or folder".into())
            }
            Err(err) => e.path_error(err.to_string()),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        folder::git::Marks,
        input::{Button, Key, Mouse},
        render::{Renderer, Screen, draw},
    };

    fn editor() -> Editor {
        let mut e = Editor::new(30, 81, Default::default());
        e.caps.receive("[6;22;10t");
        e.folder_ready(
            "/files".into(),
            ["a", "b", "c"]
                .map(|s| Entry::new(format!("/files/{s}").into(), false, 0, 0))
                .into(),
            Visit::Open,
        );
        e.doc_mut().folder.as_mut().unwrap().git = Marks::parse(b"", b"?? a\0 M b\0");
        e
    }
    fn point(e: &mut Editor, index: usize, offset: usize, pressed: bool) {
        let r = e.grid().unwrap().rect(0, index).unwrap();
        let (w, h) = if e.caps.reports_pixels() {
            e.caps.cell_size().unwrap()
        } else {
            (1, 1)
        };
        assert!(
            e.update(Key::Mouse(Mouse {
                x: (r.x + offset) * w,
                y: r.y * h,
                pressed,
                button: Button::None,
                drag: true,
                clicks: 1,
                mods: Default::default(),
            }))
            .is_empty()
        );
    }

    #[test]
    fn hover_waits_for_one_tile_and_never_moves_selection() {
        let mut e = editor();
        let mut driver = Driver::default();
        let now = Instant::now();
        let tick =
            |d: &mut Driver, e: &mut Editor, ms| d.tick_hover(e, now + Duration::from_millis(ms));
        e.status = "Original status".into();
        point(&mut e, 1, 1, true);
        assert!(!tick(&mut driver, &mut e, 0));
        point(&mut e, 2, 1, true);
        assert!(!tick(&mut driver, &mut e, 320));
        point(&mut e, 2, 3, false);
        assert!(!tick(&mut driver, &mut e, 719));
        assert!(tick(&mut driver, &mut e, 720));
        assert_eq!(e.folder_tip().unwrap().0.letter(), 'M');
        assert!(!tick(&mut driver, &mut e, 900));
        let mut screen = Screen::default();
        draw(&e, &mut screen);
        assert!(screen.line_text(2).contains("Git M · modified"));
        point(&mut e, 3, 1, true);
        assert!(e.folder_tip().is_none());
        draw(&e, &mut screen);
        assert!(screen.line_text(2).contains("3 files"));
        assert_eq!(e.status, "Original status");
        assert_eq!(e.doc().folder.as_ref().unwrap().selected, 0);
    }

    #[test]
    fn kitty_tip_reuses_its_picture_refreshes_git_and_yields_to_menus() {
        let mut e = editor();
        let mut driver = Driver::default();
        let now = Instant::now();
        e.caps.receive("_Gi=31;OK");
        e.config.graphics = true;
        e.update(Key::Ctrl('2'));
        let mut r = Renderer::default();
        r.frame(&e);
        point(&mut e, 1, 3, true);
        assert!(!driver.tick_hover(&mut e, now));
        assert!(driver.tick_hover(&mut e, now + Duration::from_secs(1)));
        assert!(r.frame(&e).contains("p=200000,c=34,r=3"));
        assert!(!r.frame(&e).contains("p=200000"));
        e.doc_mut().folder.as_mut().unwrap().git = Marks::parse(b"", b"A  a\0");
        assert_eq!(e.folder_tip().unwrap().0.letter(), 'A');
        assert!(r.frame(&e).contains("p=200000,c=34,r=3"));
        e.update(Key::Alt('f'));
        assert!(e.folder_tip().is_none());
        assert!(r.frame(&e).contains("d=I,q=2,i=2500000002"));
        e.update(Key::Esc);
        assert!(!r.frame(&e).contains("p=200000"));
        assert!(e.folder_tip().is_none());
    }

    #[test]
    fn stale_hover_cannot_surface_after_focus_resize_or_a_listing_change() {
        let mut e = editor();
        let mut d = Driver::default();
        let now = Instant::now();
        for change in 0..4 {
            point(&mut e, 1, 1, true);
            d.tick_hover(&mut e, now);
            match change {
                0 => {
                    e.update(Key::Focus(false));
                    e.update(Key::Focus(true));
                }
                1 => e.resize(25, 75),
                2 => e.doc_mut().folder.as_mut().unwrap().sort(),
                _ => e.config.folder_git = false,
            }
            assert!(!d.tick_hover(&mut e, now + Duration::from_secs(1)));
            assert!(e.folder_tip().is_none());
        }
    }

    #[test]
    fn sixel_tip_survives_a_status_change_underneath_and_restores_the_row() {
        let mut e = editor();
        e.caps.receive("[?63;1;4c");
        e.update(Key::Ctrl('2'));
        let mut d = Driver::default();
        let mut renderer = Renderer::default();
        renderer.frame(&e);
        let now = Instant::now();
        point(&mut e, 1, 3, true);
        d.tick_hover(&mut e, now);
        assert!(d.tick_hover(&mut e, now + Duration::from_millis(500)));
        assert!(renderer.frame(&e).contains("\x1bP0;"));
        assert!(!renderer.frame(&e).contains("\x1bP0;"));
        e.doc_mut().folder.as_mut().unwrap().git = Marks::parse(b"", b"?? a\0A  b\0");
        assert!(renderer.frame(&e).contains("\x1bP0;"));
        point(&mut e, 0, 3, true);
        let out = renderer.frame(&e);
        assert!(out.contains("\x1b[2J") && out.contains("\x1bP0;"));
        let mut screen = Screen::default();
        draw(&e, &mut screen);
        let row = e.grid().unwrap().rect(0, 2).unwrap();
        assert_eq!(screen.cells[row.y * e.cols + row.x + 3].ch, 'A');
    }

    #[test]
    fn native_hover_damage_is_limited_to_the_tip_and_restores_all_pixels() {
        use crate::{caps::Caps, platform::gui::CELL, render::gui::Surface};
        let mut e = editor();
        e.caps = Caps::window(CELL);
        let mut surface = Surface::default();
        let size = (e.cols * CELL.0, e.rows * CELL.1);
        surface.frame(&e, size, false);
        let original = surface.image().pixels.clone();
        let mut driver = Driver::default();
        let now = Instant::now();
        point(&mut e, 1, 2, false);
        driver.tick_hover(&mut e, now);
        assert!(driver.tick_hover(&mut e, now + Duration::from_millis(500)));
        let damage = surface.frame(&e, size, false);
        assert_eq!(damage.len(), 1);
        assert_eq!((damage[0].w, damage[0].h), (34 * CELL.0, 3 * CELL.1));
        assert!(surface.image().pixels != original);
        assert!(surface.frame(&e, size, false).is_empty());
        point(&mut e, 0, 2, false);
        assert_eq!(surface.frame(&e, size, false), damage);
        assert!(surface.image().pixels == original);
    }
}

#[cfg(test)]
#[path = "../../tests/original/typeahead.rs"]
pub(crate) mod original_typeahead;
