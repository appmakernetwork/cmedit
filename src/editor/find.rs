use super::Editor;
use crate::{
    buffer::Buffer,
    dialog::{Dialog, Kind},
    document::Edit,
    formats::Reader,
    search::{self, COUNT_CAP, LIVE_LIMIT, Pattern},
};
use std::collections::VecDeque;

const FIND_LIMIT: usize = 1024 * 1024;
const FIND_TOO_LARGE: &str = "Find term exceeds 1 MiB";

#[derive(Default)]
pub struct Search {
    pub term: String,
    pub replacement: String,
    pub case: bool,
    pub word: bool,
    pub find_history: VecDeque<String>,
    pub replace_history: VecDeque<String>,
    pub recall: Option<(usize, String)>,
}

fn remember(history: &mut VecDeque<String>, s: &str) {
    // Do not let one huge selection turn into long-lived input history.
    if s.is_empty() || s.len() > 65536 {
        return;
    }
    history.retain(|x| x != s);
    history.truncate(49);
    history.push_front(s.into());
}

fn readable(r: &Reader) -> bool {
    !r.show_listing && !r.kind.sheet() && r.kind != crate::formats::Kind::Zip
}

fn countable(reader: &Reader) -> bool {
    reader
        .parts
        .iter()
        .map(|p| p.body.stream_len())
        .sum::<usize>()
        <= LIVE_LIMIT
}

struct ReaderHit {
    part: usize,
    start: usize,
    ordinal: Option<(usize, usize)>,
}

/// Section boundaries break a match. Keep only the first (last when
/// searching backwards) candidate on each side of the starting position.
fn reader_match(
    reader: &Reader,
    pat: &Pattern,
    from: crate::buffer::Pos,
    backward: bool,
    inclusive: bool,
) -> Option<ReaderHit> {
    let at = reader.locate(reader.body().offset(from));
    let countable = countable(reader);
    let mut count = 0;
    let (mut preferred, mut wrapped) = (None, None);
    'parts: for (i, section) in reader.parts.iter().enumerate() {
        for start in pat.indices(section.body.stream(), true) {
            count += 1;
            let after = if backward {
                (i, start) < at
            } else if inclusive {
                (i, start) >= at
            } else {
                (i, start) > at
            };
            let slot = if after { &mut preferred } else { &mut wrapped };
            if backward || slot.is_none() {
                *slot = Some((i, start, count))
            }
            if (!countable || count > COUNT_CAP)
                && preferred.is_some()
                && (!backward || (i, start) >= at)
            {
                break 'parts;
            }
        }
    }
    let (part, start, ordinal) = preferred.or(wrapped)?;
    Some(ReaderHit {
        part,
        start,
        ordinal: (countable && count <= COUNT_CAP).then_some((ordinal, count)),
    })
}

fn replacement_status(count: usize) -> String {
    if count == 1 {
        return "Replaced 1 match".into();
    }
    let mut digits = count.to_string();
    let len = digits.len();
    for offset in (3..len).step_by(3) {
        digits.insert(len - offset, ',');
    }
    format!("Replaced {digits} matches")
}

impl Editor {
    pub fn open_find(&mut self, replace: bool) {
        self.doc_mut().commit_table_edit();
        let doc = self.doc();
        let term = if let Some((a, b)) = doc.selection() {
            let Ok(term) = doc.buffer.copy_range(a, b) else {
                self.status = "Not enough memory for the selection — Esc to clear it".into();
                return;
            };
            term
        } else {
            self.search.term.clone()
        };
        self.search.recall = None;
        let d = if replace {
            Dialog::new(
                Kind::Replace,
                "Replace",
                "",
                &["Replace", "Replace All", "Close"],
            )
            .owned_field("Find:", term)
            .field("Replace:", &self.search.replacement)
            .check("Match case", self.search.case)
        } else {
            Dialog::new(Kind::Find, "Find", "", &["Find", "Close"])
                .owned_field("Find:", term)
                .check("Match case", self.search.case)
                .check("Whole word", self.search.word)
        };
        self.dialog = Some(d);
        self.refresh_count();
    }

