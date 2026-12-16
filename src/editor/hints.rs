//! The footer displays shortcuts for the surface with keyboard focus.
//! Labels are presentation only. A press dispatches the original Key, so
//! keyboard guards apply and nothing ever infers a command from a string.
use super::{Editor, mouse::Drag};
use crate::{
    input::{Key, Mods, Nav},
    width,
};
use std::borrow::Cow;

type Text = Cow<'static, str>;
struct Hint {
    key: Text,
    label: Text,
    action: Option<Key>,
}
fn key(k: impl Into<Text>, label: impl Into<Text>, action: Key) -> Hint {
    Hint {
        key: k.into(),
        label: label.into(),
        action: Some(action),
    }
}
fn inert(k: &'static str, label: &'static str) -> Hint {
    Hint {
        key: k.into(),
        label: label.into(),
        action: None,
    }
}
fn function(n: u8) -> Key {
    Key::Function(n, Mods::default())
}
fn menu() -> Hint {
    key("F10", "Menu", function(10))
}
fn open() -> Hint {
    key("^O", "Open", Key::Ctrl('o'))
}
fn close() -> Hint {
    key("^W", "Close", Key::Ctrl('w'))
}
fn quit() -> Hint {
    key("^Q", "Quit", Key::Ctrl('q'))
}
fn save() -> Hint {
    key("^S", "Save", Key::Ctrl('s'))
}
fn copy() -> Hint {
    key("^C", "Copy", Key::Ctrl('c'))
}
fn paste() -> Hint {
    key("^V", "Paste", Key::Ctrl('v'))
}
fn undo() -> Hint {
    key("^Z", "Undo", Key::Ctrl('z'))
}
fn find() -> Hint {
    key("^F", "Find", Key::Ctrl('f'))
}
fn mark() -> Hint {
    key("F2", "Bookmark", function(2))
}
fn next_mark() -> Hint {
    key(
        "S+F2",
        "NextMark",
        Key::Function(
            2,
            Mods {
                shift: true,
                ..Default::default()
            },
        ),
    )
}
fn nav(k: &'static str, label: &'static str, n: Nav) -> Hint {
    key(k, label, Key::Nav(n, Mods::default()))
}

