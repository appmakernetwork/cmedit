use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Field, Kind},
    input::{Button, Key, Nav},
    search_panel::{Panel, Row, Version, documents::Destination, skip_note},
};

impl Editor {
    fn show_search(&mut self, replace: bool) {
        self.panel.root = self.explorer.panel.is_none().then(|| self.picker_root());
        let seed = if !self.panel.visible {
            self.doc().selection().and_then(|(a, b)| {
                (a.line == b.line && b.col - a.col <= 8192)
                    .then(|| self.doc().buffer.range(a, b).into_owned())
            })
        } else {
            None
        };
        let p = &mut self.panel;
        if let Some(term) = seed {
            p.fields[0] = Field::new("", &term)
        }
        p.focus = usize::from(replace && !p.fields[0].text.is_empty());
        p.replace = replace;
        p.selected = None;
        p.fields[p.focus].pristine = true;
        p.visible = true;
        p.note.clear();
        self.explorer.focused = false;
    }

    fn run_search(&mut self) -> Vec<Effect> {
        let p = &mut self.panel;
        p.note.clear();
        p.files.clear();
        p.rows.clear();
        p.total = 0;
        p.last = None;
        p.top = 0;
        p.selected = None;
        p.truncated = false;
        let query = p.query(&self.root);
        p.snapshot = Some(query.clone());
        p.running = true;
        vec![Effect::Search(query)]
    }

    pub(super) fn stage(&mut self, which: Option<usize>, confirmed: bool) -> Vec<Effect> {
        let p = &mut self.panel;
        if !p.fresh(&self.root) {
            p.note = "Finish a fresh search before replacing".into();
            return vec![];
        }
        let skipped = p.skipped_documents();
        let n = p.replaceable_files(which).count();
        if n == 0 {
            p.note = if which.is_some() && skipped > 0 {
                "Cannot replace in a document — CMeDit cannot write this format".into()
            } else if skipped > 0 {
                format!(
                    "Nothing to replace{} — CMeDit cannot write these formats",
                    skip_note(skipped)
                )
            } else {
                "Nothing to replace".into()
            };
            return vec![];
        }
        if self.config.readonly {
            p.note = "Cannot replace in read-only mode".into();
            return vec![];
        }
        if n > 50 {
            if self.saving.is_some() {
                p.note = "A save is already running".into();
                return vec![];
            }
            let closed = p
                .replaceable_files(which)
                .filter(|f| matches!(f.version, Version::Disk(_)))
                .count();
            if !confirmed {
                self.dialog = Some(Dialog::new(
                    Kind::ReplaceFiles,
                    "Replace in Files",
                    &format!(
                        "Write {closed} closed files to disk? No Undo. {} open files stay unsaved.{}",
                        n - closed,
                        skip_note(skipped)
                    ),
                    &["Write to Disk", "Cancel"],
                ));
                return vec![];
            }
            p.running = true;
            p.note = "Checking files before saving…".into();
            return vec![Effect::ReplaceOnDisk];
        }
        if !confirmed && n > 10 {
            let matches: usize = p.replaceable_files(which).map(|f| f.count).sum();
            self.dialog = Some(Dialog::new(
                Kind::ReplaceFiles,
                "Replace in Files",
                &format!(
                    "Stage {matches} replacements in {n} files?{}",
                    skip_note(skipped)
                ),
                &["Replace All", "Cancel"],
            ));
            return vec![];
        }
        p.running = true;
        p.note = "Preparing replacements…".into();
        vec![Effect::Stage(which)]
    }

