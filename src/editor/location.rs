use super::{Editor, Effect};
use crate::{
    buffer::byte_at,
    folder::location::{Location, Matches, Request},
    input::{Button, Key, Nav},
    menu::{Action as MenuAction, Item, Menu},
    width,
};
use std::path::PathBuf;

impl Editor {
    pub(super) fn start_location(&mut self) {
        let Some(f) = self.docs[self.active].folder.as_mut() else {
            return;
        };
        f.close_search();
        f.location = Some(Location::new(&f.dir, self.home.as_deref()));
        f.drop_pending = false;
        f.drag = None;
        f.typeahead.clear();
        self.explorer.focused = false;
        self.status.clear();
    }
    pub(super) fn location_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let l = self.layout();
        let f = self.docs[self.active].folder.as_mut()?;
        let header = f.header(l);
        let field = f.location.as_mut()?;
        let mut go = false;
        match key {
            Key::Esc if field.open => {
                field.open = false;
                field.selected = None;
            }
            Key::Esc => {
                f.location = None;
                self.status.clear();
            }
            Key::Ctrl('q' | 'w' | 'o' | 'n') | Key::Alt(_) | Key::Function(5 | 10, _) => {
                f.location = None;
                return None;
            }
            Key::Ctrl('v') => return Some(vec![Effect::Paste]),
            Key::Ctrl('c' | 'x') => {
                self.clipboard = field.field.text.clone();
                if *key == Key::Ctrl('x') {
                    field.clear();
                    field.set(String::new())
                }
                return Some(vec![Effect::Copy]);
            }
            Key::Ctrl('u') => {
                field.clear();
                field.set(String::new());
                self.status.clear();
            }
            Key::Ctrl('l' | 'g') => {
                self.start_location();
                return Some(vec![]);
            }
            Key::Enter if field.field.text.is_empty() => {
                field.note = "Type a file or folder path".into();
                self.status.clone_from(&field.note);
            }
            Key::Enter => go = true,
            Key::Tab
                if field.field.text == ".."
                    || field.field.text == "."
                    || field.field.text == "~" && self.home.is_some() =>
            {
                let path = format!("{}{}", field.field.text, std::path::MAIN_SEPARATOR);
                field.clear();
                field.set(path);
                self.status.clear();
            }
            Key::Tab | Key::BackTab | Key::Nav(Nav::Up | Nav::Down, _) => {
                if field.matches.values.is_empty() {
                    if field.pending {
                        return Some(vec![]);
                    }
                    let request = field.request(&f.dir, self.home.as_deref(), f.hidden, false);
                    return Some(vec![Effect::Inspect(request)]);
                }
                let dir = if matches!(key, Key::BackTab | Key::Nav(Nav::Up, _)) {
                    -1
                } else {
                    1
                };
                field.cycle(dir);
                self.status.clear();
            }
            Key::Mouse(m) if m.pressed && m.button == Button::Left => {
                if header.path.contains(m.x, m.y) {
                    let r = header.path;
                    let (start, _) =
                        width::input_window(&field.field.text, field.field.cursor, r.w);
                    let s = &field.field.text[byte_at(&field.field.text, start)..];
                    field.field.cursor = start + width::column(s, m.x - r.x, 1);
                    field.field.pristine = false;
                } else if let Some(r) = field.popup(l).filter(|r| r.contains(m.x, m.y)) {
                    field.choose(field.first(l) + m.y - r.y);
                    go = m.clicks >= 2;
                    if !go {
                        field.clear();
                    }
                } else if header.zoom.is_some_and(|r| r.contains(m.x, m.y)) {
                    return None;
                } else {
                    f.location = None;
                    self.status.clear();
                    return None;
                }
            }
            Key::Mouse(m)
                if field.open && matches!(m.button, Button::WheelDown | Button::WheelUp) =>
            {
                field.cycle(if m.button == Button::WheelDown { 1 } else { -1 });
            }
            Key::Paste(text) | Key::Truncated(text) => {
                let left = if field.field.pristine {
                    4096
                } else {
                    4096usize.saturating_sub(field.field.text.len())
                };
                let paste: String = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(left)
                    .collect();
                if paste.len() <= left {
                    field.clear();
                    field.field.edit(&Key::Paste(paste));
                    self.status.clear();
                } else {
                    field.note = "Path too long".into();
                }
            }
            Key::ModEnter => (),
            _ => {
                if matches!(key,Key::Char(ch) if ch.is_control() || field.field.text.len()+ch.len_utf8()>4096)
                {
                    return Some(vec![]);
                }
                if field.field.edit(key) {
                    field.clear();
                    self.status.clear();
                }
            }
        }
        if go && let Some(field) = f.location.as_mut() {
            let request = field.request(&f.dir, self.home.as_deref(), f.hidden, true);
            return Some(vec![Effect::Inspect(request)]);
        }
        Some(vec![])
    }
    pub fn path_candidates(&mut self, found: Matches) {
        if let Some(p) = self
            .doc_mut()
            .folder
            .as_mut()
            .and_then(|f| f.location.as_mut())
        {
            p.apply(found);
            self.status = p.note.clone();
        }
    }
    pub fn path_error(&mut self, message: String) {
        if let Some(f) = self.doc_mut().folder.as_mut() {
            let crumb = std::mem::take(&mut f.drop_pending);
            if let Some(p) = f.location.as_mut() {
                p.clear();
                p.note.clone_from(&message)
            }
            if crumb {
                self.menu = None;
            }
        }
        self.status = message;
    }
    fn crumb_column(&self, dir: &std::path::Path) -> usize {
        let l = self.layout();
        self.doc()
            .folder
            .as_ref()
            .and_then(|f| f.crumbs(l).into_iter().find(|(_, _, p)| p == dir))
            .map_or(l.left, |(x, label, _)| x + width::cells(&label) + 1)
    }
    pub(super) fn crumb_list(&mut self, dir: PathBuf) -> Vec<Effect> {
        let x = self.crumb_column(&dir);
        let Some(f) = self.doc_mut().folder.as_mut() else {
            return vec![];
        };
        f.drop_pending = true;
        let keep = f
            .dir
            .strip_prefix(&dir)
            .ok()
            .and_then(|rest| rest.iter().next())
            .map(|n| dir.join(n));
        let hidden = f.hidden;
        self.menu = Some(Menu::popup(
            vec![Item::new(
                "Reading…",
                "",
                MenuAction::CrumbNotice(dir.clone()),
            )],
            x,
            2,
        ));
        vec![Effect::Inspect(Request::Children { dir, hidden, keep })]
    }
    pub fn crumb_items(&mut self, dir: PathBuf, values: Vec<PathBuf>) {
        let x = self.crumb_column(&dir);
        let Some(f) = self.doc_mut().folder.as_mut() else {
            return;
        };
        if !std::mem::take(&mut f.drop_pending) {
            return;
        }
        let mut selected = 0;
        let mut items = vec![];
        for p in values {
            if f.dir.starts_with(&p) {
                selected = items.len();
            }
            let mut item = Item::new("", "", MenuAction::Subfolder(p.clone()));
            item.label = crate::folder::details::ellipsize(
                &p.file_name().unwrap_or_default().to_string_lossy(),
                48,
            );
            items.push(item)
        }
        if items.is_empty() {
            items.push(Item::new(
                "No folders inside",
                "",
                MenuAction::CrumbNotice(dir),
            ));
        }
        let mut menu = Menu::popup(items, x, 2);
        menu.selected = selected;
        self.menu = Some(menu);
    }
    pub(super) fn next_crumb(
        &mut self,
        current: &std::path::Path,
        forward: bool,
    ) -> Option<Vec<Effect>> {
        let f = self.doc().folder.as_ref()?;
        let crumbs = f.crumbs(self.layout());
        let i = crumbs.iter().position(|(_, _, p)| p == current)?;
        let next = if forward { i + 1 } else { i.checked_sub(1)? };
        Some(self.crumb_list(crumbs.get(next)?.2.clone()))
    }
}