#[cfg(test)]
pub(crate) fn test_hints(e: &Editor) -> Vec<(String, String, Option<Key>)> {
    let mut hints = items(e);
    if hints.is_empty() {
        hints.extend(plain())
    }
    hints
        .into_iter()
        .map(|h| (h.key.into_owned(), h.label.into_owned(), h.action))
        .collect()
}
fn items(e: &Editor) -> Vec<Hint> {
    use Key::{Alt, Char, Ctrl, CtrlShift, Enter, Esc, Tab};
    if let Some(st) = &e.settings {
        if st.popup.is_some() {
            return vec![
                key("Enter", "Choose", Enter),
                key("Esc", "Close list", Esc),
                inert("↑↓", "Select"),
                key("Home", "First", Key::Nav(Nav::Home, Mods::default())),
                key("End", "Last", Key::Nav(Nav::End, Mods::default())),
            ];
        }
        let mut items = vec![save(), key("Esc", "Cancel", Esc), key("Tab", "Next", Tab)];
        if st.button.is_none() {
            items.push(key("Enter", "Change", Enter));
            if !crate::settings::ROWS[st.selected].toggle()
                && st.layout(e.rows, e.cols).dropdown(st, 0).is_some()
            {
                items.push(key(
                    "A+↓",
                    "List",
                    Key::Nav(
                        Nav::Down,
                        Mods {
                            alt: true,
                            ..Mods::default()
                        },
                    ),
                ));
            }
            items.push(inert("←→", "Change"));
        }
        items.push(inert("↑↓", "Select"));
        return items;
    }
    let doc = e.doc();
    let p = &e.terminal;
    if p.focused && p.visible {
        let mut items = Vec::with_capacity(8);
        let spec = e.config.terminal_key;
        items.push(key(spec.label(true), "Editor", spec.key()));
        if let Some(t) = p.tab() {
            if t.exit.is_some() {
                items.extend([
                    key("Enter", "Restart", Enter),
                    key("^D", "Close", Ctrl('d')),
                ]);
            }
            let shift = Mods {
                shift: true,
                ..Default::default()
            };
            items.extend([
                key("S+PgUp", "Scroll", Key::Nav(Nav::PageUp, shift)),
                key("S+PgDn", "Down", Key::Nav(Nav::PageDown, shift)),
            ]);
            if t.selection.is_some() {
                items.push(copy());
            }
            if p.tabs.len() > 1 {
                items.push(key(
                    "^PgDn",
                    "NextTerm",
                    Key::Nav(
                        Nav::PageDown,
                        Mods {
                            ctrl: true,
                            ..Default::default()
                        },
                    ),
                ));
            }
            if t.exit.is_some() || !t.vt.alternate() {
                items.push(menu());
            }
        }
        return items;
    }
    if e.panel.visible {
        let mut items = vec![
            key("Enter", "Search/Open", Enter),
            key("Tab", "Field", Tab),
            key("A+C", "Case", Alt('c')),
            key("A+W", "Word", Alt('w')),
            key("A+X", "Regex", Alt('x')),
            key("A+D", "Docs", Alt('d')),
            key("A+H", "Replace", Alt('h')),
            key("Esc", "Editor", Esc),
        ];
        if e.panel.replace {
            items.extend([
                key("A+R", "ReplaceAll", Alt('r')),
                key("^↵", "ReplaceFile", Key::ModEnter),
            ]);
        }
        items.extend([inert("↑↓", "Move"), inert("←→", "Fold")]);
        return items;
    }
    let mut items = Vec::new();
    if e.doc().is_activity() && !e.explorer.focused {
        return vec![
            key("Enter", "Jump", Enter),
            key("r", "Rerun", Char('r')),
            key("c", "CopyCmd", Char('c')),
            key("k", "Interrupt", Char('k')),
            key("K", "Kill", Char('K')),
            key("e", "CSV", Char('e')),
            find(),
            close(),
            quit(),
            menu(),
        ];
    }
    if let Some(field) = e.naming() {
        items.extend([
            key(
                "Enter",
                if field.creating() { "Create" } else { "Rename" },
                Enter,
            ),
            key("Esc", "Cancel", Esc),
            key("^A", "Select All", Ctrl('a')),
            key("^X", "Cut", Ctrl('x')),
            copy(),
            paste(),
            key("^Z", "Reset", Ctrl('z')),
            key("Tab", "Accept", Tab),
            menu(),
        ]);
        return items;
    }
    let working = e.file_work || e.transfer.active.is_some();
    if working && (e.explorer.focused || doc.folder.is_some()) {
        let label = if e.file_work {
            "Stop"
        } else if e.transfer.active == Some(true) {
            "StopAfterFile"
        } else {
            "StopTransfer"
        };
        items.push(key("Esc", label, Esc));
    }
    if e.explorer.focused {
        items.extend([
            inert("↑↓", "Move"),
            key("↵", "Open", Enter),
            nav("Ins", "New", Nav::Insert),
            key("F2", "Rename", function(2)),
            nav("Del", "Delete", Nav::Delete),
            key("^X", "Cut", Ctrl('x')),
            copy(),
            key(".", "Hidden", Char('.')),
            key("^B", "Editor", Ctrl('b')),
        ]);
        return items;
    }
    if e.panel.total > 0 && doc.folder.as_ref().is_none_or(|f| f.look.is_none()) {
        items.push(key(
            "F7",
            format!("Results({})", e.panel.total),
            function(7),
        ));
    }
    if let Some(f) = &doc.folder {
        if let Some(q) = &f.look {
            items.extend([
                key("Space", "Close", Char(' ')),
                key("Enter", "Open", Enter),
                if f.details {
                    nav("↑", "Previous", Nav::Up)
                } else {
                    nav("←", "Previous", Nav::Left)
                },
                if f.details {
                    nav("↓", "Next", Nav::Down)
                } else {
                    nav("→", "Next", Nav::Right)
                },
                if q.pages > 1 {
                    nav("PgUp", "PrevPage", Nav::PageUp)
                } else {
                    nav("Home", "First", Nav::Home)
                },
                if q.pages > 1 {
                    nav("PgDn", "NextPage", Nav::PageDown)
                } else {
                    nav("End", "Last", Nav::End)
                },
                key("Esc", "Close", Esc),
                quit(),
                menu(),
            ]);
        } else if f.search_focused() {
            items.extend([
                key("↵", "Open", Enter),
                nav("↓", "Results", Nav::Down),
                key("Esc", "Close", Esc),
                menu(),
            ]);
        } else if let Some(field) = &f.location {
            items.extend([key("Tab", "Complete", Tab), key("↵", "Go", Enter)]);
            if !field.open {
                items.push(nav("↓", "List", Nav::Down));
            }
            items.push(key(
                "Esc",
                if field.open { "CloseList" } else { "Cancel" },
                Esc,
            ));
            items.push(menu());
        } else {
            items.extend([inert("←↑→↓", "Move"), key("↵", "Open", Enter)]);
            if f.active().is_some() {
                items.push(key("Space", "QuickLook", Char(' ')));
            }
            items.push(key("Bksp", "Up", Key::Backspace));
            if e.folder_history().0 {
                items.push(key(
                    "A+←",
                    "Back",
                    Key::Nav(
                        Nav::Left,
                        Mods {
                            alt: true,
                            ..Default::default()
                        },
                    ),
                ));
            }
            items.extend([
                key("^L", "Path", Ctrl('l')),
                key("/", "Search", Char('/')),
                key("^A", "All", Ctrl('a')),
            ]);
            if !f.marks.is_empty() {
                items.push(key("Esc", "Clear", Esc));
            }
            if !f.searching() {
                items.push(key("A+S", "Sort", Alt('s')));
            }
            if f.details {
                items.push(key(
                    if e.caps.extended_keys { "^1" } else { "⊞" },
                    "Grid",
                    Ctrl('1'),
                ));
            } else {
                items.extend([
                    key(
                        if e.caps.extended_keys { "^2" } else { "☰" },
                        "Details",
                        Ctrl('2'),
                    ),
                    key("+", "Bigger", Char('+')),
                    key("-", "Smaller", Char('-')),
                ]);
            }
            items.extend([key("^X", "Cut", Ctrl('x')), copy()]);
            if e.explorer.clip.is_some() {
                items.push(paste());
            }
            items.extend([
                key(".", "Hidden", Char('.')),
                nav("Ins", "New", Nav::Insert),
            ]);
            if f.marks.len() <= 1 {
                items.push(key("F2", "Rename", function(2)));
            }
            items.extend([nav("Del", "Delete", Nav::Delete), menu()]);
        }
    } else if e.editing_picture() {
        let p = doc.picture.as_ref().unwrap();
        use crate::picture::Tool;
        if p.cropping {
            return vec![
                key("Enter", "Apply", Enter),
                key("Esc", "Cancel", Esc),
                inert("A+drag", "Turn"),
                inert("wheel", "Zoom"),
                key("Bksp", "Reset", Key::Backspace),
                inert("[]", "Rotate"),
                inert("A+wheel", "Turn"),
                save(),
            ];
        }
        if p.source_pick {
            return vec![inert("click", "Set source"), key("Esc", "Cancel", Esc)];
        }
        if matches!(p.tool, Tool::Clone | Tool::Heal) {
            let heal = p.tool == Tool::Heal;
            let source = p.source.is_some();
            if heal {
                items.push(inert(
                    "drag",
                    if source {
                        "Heal: from source"
                    } else {
                        "Heal: auto"
                    },
                ));
            } else if source {
                items.push(inert("drag", "Clone"));
            }
            items.extend([
                inert("A+click", "Set source"),
                inert("wheel", "Size"),
                inert("^wheel", "Zoom"),
                key("G", "Source", Char('g')),
            ]);
            if source {
                items.push(key(
                    "Bksp",
                    if heal { "Auto" } else { "Clear" },
                    Key::Backspace,
                ));
            }
            items.extend([undo(), save(), key("E", "Done", Char('e'))]);
            return items;
        }
        if p.text.is_none()
            && p.selected.is_none()
            && matches!(
                p.tool,
                Tool::Pen
                    | Tool::Marker
                    | Tool::Line
                    | Tool::Arrow
                    | Tool::Rect
                    | Tool::Oval
                    | Tool::Number
            )
        {
            items.extend([
                inert("drag", "Draw"),
                key("Tab", "Tools", Tab),
                inert("PMLAROTNSH", "Tool"),
                key("X", "Crop", Char('x')),
                key("C", "Colour", Char('c')),
                inert("wheel", "Size"),
                inert("^wheel", "Zoom"),
                key("F", "Fill", Char('f')),
                undo(),
                save(),
                key("E", "Done", Char('e')),
                copy(),
                key("^Y", "Redo", Ctrl('y')),
                key("0", "Fit", Char('0')),
                quit(),
                menu(),
            ]);
            return items;
        }
        let primary = if p.text.is_some() {
            key("Enter", "Place", Enter)
        } else {
            key("E", "Done", Char('e'))
        };
        items.extend([
            primary,
            save(),
            undo(),
            key("^Y", "Redo", Ctrl('y')),
            key("Tab", "Tools", Tab),
            copy(),
            key("0", "Fit", Char('0')),
            quit(),
            menu(),
        ]);
    } else if let Some(v) = doc.vector.as_ref().filter(|v| v.visible) {
        let mode = key(
            "a",
            v.mode.next(e.image_protocol().is_some()).hint(),
            Char('a'),
        );
        if let Some(p) = doc.pages() {
            items.extend([
                key("Alt+T", "Text", Alt('t')),
                key("w", if p.width { "Page" } else { "Width" }, Char('w')),
                key("s", if p.select { "Zoom" } else { "Select" }, Char('s')),
                mode,
                key("0", "Fit", Char('0')),
                key("^G", "Page", Ctrl('g')),
                find(),
                copy(),
                quit(),
                menu(),
                mark(),
                next_mark(),
            ]);
        } else {
            items.extend([
                key("Alt+T", "Source", Alt('t')),
                key("0", "Fit", Char('0')),
                key("w", "Width", Char('w')),
                key("+", "Zoom In", Char('+')),
                key("-", "Zoom Out", Char('-')),
                mode,
                save(),
                quit(),
                menu(),
            ]);
        }
    } else if let Some(img) = &doc.image {
        let pixels = e.image_protocol().is_some();
        if pixels && !e.config.readonly {
            items.push(key("E", "Edit", Char('e')));
        }
        let mode = if pixels {
            img.mode.next(true).hint()
        } else {
            "ASCII/Colour"
        };
        items.extend([key("a", mode, Char('a')), key("^C", "CopyImage", Ctrl('c'))]);
        if doc.modified() {
            items.push(save());
        }
        items.extend([
            open(),
            close(),
            quit(),
            menu(),
            inert("+-", "Zoom"),
            key("0", "Fit", Char('0')),
            key("F2", "Mark", function(2)),
            next_mark(),
            key("w", "Width", Char('w')),
            key("+", "Zoom In", Char('+')),
            key("-", "Zoom Out", Char('-')),
        ]);
    } else if doc.pager.is_some() {
        items.extend([
            inert("↑↓", "Move"),
            nav("PgUp", "Previous", Nav::PageUp),
            nav("PgDn", "Next", Nav::PageDown),
            key("^G", "Go to Line", Ctrl('g')),
            mark(),
            copy(),
            quit(),
            close(),
            menu(),
        ]);
    } else if let Some(r) = &doc.reader {
        if let Some(unit) = doc.unit() {
            items.extend([
                inert("[ ]", unit),
                key("^G", format!("GoTo{unit}"), Ctrl('g')),
            ]);
        }
        items.extend([mark(), next_mark(), find(), copy()]);
        let toggle = if r.show_listing {
            Some("Document")
        } else if r.markup.is_some() {
            Some("Markup")
        } else if r.pages.is_some() {
            Some("Pages")
        } else if r.listing.is_some() {
            Some("Archive")
        } else {
            None
        };
        if let Some(label) = toggle {
            items.push(key("A+T", label, Alt('t')));
        }
        items.extend([open(), close(), quit(), menu()]);
    } else if let Some(table) = &doc.table {
        if doc.readonly {
            items.extend([
                inert("↑↓←→", "Move"),
                key("Tab", "Next", Tab),
                copy(),
                find(),
                key("F3", "FindNext", function(3)),
                key("^S+S", "SaveAs", CtrlShift('s')),
                key("A+T", "Text", Alt('t')),
                close(),
                menu(),
            ]);
        } else if table.edit.is_some() {
            items.extend([
                key("Enter", "Commit", Enter),
                key("Esc", "Cancel", Esc),
                key("Tab", "Next", Tab),
                key("S+↵", "Newline", Key::ModEnter),
                save(),
                key("A+T", "Text", Alt('t')),
                menu(),
            ]);
        } else {
            items.extend([
                key("Enter", "Edit", Enter),
                key("Tab", "Next", Tab),
                inert("A+↑↓", "Row"),
                inert("A+S+←→", "Col"),
                key(
                    "^Del",
                    "DelRow",
                    Key::Nav(
                        Nav::Delete,
                        Mods {
                            ctrl: true,
                            ..Default::default()
                        },
                    ),
                ),
                key("A+Bksp", "DelCol", Alt('\x7f')),
                save(),
                key("A+T", "Text", Alt('t')),
                menu(),
            ]);
        }
    } else if doc.readonly {
        items.extend([
            copy(),
            open(),
            find(),
            key("^G", "Go To", Ctrl('g')),
            key("^S+S", "SaveAs", CtrlShift('s')),
            close(),
            quit(),
            menu(),
        ]);
    } else if !items.is_empty() {
        items.extend(plain());
    }
    items
}

