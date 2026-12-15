use super::Editor;
use crate::{
    buffer::Buffer,
    dialog::{Dialog, Kind},
    document::Edit,
    formats::Reader,
    search::{COUNT_CAP, LIVE_LIMIT, Pattern},
};
use std::collections::VecDeque;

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
        let term = doc.selection().map_or_else(
            || self.search.term.clone(),
            |(a, b)| doc.buffer.range(a, b).into_owned(),
        );
        self.search.recall = None;
        let d = if replace {
            Dialog::new(
                Kind::Replace,
                "Replace",
                "",
                &["Replace", "Replace All", "Close"],
            )
            .field("Find:", &term)
            .field("Replace:", &self.search.replacement)
            .check("Match case", self.search.case)
        } else {
            Dialog::new(Kind::Find, "Find", "", &["Find", "Close"])
                .field("Find:", &term)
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
        self.search.term = d.value(0).into();
        self.search.case = d.checks[0].1;
        self.search.word = d.checks.get(1).is_some_and(|c| c.1);
        remember(&mut self.search.find_history, &self.search.term);
        if replace {
            self.search.replacement = d.value(1).into();
            remember(&mut self.search.replace_history, &self.search.replacement);
            if self.doc().readonly {
                self.status = "File is read-only".into();
                return;
            }
            let pat = Pattern::new(&self.search.term, self.search.case, self.search.word);
            if self.doc().table.is_some() {
                let doc = &mut self.docs[self.active];
                if button == 1 {
                    let mut table = doc.table.take().unwrap();
                    self.status = match doc.change_table(&mut table, None, |t, b| {
                        t.replace_all(b, &pat, &self.search.replacement)
                    }) {
                        Ok(n) => replacement_status(n),
                        Err(msg) => msg.into(),
                    };
                    doc.cursor = table.text_position(&doc.buffer);
                    doc.table = Some(table);
                    self.ensure_visible();
                } else {
                    let t = doc.table.as_ref().unwrap();
                    let cell = t.current;
                    let val = t.value(&doc.buffer, cell);
                    let hit = pat.indices(val.chars(), true).next().is_some();
                    if hit
                        && let Some(r) = pat
                            .replace_all(&Buffer::new(&val), &self.search.replacement)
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
                            return;
                        }
                    }
                    self.find(false, !hit)
                }
                return;
            }
            if button == 1 {
                self.replace_all(&pat);
                return;
            }
            let doc = &mut self.docs[self.active];
            if let Some((a, b)) = doc.selection()
                && pat.matches(&doc.buffer.range(a, b))
            {
                doc.insert(&self.search.replacement, Edit::Other)
            }
        }
        self.find(false, true)
    }

    pub fn find(&mut self, backward: bool, inclusive: bool) {
        self.doc_mut().commit_table_edit();
        if !inclusive && self.search.term.is_empty() {
            self.open_find(false);
            return;
        }
        if self.search.term.len() > 1024 * 1024 {
            self.status = "Find term exceeds 1 MiB".into();
            return;
        }
        let pat = Pattern::new(&self.search.term, self.search.case, self.search.word);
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

    fn replace_all(&mut self, pat: &Pattern) {
        let doc = &mut self.docs[self.active];
        match pat.replace_all(&doc.buffer, &self.search.replacement) {
            Err(msg) => self.status = msg.into(),
            Ok(None) => self.status = format!("No matches for “{}”", self.search.term),
            Ok(Some(r)) => {
                doc.begin(Edit::Other);
                doc.buffer = Buffer::new(&r.text);
                doc.cursor = doc.buffer.pos(r.end);
                doc.anchor = None;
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
                    .get_or_insert_with(|| (0, field.text.clone()));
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
