//! Folder menus and Git tips share a popup picture. Kitty keeps the tiles
//! underneath in place. Sixel restores them when the popup is dismissed.
use super::{
    Cell, Screen, Style,
    glyphs::Label,
    graphics::Placement,
    strips::{self, Role, Strips},
    theme::Theme,
    transport::Transport,
};
use crate::{
    caps::Protocol,
    dialog::Rect,
    editor::Editor,
    folder::git::{Badge, State},
    formats::image::Image,
    picture::font::Align,
};
use std::fmt::Write;

pub(super) const ID: u32 = 2_500_000_000;
pub(super) const IDS: u32 = 100_000_000;
const SLOT: u32 = 200_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) rect: Rect,
    protocol: Protocol,
    cw: usize,
    ch: usize,
    theme: Theme,
    tip: Option<Badge>,
}
fn menu_fits(w: usize, h: usize) -> bool {
    crate::formats::image::fits_pixels(1_048_576, w, h)
}
pub(super) fn plan(e: &Editor) -> Option<Plan> {
    if e.caps.windowed() {
        return None;
    }
    if let Some(tip) = Plan::tip(e) {
        return Some(tip);
    }
    let m = e.menu.as_ref().filter(|m| m.open && m.bar.is_none())?;
    if e.doc().folder.is_none()
        || !e.config.folder_font
        || e.explorer.focused
        || e.explorer.modal.is_some()
        || e.terminal.focused
        || e.picker.is_some()
        || e.dialog.is_some()
        || e.loading.is_some()
    {
        return None;
    }
    let (protocol, cw, ch) = e.caps.pixels()?;
    let rect = m.rect(e.rows, e.cols).0;
    if rect.w < 4
        || rect.h < 3
        || cw > 48
        || ch > 80
        || !menu_fits(rect.w.checked_mul(cw)?, rect.h.checked_mul(ch)?)
    {
        return None;
    }
    Some(Plan {
        rect,
        protocol,
        cw,
        ch,
        theme: Theme::resolve(e),
        tip: None,
    })
}
impl Plan {
    /// Position outside the hovered tile, including its label. The tip is
    /// purely visual and never changes selection or intercepts a click.
    pub(super) fn tip(e: &Editor) -> Option<Self> {
        let (badge, tile) = e.folder_tip()?;
        let (protocol, cw, ch) = e.caps.pixels()?;
        let l = e.layout();
        let w = l.view.width.min(34);
        let h = 3;
        if w < 24 || !(4..=48).contains(&cw) || !(8..=80).contains(&ch) {
            return None;
        }
        let anchor = if tile.h == 1 {
            tile.x + 3
        } else {
            tile.x + tile.w / 2
        };
        let x = anchor.min(l.left + l.view.width - w);
        let y = if tile.y + tile.h + h <= l.terminal_top {
            tile.y + tile.h
        } else if tile.y >= l.top + h {
            tile.y - h
        } else {
            return None;
        };
        Some(Self {
            rect: Rect { x, y, w, h },
            protocol,
            cw,
            ch,
            theme: Theme::resolve(e),
            tip: Some(badge),
        })
    }