    pub(super) fn refresh_count(&mut self) {
        let Some(d) = self.dialog.as_mut() else {
            return;
        };
        if !matches!(d.kind, Kind::Find | Kind::Replace) {
            return;
        }
        d.live_find = None;
        d.note.clear();
        let text = d.value(0);
        let doc = &self.docs[self.active];
        let buf = &doc.buffer;
        if text.is_empty() || text.len() > 65536 {
            return;
        }
        let pattern = Pattern::new(text, d.checks[0].1, d.checks.get(1).is_some_and(|c| c.1));
        let single_line = !text.contains('\n');
        if let Some(t) = &doc.table {
            if let Some((count, _)) = t.match_count(buf, &pattern) {
                d.note = match count {
                    0 => "No matches".into(),
                    1 => "1 matching cell".into(),
                    n if n > COUNT_CAP => format!("{COUNT_CAP}+ cells"),
                    _ => format!("{count} matching cells"),
                }
            }
        } else if single_line {
            let n = if let Some(reader) = doc.reader.as_ref().filter(|r| readable(r)) {
                countable(reader).then(|| {
                    reader
                        .parts
                        .iter()
                        .flat_map(|p| pattern.indices(p.body.stream(), true))
                        .take(COUNT_CAP + 1)
                        .count()
                })
            } else {
                (buf.chars() <= LIVE_LIMIT).then(|| {
                    pattern
                        .indices(buf.stream(), false)
                        .take(COUNT_CAP + 1)
                        .count()
                })
            };
            if let Some(n) = n {
                d.note = match n {
                    0 => "No matches".into(),
                    1 => "1 match".into(),
                    n if n > COUNT_CAP => format!("{COUNT_CAP}+ matches"),
                    _ => format!("{n} matches"),
                }
            }
        }
        d.live_find = single_line.then_some(pattern);
    }

    pub(super) fn search_submit(&mut self, d: Dialog, button: usize) {
        let replace = d.kind == Kind::Replace;
        let case = d.checks[0].1;
        let word = d.checks.get(1).is_some_and(|c| c.1);
        let mut fields = d.fields.into_iter();
        let term = fields.next().unwrap().text;
        let mut replacement = fields.next().map_or_else(String::new, |f| f.text);
        let next = if replace {
            self.replace(&term, &mut replacement, case, button == 1)
        } else {
            Some(true)
        };
        // A long selection can still be replaced, but it cannot be
        // reused by Find. Keep the previous usable search and history.
        if term.len() > FIND_LIMIT {
            if next.is_some() {
                self.status = FIND_TOO_LARGE.into();
            }
            return;
        }
        self.search.term = term.into_boxed_str().into_string();
        self.search.case = case;
        self.search.word = word;
        remember(&mut self.search.find_history, &self.search.term);
        if replace {
            // Don't keep a document-sized paste as the initial value
            // of the next dialog, including after a search with no hits.
            self.search.replacement = if replacement.len() > FIND_LIMIT {
                String::new()
            } else {
                replacement.into_boxed_str().into_string()
            };
            remember(&mut self.search.replace_history, &self.search.replacement);
        }
        if let Some(inclusive) = next {
            self.find(false, inclusive)
        }
    }

