//! Same byte/event and state wire format as tools/Oracle.hs.
use cmedit_rs::{
    config::Config,
    editor::{Editor, Effect},
    input::{Decoder, Key, Mods},
};
use std::io::{self, BufRead, Write};

fn input_event(key: &Key) -> String {
    let flags = |m: &Mods| format!("{}{}{}", m.shift as u8, m.alt as u8, m.ctrl as u8);
    match key {
        Key::Char(c) => format!("Char {}", *c as u32),
        Key::Ctrl(c) => format!("Ctrl {}", *c as u32),
        Key::CtrlShift(c) => format!("CtrlShift {}", *c as u32),
        Key::Alt(c) => format!("Alt {}", *c as u32),
        Key::Function(n, m) => format!("F{n} {}", flags(m)),
        Key::Nav(n, m) => format!("{n:?} {}", flags(m)),
        Key::Focus(b) => format!("Focus {}", *b as u8),
        Key::Mouse(e) => format!(
            "Mouse {:?} {} {} {} {} {}",
            e.button,
            e.x,
            e.y,
            e.pressed as u8,
            e.drag as u8,
            flags(&e.mods)
        ),
        Key::Paste(s) => std::iter::once("Paste".to_owned())
            .chain(s.chars().map(|c| (c as u32).to_string()))
            .collect::<Vec<_>>()
            .join(" "),
        Key::Reply(_) => "Reply".to_owned(),
        _ => format!("{key:?}"),
    }
}

fn main() -> io::Result<()> {
    let mode = std::env::args().nth(1);
    let viewport = mode.as_deref() == Some("viewport");
    let mut out = io::BufWriter::new(io::stdout().lock());
    let initial = || Editor::new(40, 120, Default::default());
    let mut e = initial();
    let mut decoder = Decoder::default();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.is_empty() {
            e = initial();
            continue;
        }
        if let Some(header) = line.strip_prefix('@') {
            let fields: Vec<_> = header.split_whitespace().collect();
            let [
                rows,
                cols,
                tab,
                spaces,
                auto,
                wrap,
                numbers,
                vbar,
                hbar,
                path,
            ] = fields[..]
            else {
                panic!("bad edit trace header");
            };
            let cfg = Config {
                tab_width: tab.parse().unwrap(),
                spaces: spaces == "1",
                auto_indent: auto == "1",
                wrap: wrap == "1",
                numbers: numbers == "1",
                vertical_bar: vbar == "1",
                horizontal_bar: hbar == "1",
                ..Default::default()
            };
            e = Editor::new(rows.parse().unwrap(), cols.parse().unwrap(), cfg);
            e.doc_mut().path = (path != "-").then(|| path.into());
            continue;
        }
        let bytes = line
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect::<Vec<u8>>();
        let keys = decoder.feed(&bytes, true);
        assert_eq!(keys.len(), 1, "{bytes:?}");
        if mode.as_deref() == Some("input") {
            // Every possible boundary may occur in a PTY read. Decode
            // one byte at a time as well as in a single system call.
            let mut split = Decoder::default();
            let mut events = Vec::new();
            for byte in &bytes {
                events.extend(split.feed(std::slice::from_ref(byte), false));
            }
            events.extend(split.feed(&[], true));
            assert_eq!(events, keys, "{bytes:?}");
            writeln!(out, "{}", input_event(&keys[0]))?;
            continue;
        }
        for key in keys {
            if e.update(key).contains(&Effect::Paste) && !e.clipboard.is_empty() {
                e.update(Key::Paste(e.clipboard.clone()));
            }
        }
        let doc = e.doc();
        let p = doc.cursor;
        let (l, c) = doc
            .anchor
            .filter(|&q| q != p)
            .map_or((-1, -1), |q| (q.line as isize, q.col as isize));
        let (u, r) = doc.history_depths();
        write!(
            out,
            "{} {} {l} {c} {} {} {u} {r} {}",
            p.line,
            p.col,
            doc.modified() as u8,
            doc.overwrite as u8,
            doc.desired
        )?;
        if viewport {
            let view = e.layout().view;
            write!(
                out,
                " {} {} {} {} {} {}",
                doc.top.line,
                doc.left,
                e.config.wrap as u8,
                e.config.numbers as u8,
                view.width,
                view.height
            )?;
        }
        write!(out, "|")?;
        for (i, ch) in doc.buffer.text().chars().enumerate() {
            if i > 0 {
                write!(out, ",")?
            }
            write!(out, "{}", ch as u32)?;
        }
        write!(out, "|")?;
        for (i, ch) in e.clipboard.chars().enumerate() {
            if i > 0 {
                write!(out, ",")?
            }
            write!(out, "{}", ch as u32)?;
        }
        writeln!(out)?;
    }
    Ok(())
}