    fn open_hit(&mut self, i: usize) -> Vec<Effect> {
        let p = &mut self.panel;
        let Some(&row) = p.rows.get(i) else {
            return vec![];
        };
        match row {
            Row::File(f) => {
                p.files[f].collapsed = !p.files[f].collapsed;
                p.rebuild();
                vec![]
            }
            Row::Line(f, k) => {
                p.last = Some(i);
                p.selected = Some(i);
                p.visible = false;
                let file = &p.files[f];
                let hit = &file.hits[k];
                let effect = if let Version::Document(kind, stamp) = file.version {
                    let Some(unit) = hit.unit else { return vec![] };
                    Effect::DocumentMatch(
                        file.path.clone(),
                        Destination {
                            kind,
                            stamp,
                            unit,
                            pos: hit.pos,
                            len: hit.len,
                        },
                    )
                } else {
                    Effect::Jump(file.path.clone(), hit.pos, hit.len)
                };
                if hit.unit.is_some()
                    && let Some(q) = &p.snapshot
                {
                    self.search.term.clone_from(&q.term);
                    self.search.case = q.case;
                    self.search.word = q.word;
                }
                self.push_navigation();
                vec![effect]
            }
        }
    }
    pub(super) fn workspace_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        match key {
            Key::Function(4, _) | Key::CtrlShift('f') => {
                self.show_search(false);
                return Some(vec![]);
            }
            Key::Function(6, _) | Key::CtrlShift('h') => {
                self.show_search(true);
                return Some(vec![]);
            }
            Key::Function(7, _) => {
                self.panel.visible = true;
                self.explorer.focused = false;
                self.panel
                    .scroll(self.panel.height(self.layout().terminal_top + 2));
                return Some(vec![]);
            }
            Key::Function(11, m) => {
                if let Some(j) = self.panel.next_hit(m.shift) {
                    return Some(self.open_hit(j));
                }
                self.status = "No workspace results".into();
                return Some(vec![]);
            }
            _ if !self.panel.visible => return None,
            Key::Esc if self.explorer.focused => return None,
            Key::Ctrl('p' | 's' | 'q' | 'b')
            | Key::CtrlShift('p')
            | Key::Function(1 | 10, _)
            | Key::CtrlTab => return None,
            Key::Mouse(m) if m.y == 0 => return None,
            _ => {}
        }
        let left = self.sidebar();
        let h = self.panel.height(self.layout().terminal_top + 2);
        let p = &mut self.panel;
        let width = self.cols.saturating_sub(left);
        if p.focus == Panel::REPLACE_ALL && p.replace_button(width).is_none() {
            p.focus = usize::from(p.replace);
        }
        let fields = if p.replace {
            &[0, 1, 2, 3][..]
        } else {
            &[0, 2, 3][..]
        };
        let last = p.rows.len().saturating_sub(1);
        match key {
            Key::Esc => {
                p.visible = false;
                self.status.clear();
                return Some(vec![]);
            }
            Key::Alt('c' | 'w' | 'x' | 'd') => {
                match key {
                    Key::Alt('c') => p.case = !p.case,
                    Key::Alt('w') => p.word = !p.word,
                    Key::Alt('d') => p.docs = !p.docs,
                    _ => p.regex = !p.regex,
                }
                return Some(self.run_search());
            }
            Key::Alt('h') => {
                p.replace = !p.replace;
                p.focus = 0;
                p.selected = None
            }
            Key::Alt('r') if p.replace => return Some(self.stage(None, false)),
            Key::Alt(_) => return None,
            Key::ModEnter if p.replace => {
                let file = p.selected.and_then(|i| p.rows.get(i)).map(|row| match row {
                    Row::Line(f, _) | Row::File(f) => *f,
                });
                return Some(file.map_or_else(Vec::new, |index| self.stage(Some(index), false)));
            }
            Key::Enter | Key::Char(' ')
                if p.selected.is_none() && p.focus == Panel::REPLACE_ALL =>
            {
                return Some(self.stage(None, false));
            }
            Key::Enter => {
                if let Some(i) = p.selected {
                    return Some(self.open_hit(i));
                }
                return Some(self.run_search());
            }
            Key::Nav(Nav::Up | Nav::PageUp, _) => {
                let step = if matches!(key, Key::Nav(Nav::Up, _)) {
                    1
                } else {
                    h
                };
                if let Some(i) = p.selected {
                    p.selected = if i == 0 {
                        None
                    } else {
                        Some(i.saturating_sub(step))
                    };
                } else {
                    p.focus = fields[fields
                        .iter()
                        .position(|&i| i == p.focus)
                        .unwrap_or(0)
                        .saturating_sub(1)]
                }
            }
            Key::Nav(Nav::Down | Nav::PageDown, _) => {
                let step = if matches!(key, Key::Nav(Nav::Down, _)) {
                    1
                } else {
                    h
                };
                if !p.rows.is_empty() {
                    p.selected = Some(p.selected.map_or(0, |i| (i + step).min(last)))
                }
            }
            Key::Tab | Key::BackTab => {
                let fields = p.tab_order(width);
                let i = fields.iter().position(|&i| i == p.focus).unwrap_or(0);
                p.selected = None;
                p.focus = fields[(i + if *key == Key::Tab {
                    1
                } else {
                    fields.len() - 1
                }) % fields.len()];
            }
            Key::Mouse(m) if m.pressed && !m.drag => {
                if m.button == Button::WheelDown {
                    p.top = (p.top + 3).min(p.rows.len().saturating_sub(h));
                    return Some(vec![]);
                }
                if m.button == Button::WheelUp {
                    p.top = p.top.saturating_sub(3);
                    return Some(vec![]);
                }
                if m.button != Button::Left || m.x < left {
                    return Some(vec![]);
                }
                let w = self.cols.saturating_sub(left);
                let x = m.x - left;
                if m.y == 2
                    && let Some(control) = p
                        .controls(w)
                        .find(|c| (c.left..c.left + crate::width::cells(c.text)).contains(&x))
                {
                    return self.workspace_key(&Key::Alt(control.hotkey));
                }
                if m.y >= 2 && m.y < 2 + fields.len() {
                    p.selected = None;
                    p.focus = fields[m.y - 2];
                    if p.focus == 1 && p.replace_button(w).is_some_and(|range| range.contains(&x)) {
                        p.focus = Panel::REPLACE_ALL;
                        return Some(self.stage(None, false));
                    }
                    let pos = p.field_position(w, p.focus, x.saturating_sub(9));
                    p.fields[p.focus].set_position(0, pos);
                } else if m.y > p.header() {
                    let i = p.top + m.y - p.header() - 1;
                    if i >= p.rows.len() {
                        p.visible = false;
                        return Some(vec![]);
                    }
                    return Some(self.open_hit(i));
                }
            }
            Key::Nav(n, _) if p.selected.is_some() => {
                let i = p.selected.unwrap();
                let f = match p.rows[i] {
                    Row::File(f) | Row::Line(f, _) => f,
                };
                match n {
                    Nav::Home => p.selected = Some(0),
                    Nav::End => p.selected = Some(last),
                    Nav::Left | Nav::Right => {
                        p.files[f].collapsed = *n == Nav::Left;
                        p.rebuild();
                        p.selected = p.rows.iter().position(|&row| row == Row::File(f));
                    }
                    Nav::Delete => {
                        p.files.remove(f);
                        p.rebuild()
                    }
                    _ => {}
                }
            }
            _ if p.focus == Panel::REPLACE_ALL && p.selected.is_none() => (),
            Key::Ctrl('v') => return Some(vec![Effect::Paste]),
            _ if p.selected.is_none() => {
                let field = &mut p.fields[p.focus];
                let old = field.text.clone();
                let did = field.edit(key);
                if field.text.len() > 8192 {
                    field.text = old;
                    field.cursor = field.text.chars().count();
                } else if did {
                    p.note.clear()
                }
            }
            _ => {}
        }
        p.scroll(h);
        Some(vec![])
    }
}