    /// Return the starting rule for Find Next, or None when finished.
    fn replace(
        &mut self,
        term: &str,
        replacement: &mut String,
        case: bool,
        all: bool,
    ) -> Option<bool> {
        if self.doc().readonly {
            self.status = "File is read-only".into();
            return None;
        }
        if self.doc().table.is_none() {
            if all {
                self.replace_all(term, replacement, case);
                return None;
            }
            let doc = self.doc_mut();
            if let Some((a, b)) = doc.selection()
                && search::same_text(term, doc.buffer.range_chars(a, b), case)
            {
                let whole = a == crate::buffer::Pos::ZERO && b == doc.buffer.end();
                if replacement.len() > FIND_LIMIT {
                    if let Err(msg) = doc.paste(std::mem::take(replacement)) {
                        self.status = msg.into();
                        return None;
                    }
                } else {
                    doc.insert(replacement, Edit::Other);
                }
                if whole {
                    // The previous last line may have scrolled a short
                    // replacement entirely off the left of the screen.
                    doc.left = 0;
                }
                if whole || term.len() > FIND_LIMIT {
                    self.ensure_visible();
                }
                if term.len() > FIND_LIMIT {
                    self.status = replacement_status(1);
                    return None;
                }
            }
            return Some(true);
        }
        let pat = match Pattern::try_new(term, case, false) {
            Ok(pat) => pat,
            Err(msg) => {
                self.status = msg.into();
                return None;
            }
        };
        let doc = &mut self.docs[self.active];
        if all {
            let mut table = doc.table.take().unwrap();
            self.status = match doc
                .change_table(&mut table, None, |t, b| t.replace_all(b, &pat, replacement))
            {
                Ok(n) => replacement_status(n),
                Err(msg) => msg.into(),
            };
            doc.cursor = table.text_position(&doc.buffer);
            doc.table = Some(table);
            self.ensure_visible();
            return None;
        }
        let t = doc.table.as_ref().unwrap();
        let cell = t.current;
        let val = t.value(&doc.buffer, cell);
        let hit = pat.indices(val.chars(), true).next().is_some();
        if hit
            && let Some(r) = pat
                .replace_all(&Buffer::new(&val), replacement)
                .ok()
                .flatten()
        {
            let mut t = doc.table.take().unwrap();
            let index = t.index_at(cell);
            let result = doc.change_table(
                &mut t,
                Some(crate::document::RowChange::Edit(cell, index)),
                |t, b| t.set(b, cell, &r.text),
            );
            doc.table = Some(t);
            if let Err(msg) = result {
                self.status = msg.into();
                return None;
            }
        }
        Some(!hit)
    }

    pub fn find(&mut self, backward: bool, inclusive: bool) {
        self.doc_mut().commit_table_edit();
        if !inclusive && self.search.term.is_empty() {
            self.open_find(false);
            return;
        }
        if self.search.term.len() > FIND_LIMIT {
            self.status = FIND_TOO_LARGE.into();
            return;
        }
        let pat = match Pattern::try_new(&self.search.term, self.search.case, self.search.word) {
            Ok(pat) => pat,
            Err(msg) => {
                self.status = msg.into();
                return;
            }
        };
        let v = self.layout().view;
        if let Some(reader) = self.doc().reader.as_ref().filter(|r| readable(r)) {
            let d = self.doc();
            let from = if backward {
                d.selection().map_or(d.cursor, |(a, _)| a)
            } else {
                d.cursor
            };
            let Some(ReaderHit {
                part,
                start,
                ordinal,
            }) = reader_match(reader, &pat, d.paragraph_pos(from), backward, inclusive)
            else {
                self.status = format!("Not found: {}", self.search.term.replace('\n', "↵"));
                return;
            };
            let end = start + self.search.term.chars().count();
            if part != reader.current {
                self.push_navigation();
                self.doc_mut().set_part(part);
            }
            let d = self.doc_mut();
            d.select_reader(start, end);
            d.reveal_reader(v);
            d.update_desired(v);
            self.status = ordinal.map_or_else(String::new, |(i, n)| format!("Match {i} of {n}"));
            self.ensure_visible();
            return;
        }
        let d = self.doc_mut();
        if let Some(table) = d.table.as_mut() {
            if table.find(&d.buffer, &pat, backward, inclusive) {
                d.cursor = table.text_position(&d.buffer);
                let cell = table.current.name();
                self.status = match table.match_count(&d.buffer, &pat) {
                    Some((n, i)) if i > 0 => format!("Match {i} of {n} in {cell}"),
                    _ => format!("Found in {cell}"),
                };
                self.ensure_visible();
            } else {
                self.status = format!("Not found: {}", self.search.term)
            }
            return;
        }
        let start = if inclusive || backward {
            d.cursor
        } else {
            d.buffer.right(d.cursor)
        };
        if let Some(hit) = pat.find(&d.buffer, start, backward) {
            d.select(hit.a, hit.b);
            d.update_desired(v);
            d.ensure_visible(v);
            self.status = hit
                .ordinal
                .map_or_else(String::new, |(i, n)| format!("Match {i} of {n}"));
        } else {
            self.status = format!("Not found: {}", self.search.term.replace('\n', "↵"))
        }
    }

