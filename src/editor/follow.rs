//! One-way OSC 7 following. Nothing in this module writes to a shell.
//! Toggling from a menu is per-session, independent of saved preferences.
use super::Editor;
use std::path::PathBuf;

impl Editor {
    pub fn following(&self) -> bool {
        self.follow_override.unwrap_or(self.config.folder_follow)
    }
    pub(super) fn toggle_follow(&mut self) {
        let enabled = !self.following();
        self.follow_override = Some(enabled);
        if enabled && let Some(t) = self.terminal.tab() {
            let (host, path) = t
                .reported
                .clone()
                .unwrap_or_else(|| (String::new(), t.cwd.clone()));
            self.queue_follow(t.id, host, path);
        } else if let Some(f) = self.doc_mut().folder.as_mut() {
            f.pending_dir = None;
        }
    }
    pub(crate) fn shell_directory(&mut self, id: u64, host: String, path: PathBuf, local: &str) {
        let Some(t) = self.terminal.by_id(id) else {
            return;
        };
        if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
            return;
        }
        let remote = if host.is_empty()
            || host.eq_ignore_ascii_case("localhost")
            || host.eq_ignore_ascii_case(local)
            || (!local.is_empty()
                && !host.starts_with('.')
                && !local.starts_with('.')
                && (!host.contains('.') || !local.contains('.'))
                && host
                    .split('.')
                    .next()
                    .unwrap()
                    .eq_ignore_ascii_case(local.split('.').next().unwrap()))
        {
            t.cwd.clone_from(&path);
            String::new()
        } else {
            host
        };
        if t.reported
            .as_ref()
            .is_some_and(|(h, p)| *h == remote && *p == path)
        {
            return;
        }
        t.reported = Some((remote.clone(), path.clone()));
        if self.following() && self.terminal.tab().is_some_and(|t| t.id == id) {
            self.queue_follow(id, remote, path)
        }
    }
    fn queue_follow(&mut self, id: u64, remote: String, path: PathBuf) {
        let Some(f) = self.doc_mut().folder.as_mut() else {
            return;
        };
        f.pending_dir = None;
        if !remote.is_empty() {
            self.status = format!("Not following terminal on {remote}");
        } else if path != f.dir && path.is_absolute() {
            f.pending_dir = Some((id, path));
        }
    }
    pub(crate) fn can_follow(&self) -> bool {
        self.following()
            && self.dialog.is_none()
            && self.menu.is_none()
            && self.loading.is_none()
            && self.explorer.modal.is_none()
            && self.completion.is_none()
            && self.picker.is_none()
            && self.settings.is_none()
            && !self.panel.visible
            && !self.file_work
            && self.transfer.active.is_none()
            && self.doc().folder.as_ref().is_some_and(|f| {
                f.marks.is_empty()
                    && f.drag.is_none()
                    && f.location.is_none()
                    && f.search.is_none()
                    && f.naming.is_none()
                    && f.look.is_none()
                    && !f.drop_pending
                    && f.typeahead.is_empty()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{folder::Visit, input::Key, vt::Vt};
    #[test]
    fn only_the_active_local_terminal_can_move_a_free_folder_view() {
        let mut e = Editor::new(38, 120, Default::default());
        e.folder_ready("/w/proj".into(), vec![], Visit::Open);
        let first = e.terminal.add("/w/proj".into(), Vt::new(4, 40, 0));
        let second = e.terminal.add("/w/proj".into(), Vt::new(4, 40, 0));
        e.shell_directory(second, "box".into(), "/w/other".into(), "box");
        assert!(e.doc().folder.as_ref().unwrap().pending_dir.is_none());
        e.toggle_follow();
        assert!(e.following() && !e.config.folder_follow);
        let target = |e: &Editor| e.doc().folder.as_ref().unwrap().pending_dir.clone();
        assert_eq!(target(&e), Some((second, "/w/other".into())));
        e.shell_directory(first, String::new(), "/tmp".into(), "box");
        assert_eq!(target(&e), Some((second, "/w/other".into())));
        e.shell_directory(second, "remote.example".into(), "/etc".into(), "box");
        assert!(target(&e).is_none() && e.status.contains("remote.example"));
        e.update(Key::Ctrl('l'));
        e.shell_directory(second, "LOCALHOST".into(), "/tmp".into(), "box");
        assert!(!e.can_follow());
        e.update(Key::Esc);
        assert!(e.can_follow());
        assert_eq!(target(&e), Some((second, "/tmp".into())));
        e.toggle_follow();
        assert!(target(&e).is_none());
    }
    #[test]
    fn consecutive_reported_directories_form_one_history_stop() {
        let mut e = Editor::new(38, 120, Default::default());
        e.folder_ready("/w/a".into(), vec![], Visit::Open);
        for p in ["/w/b", "/w/c", "/w/d"] {
            e.folder_ready(p.into(), vec![], Visit::Follow)
        }
        let f = e.doc_mut().folder.as_mut().unwrap();
        assert_eq!(f.back.len(), 1);
        assert_eq!(f.back.front().unwrap().0, PathBuf::from("/w/a"));
        f.install("/w/a".into(), vec![], Visit::Back);
        assert_eq!(f.forward.front().unwrap().0, PathBuf::from("/w/d"));
    }
}