impl Editor {
    /// Resolve a hit only after opening or switching to its original document.
    /// A stored display row would be invalid after rewrapping or changing tabs.
    pub(crate) fn document_match(&mut self, hit: Destination) {
        let changed = "Document changed — run a fresh search";
        let view = self.layout().view;
        let d = self.doc_mut();
        if d.stamp != hit.stamp || d.modified() {
            self.status = changed.into();
            return;
        }
        if d.reader.is_none() && hit.kind == crate::formats::Kind::Rtf && d.is_rtf() {
            let _ = d.show_rtf();
        }
        let Some(reader) = d
            .reader
            .as_mut()
            .filter(|r| r.kind == hit.kind && hit.unit.part < r.parts.len())
        else {
            self.status = changed.into();
            return;
        };
        let switch = reader.show_listing || reader.current != hit.unit.part;
        reader.show_listing = false;
        d.show_source();
        if switch {
            d.set_part(hit.unit.part);
        }
        if let Some(cell) = hit.unit.cell {
            let Some(table) = d
                .table
                .as_mut()
                .filter(|t| cell.row < t.rows() && cell.col < t.row_len(cell.row))
            else {
                self.status = changed.into();
                return;
            };
            table.current = cell;
            table.anchor = None;
            d.cursor = table.text_position(&d.buffer);
            d.anchor = None;
        } else {
            let pos = hit.pos;
            let reader = d.reader.as_ref().unwrap();
            let body = &reader.parts[reader.current].body;
            if pos.line >= body.lines() || pos.col.saturating_add(hit.len) > body.len(pos.line) {
                self.status = changed.into();
                return;
            }
            let start = body.offset(pos);
            d.select_reader(start, start + hit.len);
            d.reveal_reader(view);
            d.update_desired(view);
        }
        let label = hit.unit.label(hit.kind, hit.pos.line);
        self.status = if hit.kind.sheet() {
            format!("Sheet {} · {label}", hit.unit.part + 1)
        } else {
            format!("{} · {label}", hit.kind.name())
        };
        self.ensure_visible()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer::Pos,
        config::Config,
        document::Document,
        formats::{Kind as Format, Reader, Section},
        input::Mods,
        search_panel::{ResultFile, documents::Unit},
    };

