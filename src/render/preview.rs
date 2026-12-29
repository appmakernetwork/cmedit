//! Cell text and optional graphics share Quick Look's one body rectangle.
use super::{Screen, Style, transport::Transport};
use crate::{
    caps::Protocol,
    dialog::Rect,
    editor::{Editor, Layout},
    folder::{
        Folder,
        details::size,
        preview::{Preview, Request, body, center, shown},
    },
    width,
};
use std::fmt::Write;

pub(super) const FIRST: u32 = 2_700_000_000;
pub(super) const IDS: u32 = 100_000_000;

fn picture_rect(e: &Editor, v: &Preview) -> Option<Rect> {
    let mut b = body(e.layout());
    if v.card {
        b.h = b.h.saturating_sub(v.lines.len() + 1)
    }
    let r = center(b, e.caps.cell_size()?, v.image.as_ref()?);
    (r.w > 0 && r.h > 0).then_some(r)
}
pub(super) fn draw(e: &Editor, l: Layout, s: &mut Screen, f: &Folder) {
    s.cursor = None;
    let Some(file) = f.active() else { return };
    let q = f.look.as_ref().unwrap();
    let b = body(l);
    let answer = shown(e);
    let header = b.y - 1;
    let (x, w) = (l.left, l.view.width);
    let mut parts = vec![file.name.clone()];
    if !f.typeahead.is_empty() {
        parts.push(f.type_note())
    }
    if !file.dir() && !file.search_hit {
        parts.push(size(file.bytes))
    }
    if let Some([y, m, d, h, n]) = answer.and_then(|p| p.modified) {
        parts.push(format!("{y:04}-{m:02}-{d:02} {h:02}:{n:02}"));
    } else if file.mtime > 0 {
        parts.push(file.date(None))
    }
    let facts = answer.map_or("", |a| &a.facts);
    parts.push(if facts.is_empty() {
        file.label().into()
    } else {
        facts.into()
    });
    s.fill(header, x, w, ' ', Style::Menu);
    s.clip(
        header,
        x + 1,
        w.saturating_sub(5),
        &parts.join(" · "),
        Style::Hot,
    );
    if w >= 4 {
        s.string(header, x + w - 4, "[×]", Style::Hot)
    }
    if l.view.height < 4 {
        return;
    }
    let footer = b.y + b.h;
    let arrows = if f.details { "↑↓" } else { "←→" };
    let page = if q.pages > 0 {
        format!("page {} of {}   ", q.page + 1, q.pages)
    } else {
        String::new()
    };
    let paging = if q.pages > 1 { "   PgUp/PgDn Page" } else { "" };
    let keys = format!(
        "{} of {}   {page}Space Close   {arrows} Previous/Next   Enter Open{paging}",
        f.selected + 1,
        f.entries.len()
    );
    s.fill(footer, x, w, ' ', Style::Menu);
    s.clip(footer, b.x, b.w, &keys, Style::Menu);
    if b.h == 0 {
        return;
    }
    let Some(v) = answer else {
        s.clip(b.y, b.x, b.w, "Loading…", Style::Notice);
        return;
    };
    let mut y = b.y;
    if v.card {
        y = picture_rect(e, v).map_or_else(
            || b.y + b.h.saturating_sub(v.lines.len()) / 2,
            |r| r.y + r.h + 1,
        );
    } else if v.image.is_some() {
        if e.caps.pixels().is_none() {
            s.clip(
                b.y,
                b.x,
                b.w,
                &format!(
                    "{} · {}",
                    file.name,
                    if v.facts.is_empty() {
                        "picture"
                    } else {
                        v.facts.as_str()
                    }
                ),
                Style::Notice,
            )
        }
        return;
    }
    for (i, row) in v
        .lines
        .iter()
        .take((b.y + b.h).saturating_sub(y))
        .enumerate()
    {
        if let Some(runs) = v.runs.get(i) {
            let mut col = 0;
            let mut offset = 0;
            let mut it = row.char_indices().peekable();
            for run in runs {
                if col >= b.w {
                    break;
                }
                let Some(&(start, _)) = it.peek() else { break };
                for _ in offset..run.end {
                    it.next();
                }
                let end = it.peek().map_or(row.len(), |(byte, _)| *byte);
                let part = &row[start..end];
                s.clip(y + i, b.x + col, b.w - col, part, s.theme.syntax(run.token));
                offset = run.end;
                col += width::cells(part)
            }
        } else {
            let offset = if v.card {
                b.w.saturating_sub(width::cells(row)) / 2
            } else {
                0
            };
            s.clip(y + i, b.x + offset, b.w - offset, row, Style::Text)
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Placement {
    pub rect: Rect,
    protocol: Protocol,
    key: Request,
    cw: usize,
    ch: usize,
}
pub(super) fn plan(e: &Editor) -> Option<Placement> {
    let (protocol, cw, ch) = e.caps.pixels()?;
    if e.panel.visible
        || e.loading.is_some()
        || !e.graphical_ui() && (e.menu.as_ref().is_some_and(|m| m.open) || e.has_modal())
    {
        return None;
    }
    Some(Placement {
        rect: picture_rect(e, shown(e)?)?,
        protocol,
        key: Request::current(e)?,
        cw,
        ch,
    })
}
#[derive(Default)]
pub(super) struct Overlay {
    old: Option<Placement>,
    seq: u32,
}
impl Overlay {
    pub fn kitty(&self) -> bool {
        self.old.is_some_and(|p| p.protocol == Protocol::Kitty)
    }
    pub fn clear(&self, next: Option<Placement>) -> bool {
        self.old
            .is_some_and(|p| p.protocol == Protocol::Sixel && Some(p) != next)
    }
    pub fn draw(
        &mut self,
        e: &Editor,
        next: Option<Placement>,
        reset: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if self.old == next && (!reset || next.is_none()) {
            return;
        }
        const END: &str = "\x1b[?2026l";
        out.truncate(out.len() - END.len());
        if self.kitty() {
            let id = FIRST + self.seq;
            let _ = write!(
                out,
                "\x1b_Ga=d,d=i,q=2,i={id},p=300000\x1b\\\x1b_Ga=d,d=I,q=2,i={id}\x1b\\"
            );
        }
        self.old = next;
        if let Some(p) = next
            && let Some(img) = shown(e).and_then(|v| v.image.as_ref())
        {
            out.push_str("\x1b7");
            let r = p.rect;
            if p.protocol == Protocol::Kitty {
                self.seq = (self.seq + 1) % IDS;
                let id = FIRST + self.seq;
                tx.upload(out, id, img);
                let _ = write!(
                    out,
                    "\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={id},p=300000,c={},r={}\x1b\\",
                    r.y + 1,
                    r.x + 1,
                    r.w,
                    r.h
                );
            } else {
                let _ = write!(out, "\x1b[{};{}H", r.y + 1, r.x + 1);
                super::graphics::Placement::tile(img, r, p.cw, p.ch, out)
            }
            out.push_str("\x1b8")
        }
        out.push_str(END)
    }
}