    pub(super) fn tip_image(self, fonts: &mut Strips) -> Image {
        let badge = self.tip.unwrap();
        let (w, h) = (self.rect.w * self.cw, self.rect.h * self.ch);
        let mut img = strips::empty(w, h);
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        let (fg, bg) = self.theme.rgb(Style::Panel);
        let edge = opaque(self.theme.rgb(Style::Gutter).0);
        img.pixels.fill(edge);
        for row in img.pixels.chunks_exact_mut(w).skip(1).take(h - 2) {
            row[1..w - 1].fill(opaque(bg));
        }
        let mut x = self.cw;
        if badge.state != State::Ignored {
            let size = (self.ch * 3 / 2).min(self.cw * 4);
            super::tiles::stamp_at(
                &mut img,
                badge,
                self.theme,
                &mut fonts.icons,
                (x, (h - size) / 2),
                size,
            );
            x += size + self.cw;
        }
        let title = format!("Git · {}", badge.label());
        for (row, text) in [title.as_str(), badge.explanation()]
            .into_iter()
            .enumerate()
        {
            let size = (self.ch as f32 * if row == 0 { 0.84 } else { 0.73 }).round();
            fonts.painter.label(
                &mut img,
                Rect {
                    x,
                    y: self.ch / 2 + row * self.ch,
                    w: w - x - self.cw,
                    h: self.ch,
                },
                text,
                Label {
                    size,
                    align: Align::Left,
                    bold: row == 0,
                    color: opaque(fg),
                },
            );
        }
        img
    }
}
#[derive(Default)]
pub(super) struct Popup {
    old: Option<Plan>,
    cells: Option<Vec<Cell>>,
    seq: u32,
}
impl Popup {
    pub fn kitty(&self) -> bool {
        self.old.is_some_and(|p| p.protocol == Protocol::Kitty)
    }
    pub fn sixel(&self) -> bool {
        self.old.is_some_and(|p| p.protocol == Protocol::Sixel)
    }
    pub fn clear(&self, next: Option<Plan>) -> bool {
        self.sixel() && self.old != next
    }
    pub fn invalidate(&mut self) {
        self.cells = None;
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
        if let Some(p) = plan.filter(|p| p.tip.is_none() || p.protocol == Protocol::Sixel) {
            // Sixel shares the cell plane. If a Git refresh changes a
            // Details row beneath the tip, repaint the tip over that row.
            let menu = p.tip.is_none().then(|| super::popup_sheet(e, surface));
            let s = menu.as_ref().unwrap_or(surface);
            let r = p.rect;
            for y in r.y..r.y + r.h {
                cells.extend_from_slice(&s.cells[y * s.cols + r.x..y * s.cols + r.x + r.w]);
            }
        }
        if self.old == plan && self.cells.as_ref() == Some(&cells) {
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
        if let Some(p) = plan {
            let r = p.rect;
            let image = if p.tip.is_some() {
                p.tip_image(fonts)
            } else {
                p.menu_image(e, fonts, &cells)
            };
            out.push_str("\x1b7");
            match p.protocol {
                Protocol::Kitty => {
                    self.seq = (self.seq + 1) % IDS;
                    let id = ID + self.seq;
                    tx.upload(out, id, &image);
                    // Details rows themselves sit at z=1.
                    let z = if p.tip.is_some() { 2 } else { 1 };
                    let _ = write!(
                        out,
                        "\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i={id},p={SLOT},c={},r={},z={z}\x1b\\",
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
        self.cells = Some(cells);
        out.push_str(END)
    }
}

impl Plan {
    fn menu_image(self, e: &Editor, fonts: &mut Strips, cells: &[Cell]) -> Image {
        let r = self.rect;
        let mut image = strips::empty(r.w * self.cw, r.h * self.ch);
        let key = strips::Key {
            role: Role::Menu,
            w: self.cw,
            h: self.ch,
            caret: None,
            theme: self.theme,
        };
        let menu = e.menu.as_ref().unwrap();
        let first = menu.rect(e.rows, e.cols).1;
        for (i, row) in cells.chunks_exact(r.w).enumerate() {
            let band = fonts.raster(
                strips::Key {
                    role: Role::dropdown(menu, first + i, r.w),
                    ..key
                },
                row,
            );
            let at = i * band.pixels.len();
            let dst = &mut image.pixels[at..at + band.pixels.len()];
            dst.copy_from_slice(&band.pixels);
        }
        if self.protocol == Protocol::Kitty {
            // Sixel has no alpha plane, so it keeps square corners.
            let radius = self
                .cw
                .clamp(3, 10)
                .min(image.width / 2)
                .min(image.height / 2);
            for y in 0..radius {
                for x in 0..radius {
                    let d = (radius as f32 - 0.5 - x as f32).hypot(radius as f32 - 0.5 - y as f32);
                    let alpha = ((radius as f32 + 0.5 - d).clamp(0., 1.) * 255.).round() as u8;
                    for py in [y, image.height - 1 - y] {
                        for px in [x, image.width - 1 - x] {
                            image.pixels[py * image.width + px][3] = alpha;
                        }
                    }
                }
            }
        }
        image
    }
}

#[cfg(test)]
#[path = "../../tests/original/menu_pixels.rs"]
pub(crate) mod original_menu_pixels;