fn plain() -> [Hint; 9] {
    [
        save(),
        open(),
        find(),
        key("^G", "Go To", Key::Ctrl('g')),
        undo(),
        key("^X", "Cut", Key::Ctrl('x')),
        paste(),
        quit(),
        menu(),
    ]
}

fn layout(e: &Editor) -> impl Iterator<Item = (usize, usize, Hint)> + use<> {
    // Keep ordinary typing free of heap allocations for the footer.
    let items = items(e);
    let default = items.is_empty().then(plain);
    fit(
        e.cols,
        items.into_iter().chain(default.into_iter().flatten()),
    )
}

fn fit(
    width: usize,
    hints: impl Iterator<Item = Hint>,
) -> impl Iterator<Item = (usize, usize, Hint)> {
    let mut x = 1;
    hints.map_while(move |h| {
        if x >= width {
            return None;
        }
        let start = x;
        let size = width::cells(&h.key) + 1 + width::cells(&h.label);
        x += size + 2;
        Some((start, size.min(width - start), h))
    })
}

pub fn hint_positions(e: &Editor) -> impl Iterator<Item = (usize, Text, Text)> + use<> {
    layout(e).map(|(x, _, h)| (x, h.key, h.label))
}

impl Editor {
    pub(super) fn hints_active(&self) -> bool {
        if self.settings.is_some() {
            return self.rows >= 3;
        }
        let d = self.doc();
        self.loading.is_none()
            && !self.picture_busy
            && self.menu.is_none()
            && self.dialog.is_none()
            && self.picker.is_none()
            && self.explorer.modal.is_none()
            && self.completion.is_none()
            && !self.explorer.dragging
            && matches!(self.drag, Drag::None)
            && matches!(self.terminal.drag, crate::terminal::Drag::None)
            && d.table.as_ref().is_none_or(|t| t.dragging.is_none())
            && d.image_drag.is_none()
            && d.vector.as_ref().is_none_or(|v| v.drag.is_none())
            && d.pages()
                .is_none_or(|p| p.gesture == crate::vector::pages::Gesture::None)
            && d.folder.as_ref().is_none_or(|f| f.drag.is_none())
            && d.picture
                .as_ref()
                .is_none_or(|p| !p.dragging && p.panel.drag.is_none())
    }
    pub(super) fn hint_at(&self, col: usize) -> Option<Key> {
        hit(self.cols, col, layout(self))
    }
}

fn hit(
    cols: usize,
    col: usize,
    mut entries: impl Iterator<Item = (usize, usize, Hint)>,
) -> Option<Key> {
    entries.find_map(|(x, w, h)| {
        if (x..x + w).contains(&col) && x + width::cells(&h.key) <= cols {
            h.action
        } else {
            None
        }
    })
}

#[cfg(test)]
#[path = "../../tests/original/hint_bar.rs"]
pub(crate) mod original_hint_bar;
