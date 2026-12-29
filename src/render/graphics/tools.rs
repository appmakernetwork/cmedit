use super::{Editor, Placement, Protocol, Transport};
use crate::dialog::Rect;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::render) struct Tools {
    rect: Rect,
    protocol: Protocol,
    cw: usize,
    ch: usize,
    revision: u64,
    id: u64,
}
impl Tools {
    pub(in crate::render) fn active(e: &Editor, placement: Option<Placement>) -> Option<Self> {
        let p = placement?;
        let rect = e.tools_rect()?;
        let edit = e.doc().picture.as_deref()?;
        Some(Self {
            rect,
            protocol: p.protocol,
            cw: p.cell_w,
            ch: p.cell_h,
            revision: edit.panel.revision,
            id: p.doc,
        })
    }
    pub(in crate::render) fn clear(self, next: Option<Self>) -> bool {
        self.protocol == Protocol::Sixel && next.is_none_or(|n| n.rect != self.rect)
    }
    pub(in crate::render) fn draw(
        self,
        e: &Editor,
        previous: Option<Self>,
        force: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
        let r = self.rect;
        let Some(p) = e.doc().picture.as_ref() else {
            return;
        };
        let same = previous.is_some_and(|old| {
            old.revision == self.revision
                && old.id == self.id
                && old.cw == self.cw
                && old.ch == self.ch
                && old.rect.w == r.w
                && old.rect.h == r.h
        });
        if self.protocol == Protocol::Kitty {
            if !same || force {
                let img = p.palette_image(r, self.cw, self.ch);
                tx.upload(out, 99998, &img);
            }
            let _ = write!(
                out,
                "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i=99998,p=1,c={},r={},z=10\x1b\\\x1b8",
                r.y + 1,
                r.x + 1,
                r.w,
                r.h
            );
        } else {
            let img = p.palette_image(r, self.cw, self.ch);
            let _ = write!(out, "\x1b7\x1b[{};{}H", r.y + 1, r.x + 1);
            Placement::tile(&img, r, self.cw, self.ch, out);
            out.push_str("\x1b8")
        }
    }
}
