//! Folder context menus own a distinct picture. Kitty keeps the tiles
//! underneath in place. Sixel restores them when the popup is dismissed.
use super::{
    Cell, Screen, Style,
    graphics::Placement,
    strips::{self, Role, Strips},
    theme::Theme,
    transport::Transport,
};
use crate::{caps::Protocol, dialog::Rect, editor::Editor};
use std::fmt::Write;

const ID: u32 = 2_500_000_000;
const SLOT: u32 = 200_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Plan {
    rect: Rect,
    protocol: Protocol,
    cw: usize,
    ch: usize,
    theme: Theme,
    highlight: Option<[u8; 3]>,
}
pub(super) fn plan(e: &Editor) -> Option<Plan> {
    let m = e.menu.as_ref().filter(|m| m.open && m.bar.is_none())?;
    if e.doc().folder.is_none()
        || !e.config.folder_font
        || e.explorer.focused
        || e.explorer.modal.is_some()
        || e.terminal.focused
        || e.caps.windowed()
        || e.picker.is_some()
        || e.dialog.is_some()
        || e.loading.is_some()
    {
        return None;
    }
    let (protocol, cw, ch) = e.caps.pixels()?;
    let rect = m.rect(e.rows, e.cols).0;
    if rect.w < 4 || rect.h < 3 || cw * ch * rect.w * rect.h > 1_048_576 || cw > 48 || ch > 80 {
        return None;
    }
    Some(Plan {
        rect,
        protocol,
        cw,
        ch,
        theme: Theme::resolve(e.theme_name(), e.light_background),
        highlight: e.caps.blue,
    })
}
#[derive(Default)]
pub(super) struct Popup {
    old: Option<Plan>,
    cells: Vec<Cell>,
    seq: u32,
}
impl Popup {
    pub fn kitty(&self) -> bool {
        self.old.is_some_and(|p| p.protocol == Protocol::Kitty)
    }
    pub fn clear(&self, next: Option<Plan>) -> bool {
        self.old
            .is_some_and(|old| old.protocol == Protocol::Sixel && Some(old) != next)
    }
    pub fn invalidate(&mut self) {
        self.cells.clear();
    }
    pub fn draw(
        &mut self,
        e: &Editor,
        plan: Option<Plan>,
        surface: &Screen,
        fonts: &mut Strips,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if plan.is_none() && self.old.is_none() {
            return;
        }
        const END: &str = "\x1b[?2026l";
        let mut cells = vec![];
        if let Some(p) = plan {
            let s = super::popup_sheet(e, surface);
            let r = p.rect;
            for y in r.y..r.y + r.h {
                cells.extend_from_slice(&s.cells[y * s.cols + r.x..y * s.cols + r.x + r.w]);
            }
        }
        if self.old == plan && self.cells == cells {
            return;
        }
        out.truncate(out.len() - END.len());
        if self.kitty() {
            let id = ID + self.seq;
            let _ = write!(
                out,
                "\x1b_Ga=d,d=i,q=2,i={id},p={SLOT}\x1b\\\x1b_Ga=d,d=I,q=2,i={id}\x1b\\"
            );
        }
        self.old = plan;
        self.cells = cells;
        if let Some(p) = plan {
            let r = p.rect;
            let mut image = strips::empty(r.w * p.cw, r.h * p.ch);
            let key = strips::Key {
                role: Role::Menu,
                w: p.cw,
                h: p.ch,
                caret: None,
                theme: p.theme,
            };
            let bg = p.theme.rgb(Style::Focus).1;
            for (i, row) in self.cells.chunks_exact(r.w).enumerate() {
                let menu = e.menu.as_ref().unwrap();
                let first = menu.rect(e.rows, e.cols).1;
                let band = fonts.raster(
                    strips::Key {
                        role: Role::dropdown(menu, first + i),
                        ..key
                    },
                    row,
                );
                let at = i * band.pixels.len();
                let dst = &mut image.pixels[at..at + band.pixels.len()];
                dst.copy_from_slice(&band.pixels);
                if let Some([r, g, b]) = p.highlight {
                    for (j, pixel) in dst.iter_mut().enumerate() {
                        if row[j % band.width / p.cw].style == Style::Focus && pixel[..3] == bg {
                            *pixel = [r, g, b, 255];
                        }
                    }
                }
            }
            out.push_str("\x1b7");
            match p.protocol {
                Protocol::Kitty => {
                    self.seq = (self.seq + 1) % 100_000_000;
                    let id = ID + self.seq;
                    tx.upload(out, id, &image);
                    let _ = write!(
                        out,
                        "\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={id},p={SLOT},c={},r={},z=1\x1b\\",
                        r.y + 1,
                        r.x + 1,
                        r.w,
                        r.h
                    );
                }
                Protocol::Sixel => {
                    let _ = write!(out, "\x1b[{};{}H", r.y + 1, r.x + 1);
                    Placement::tile(&image, r, p.cw, p.ch, out);
                }
            }
            out.push_str("\x1b8");
        }
        out.push_str(END)
    }
}
