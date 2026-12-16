//! Handle one accepted request per frame. A waiting client is attached to
//! the stable document ID, so switching tabs or saving as cannot release it.
use crate::{
    buffer::{Buffer, Pos},
    control::{Content, Request},
    document::{Document, Eol, Format},
    editor::Editor,
    file,
};

// Distinct labels keep simultaneous pipe documents recognisable without
// changing their detected file types or assigning a filesystem path.
fn pipe_label(e: &Editor, name: &str, text: &str) -> String {
    let title = crate::control::doc_title(name, text);
    let used: std::collections::HashSet<_> =
        e.docs.iter().filter_map(|d| d.label.as_deref()).collect();
    if !used.contains(title.as_str()) {
        return title;
    }
    let (base, ext) = title
        .rsplit_once('.')
        .expect("doc_title supplies an extension");
    let mut n = 2;
    loop {
        let candidate = format!("{base} ({n}).{ext}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        n += 1;
    }
}

pub(super) fn open(e: &mut Editor, r: Request) -> Result<Option<u64>, String> {
    match r.content {
        Content::Open(path, line) => {
            let path = file::canonical(&path).map_err(|err| err.to_string())?;
            if path.is_dir() {
                return Err("Cannot open a directory in a file tab".into());
            }
            e.dismiss_for_open();
            super::load(e, &path);
            if e.doc().path.as_ref() != Some(&path) {
                return Err(e.status.clone());
            }
            if let Some(line) = line {
                e.doc_mut().leave_rtf();
                e.doc_mut().goto_text(Pos::start(line.saturating_sub(1)))
            }
        }
        Content::Text(title, text) => {
            let name = if title.is_empty() {
                e.terminal
                    .tab()
                    .map_or_else(|| "stdin".into(), |t| t.pipe_title())
            } else {
                title
            };
            let (buffer, final_newline) = Buffer::from_file(&text);
            let mut doc = Document::new(
                buffer,
                Format {
                    final_newline,
                    eol: Eol::detect(&text),
                    bom: false,
                },
            );
            doc.readonly = true;
            doc.label = Some(pipe_label(e, &name, &text));
            let _ = doc.open_table();
            e.dismiss_for_open();
            e.loaded(doc)
        }
    }
    e.ensure_visible();
    if r.wait {
        e.status = "Command waiting for this tab to close".into()
    }
    Ok(r.wait.then_some(e.doc().id))
}