    fn editor() -> Editor {
        let mut e = Editor::new(12, 48, Config::default());
        let mut d = Document::reader(Reader::new(
            Format::Epub,
            vec![
                Section::text("First", "needle then needle"),
                Section::text("Second", "more text\nalso needle"),
            ],
        ));
        d.path = Some("book.epub".into());
        e.loaded(d);
        e
    }

    #[test]
    fn reader_find_next_and_previous_cross_parts_and_wrap() {
        let mut e = editor();
        e.open_find(false);
        for c in "needle".chars() {
            e.update(Key::Char(c));
        }
        assert_eq!(e.dialog.as_ref().unwrap().note, "3 matches");
        e.update(Key::Enter);
        assert_eq!(e.doc().selection().unwrap().0, Pos::ZERO);
        let f3 = |shift| {
            Key::Function(
                3,
                Mods {
                    shift,
                    ..Default::default()
                },
            )
        };
        for (reverse, part, line, col, ordinal) in [
            (true, 1, 1, 5, 3),
            (true, 0, 0, 12, 2),
            (true, 0, 0, 0, 1),
            (false, 0, 0, 12, 2),
            (false, 1, 1, 5, 3),
            (false, 0, 0, 0, 1),
        ] {
            e.update(f3(reverse));
            assert_eq!(e.doc().reader.as_ref().unwrap().current, part);
            assert_eq!(e.doc().selection().unwrap().0, Pos::new(line, col));
            assert_eq!(e.status, format!("Match {ordinal} of 3"));
            assert_eq!(e.doc().clipboard_text(), "needle");
        }
        assert!(!e.doc().modified());
    }

    #[test]
    fn document_landing_selects_the_addressed_occurrence_and_refuses_stale_targets() {
        let mut e = editor();
        let hit = Destination {
            kind: Format::Epub,
            unit: Unit {
                part: 0,
                cell: None,
            },
            pos: Pos::new(0, 12),
            len: 6,
            stamp: None,
        };
        e.document_match(hit);
        e.resize(20, 25);
        assert_eq!(e.doc().selection().unwrap().0, Pos::new(0, 12));
        assert_eq!(e.doc().clipboard_text(), "needle");
        let stale = crate::document::Stamp {
            len: 8,
            modified: std::time::UNIX_EPOCH,
        };
        e.document_match(Destination {
            stamp: Some(stale),
            unit: Unit {
                part: 1,
                cell: None,
            },
            ..hit
        });
        assert!(e.status.contains("changed"));
        assert_eq!(e.doc().reader.as_ref().unwrap().current, 0);
        assert_eq!(e.doc().selection().unwrap().0, Pos::new(0, 12));
    }

    #[test]
    fn replacement_checks_units_and_the_number_of_eligible_files() {
        let mut e = editor();
        e.show_search(true);
        e.panel.fields[0] = Field::new("", "needle");
        e.panel.docs = true;
        e.panel.snapshot = Some(e.panel.query(&e.root));
        let mut doc = ResultFile::new("renamed.bin".into(), Version::Document(Format::Pdf, None));
        doc.count = 3;
        e.panel.add(doc);
        assert!(e.stage(None, false).is_empty());
        assert!(e.panel.note.contains("1 document skipped"));
        assert!(e.panel.note.contains("cannot write"));
        assert!(e.stage(Some(0), true).is_empty());
        assert!(e.panel.note.contains("Cannot replace"));
        for i in 0..10 {
            let mut text = ResultFile::new(format!("a{i}.txt").into(), Version::Open(i, 0));
            text.count = 100;
            e.panel.add(text);
        }
        assert!(e.update(Key::ModEnter).is_empty());
        assert!(!e.panel.running);
        assert_eq!(e.stage(None, false), [Effect::Stage(None)]);
        e.panel.running = false;
        e.panel
            .add(ResultFile::new("more.txt".into(), Version::Open(99, 0)));
        assert!(e.stage(None, false).is_empty());
        assert!(matches!(
            e.dialog.as_ref().unwrap().kind,
            Kind::ReplaceFiles
        ));
        e.panel.docs = false;
        assert!(e.stage(None, true).is_empty());
        assert!(e.panel.note.contains("fresh search"));
    }
}