    fn replace_all(&mut self, term: &str, replacement: &mut String, case: bool) {
        let doc = &mut self.docs[self.active];
        let text = if replacement.len() > FIND_LIMIT {
            std::borrow::Cow::Owned(std::mem::take(replacement))
        } else {
            std::borrow::Cow::Borrowed(replacement.as_str())
        };
        let result = search::replace_text(&doc.buffer, term, text, case);
        match result {
            Err(msg) => self.status = msg.into(),
            Ok(None) if term.len() > FIND_LIMIT => self.status = "No matches".into(),
            Ok(None) => self.status = format!("No matches for “{term}”"),
            Ok(Some(r)) => {
                let whole = r.count == 1 && term.chars().count() == doc.buffer.stream_len();
                let buffer = match Buffer::from_owned(r.text) {
                    Ok(b) => b,
                    Err(msg) => {
                        self.status = msg.into();
                        return;
                    }
                };
                doc.begin(Edit::Other);
                doc.buffer = buffer;
                doc.cursor = doc.buffer.pos(r.end);
                doc.anchor = None;
                if whole {
                    doc.left = 0;
                }
                self.status = replacement_status(r.count);
                self.ensure_visible();
            }
        }
    }
}

impl Editor {
    /// Prefer movement within multiline fields to recalling search terms.
    pub(super) fn recall(&mut self, key: &crate::input::Key) -> bool {
        use crate::input::{Key, Nav};
        if !matches!(key, Key::Nav(Nav::Up | Nav::Down, _)) {
            self.search.recall = None;
            return false;
        }
        let Some(d) = &mut self.dialog else {
            return false;
        };
        if !matches!(d.kind, Kind::Find | Kind::Replace) || d.focus >= d.fields.len() {
            return false;
        }
        let field = &mut d.fields[d.focus];
        let history = if d.focus == 0 {
            &self.search.find_history
        } else {
            &self.search.replace_history
        };
        let (line, _) = field.line_col();
        let selected = match key {
            Key::Nav(Nav::Up, _) if line == 0 && !history.is_empty() => {
                let state = self
                    .search
                    .recall
                    .get_or_insert_with(|| (0, std::mem::take(&mut field.text)));
                state.0 = (state.0 + 1).min(history.len());
                Some(history[state.0 - 1].clone())
            }
            Key::Nav(Nav::Down, _)
                if line + 1 == field.text.split('\n').count() && self.search.recall.is_some() =>
            {
                let (n, s) = self.search.recall.take().unwrap();
                if n <= 1 {
                    Some(s)
                } else {
                    self.search.recall = Some((n - 1, s));
                    history.get(n - 2).cloned()
                }
            }
            _ => {
                self.search.recall = None;
                None
            }
        };
        if let Some(s) = selected {
            field.cursor = s.chars().count();
            field.text = s;
            field.pristine = false;
            self.refresh_count();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        input::{Key, Nav},
    };

    fn selected() -> Editor {
        let mut e = Editor::new(40, 120, Config::default());
        e.search.term = "last".into();
        e.search.find_history.push_back(e.search.term.clone());
        e.doc_mut().buffer = Buffer::new(&"é".repeat(FIND_LIMIT / 2 + 1));
        e.doc_mut().select_all();
        e
    }

    #[test]
    fn rejected_selection_does_not_replace_the_last_usable_search() {
        let mut e = selected();
        e.open_find(false);
        let field = &e.dialog.as_ref().unwrap().fields[0];
        assert_eq!(field.cursor, FIND_LIMIT / 2 + 1);
        assert_eq!(field.text.len(), FIND_LIMIT + 2);
        e.update(Key::Enter);
        assert!(e.dialog.is_none());
        assert_eq!(e.status, FIND_TOO_LARGE);
        assert_eq!(e.search.term, "last");
        assert_eq!(e.search.find_history, ["last"]);
    }

    #[test]
    fn a_large_replacement_paste_is_used_only_for_the_submitted_command() {
        for term in ["absent", "hit"] {
            let mut e = Editor::new(40, 120, Config::default());
            e.doc_mut().buffer = Buffer::new("hit");
            e.open_find(true);
            e.update(Key::Paste(term.into()));
            e.update(Key::Tab);
            let pasted = "π\n".repeat(350_000);
            let original = pasted.as_ptr();
            let len = pasted.len();
            e.update(Key::Paste(pasted));
            assert_eq!(e.dialog.as_ref().unwrap().fields[1].text.as_ptr(), original);
            e.submit(1);
            assert_eq!(e.search.term, term);
            assert_eq!(e.search.replacement.capacity(), 0);
            assert!(e.search.replace_history.is_empty());
            if term == "hit" {
                assert_eq!(e.doc().buffer.bytes(), len);
                e.update(Key::Ctrl('z'));
            }
            assert_eq!(&*e.doc().buffer.text(), "hit");
        }
    }

    #[test]
    fn replacing_a_large_selection_does_not_leave_an_unusable_search_behind() {
        for button in [0, 1] {
            let mut e = selected();
            e.ensure_visible();
            assert!(e.doc().left > 0);
            e.open_find(true);
            e.update(Key::Tab);
            e.update(Key::Paste("hi\n🌲".into()));
            e.submit(button);
            assert_eq!(e.doc().buffer.stream().collect::<String>(), "hi\n🌲");
            assert_eq!(e.doc().cursor, e.doc().buffer.end());
            assert_eq!(e.doc().left, 0);
            assert_eq!(e.status, "Replaced 1 match");
            assert_eq!(e.search.term, "last");
            assert_eq!(e.search.find_history, ["last"]);
            e.update(Key::Ctrl('z'));
            assert_eq!(e.doc().buffer.bytes(), FIND_LIMIT + 2);
            assert!(e.doc().buffer.stream().all(|c| c == 'é'));
        }
    }

    #[test]
    fn replacing_a_multiline_selection_reveals_a_short_result() {
        let mut e = Editor::new(24, 80, Config::default());
        e.doc_mut().buffer = Buffer::new(&format!("header\n{}", "line".repeat(100)));
        e.update(Key::Ctrl('a'));
        assert!(e.doc().left > 0);
        e.open_find(true);
        e.update(Key::Tab);
        e.update(Key::Char('X'));
        e.submit(1);
        assert_eq!(e.doc().left, 0);
        assert_eq!(e.doc().buffer.text(), "X");
    }

    #[test]
    fn retyping_or_erasing_a_large_seed_releases_its_storage() {
        for replace in [false, true] {
            let mut e = selected();
            e.open_find(replace);
            e.update(Key::Char('界'));
            let field = &e.dialog.as_ref().unwrap().fields[0];
            assert_eq!(field.text, "界");
            assert_eq!(field.cursor, 1);
            assert!(field.text.capacity() < 1024);
            e.update(Key::Esc);
            e.open_find(replace);
            e.update(Key::Backspace);
            let field = &e.dialog.as_ref().unwrap().fields[0];
            assert_eq!(field.cursor, 0);
            assert_eq!(field.text.capacity(), 0);
        }
    }

    #[test]
    fn a_recalled_draft_lives_only_as_long_as_the_search_dialog() {
        let mut e = selected();
        e.open_find(false);
        e.update(Key::Nav(Nav::Up, Default::default()));
        assert_eq!(e.dialog.as_ref().unwrap().value(0), "last");
        e.update(Key::Nav(Nav::Down, Default::default()));
        assert_eq!(e.dialog.as_ref().unwrap().value(0).len(), FIND_LIMIT + 2);
        e.update(Key::Nav(Nav::Up, Default::default()));
        assert!(e.search.recall.is_some());
        e.submit(1); // Clicking Close skips dialog_key.
        assert!(e.search.recall.is_none());
    }
}
