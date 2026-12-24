//! Floating image tools. Cell geometry drives painting and mouse dispatch.
use super::{Action, Image, Picture, Pixel, Tool, font::Font, paint::Canvas};
mod workshop;
use crate::{dialog::Rect, formats::image::Mode};

#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
pub enum Card {
    #[default]
    Closed,
    Color(bool),
    Text,
    Number,
}
/// Shared by the picker, number keys and colour cycling.
pub const SWATCHES: [Pixel; 8] = [
    [0xe5, 0x39, 0x35, 255],
    [0xfb, 0x8c, 0, 255],
    [0xfd, 0xd8, 0x35, 255],
    [0x43, 0xa0, 0x47, 255],
    [0x1e, 0x88, 0xe5, 255],
    [0x8e, 0x24, 0xaa, 255],
    [0, 0, 0, 255],
    [255; 4],
];

#[derive(Clone, Copy, Debug)]
pub enum Drag {
    Move {
        dx: usize,
        dy: usize,
        old: Option<(usize, usize)>,
    },
    Colour {
        action: Action,
        hue: f32,
        old: Pixel,
    },
}

#[derive(Default, Debug)]
pub struct Panel {
    pub card: Card,
    pub position: Option<(usize, usize)>,
    pub drag: Option<Drag>,
    pub hue: f32,
    pub recent: Vec<Pixel>,
    pub revision: u64,
}
#[derive(Clone, Debug)]
pub struct Control {
    pub rect: Rect,
    pub label: String,
    pub action: Action,
}

pub fn hsv(h: f32, s: f32, v: f32) -> Pixel {
    let channel = |k: f32| {
        let n = (k + h * 6.) % 6.;
        (v * (1. - s * n.min(4. - n).clamp(0., 1.)) * 255.).round() as u8
    };
    [channel(5.), channel(3.), channel(1.), 255]
}
impl Panel {
    pub fn remember(&mut self, color: Pixel) {
        self.recent.retain(|&c| c != color);
        self.recent.insert(0, color);
        self.recent.truncate(7);
    }
}
impl Picture {
    pub(crate) fn slot(&self) -> Pixel {
        if self.panel.card == Card::Color(true) {
            self.secondary
        } else {
            self.style.color
        }
    }
    pub(crate) fn put_colour(&mut self, colour: Pixel, commit: bool) {
        if self.panel.card == Card::Color(true) {
            self.secondary = colour;
        } else {
            self.style.color = colour;
            if let Some(draft) = self.draft.as_mut() {
                draft.style.color = colour;
                self.overlay += 1;
            } else if commit {
                self.change_selected(Action::Swatch(colour));
            }
        }
        if commit {
            self.panel.remember(colour);
        }
        self.panel.revision += 1;
    }
    pub(crate) fn cancel_panel_drag(&mut self) -> bool {
        match self.panel.drag.take() {
            None => return false,
            Some(Drag::Move { old, .. }) => self.panel.position = old,
            Some(Drag::Colour { hue, old, .. }) => {
                self.panel.hue = hue;
                self.put_colour(old, false);
            }
        }
        true
    }
    pub fn controls(&self, r: Rect) -> Vec<Control> {
        use Action::*;
        let mut cells = vec![];
        let dy = if r.h == 22 { 2 } else { 1 };
        let mut add = |x, y, w, h, action, label: &str| {
            if x + w <= r.w && y + h <= r.h {
                cells.push(Control {
                    rect: Rect {
                        x: r.x + x,
                        y: r.y + y,
                        w,
                        h,
                    },
                    label: label.to_owned(),
                    action,
                })
            }
        };
        add(0, 0, 7, 1, Handle, "Tools");
        add(7, 0, 3, 1, Palette, "×");
        let tools = [
            (Tool::Pen, "Pen"),
            (Tool::Marker, "Mark"),
            (Tool::Line, "Line"),
            (Tool::Arrow, "Arrow"),
            (Tool::Rect, "Rect"),
            (Tool::Oval, "Oval"),
            (Tool::Text, "Text"),
            (Tool::Number, "Num"),
            (Tool::Clone, "Clone"),
            (Tool::Heal, "Heal"),
            (Tool::Select, "Move"),
            (Tool::Erase, "Erase"),
            (Tool::Blur, "Blur"),
            (Tool::Pixelate, "Pixel"),
        ];
        for (i, (tool, label)) in tools.into_iter().enumerate() {
            add((i % 2) * 5, 1 + i / 2 * dy, 5, dy, Pick(tool), label)
        }
        let y = 1 + dy * 7;
        add(0, y, 3, 1, Size(-1), "−");
        add(3, y, 4, 1, Caption, &self.brush.to_string());
        add(7, y, 3, 1, Size(1), "+");
        add(0, y + 1, 4, dy, Slot(false), "");
        add(4, y + 1, 3, dy, Slot(true), "");
        add(7, y + 1, 3, dy, Swap, "<>");
        for (i, (a, title)) in [
            (Fill, "Fill"),
            (Pick(Tool::Crop), "Crop"),
            (Undo, "Undo"),
            (Redo, "Redo"),
        ]
        .into_iter()
        .enumerate()
        {
            add((i % 2) * 5, y + 1 + dy * (1 + i / 2), 5, dy, a, title)
        }
        if r.w < 30 {
            return cells;
        }
        let left = 12;
        let width = r.w - left - 1;
        add(
            left,
            0,
            width - 3,
            dy,
            Caption,
            match self.panel.card {
                Card::Text => "Text properties",
                Card::Number => "Number properties",
                Card::Color(true) => "Secondary colour",
                _ => "Primary colour",
            },
        );
        add(r.w - 4, 0, 4, dy, Fold, "×");
        let mut group = |y, h, items: &[(Action, &str)]| {
            let n = items.len();
            for (i, (a, text)) in items.iter().enumerate() {
                add(
                    left + width * i / n,
                    y,
                    width * (i + 1) / n - width * i / n,
                    h,
                    *a,
                    text,
                )
            }
        };
        if self.panel.card == Card::Text {
            let y = 1 + dy;
            group(dy, 1, &[(Caption, "Font family")]);
            group(y, dy, &[(Family(2), "Sans"), (Family(0), "Fine")]);
            group(y + dy, dy, &[(Family(0), "Fine"), (Family(1), "Mono")]);
            group(y + dy * 2, dy, &[(Bold, "Bold"), (Italic, "Italic")]);
            group(
                y + dy * 3,
                dy,
                &[
                    (TextSize(-1), "−"),
                    (Caption, &format!("{}px", self.style.size)),
                    (TextSize(1), "+"),
                ],
            );
            group(
                y + dy * 4,
                dy,
                &[
                    (Align(0), "Left"),
                    (Align(1), "Centre"),
                    (Align(2), "Right"),
                    (Align(3), "Justify"),
                ],
            );
            let y = y + dy * 5 + 1;
            group(y - 1, 1, &[(Caption, "Outline")]);
            group(
                y,
                dy,
                &[
                    (Outline(0), "Off"),
                    (Outline(1), "Auto"),
                    (Outline(2), "Black"),
                    (Outline(3), "White"),
                ],
            );
            group(
                y + dy,
                dy,
                &[
                    (Stroke(-1), "−"),
                    (Caption, &format!("{}%", self.style.stroke)),
                    (Stroke(1), "+"),
                ],
            );
            group(
                y + dy * 2,
                dy,
                &[
                    (Spacing(-1), "−"),
                    (Caption, &format!("Space {}%", self.style.spacing)),
                    (Spacing(1), "+"),
                ],
            );
            group(y + dy * 3, dy, &[(Kern, "Kerning"), (ResetText, "Reset")])
        } else if self.panel.card == Card::Number {
            group(dy, 1, &[(Caption, "Next number")]);
            group(
                1 + dy,
                dy,
                &[
                    (Number(-1), "−"),
                    (NextNumber, &self.number.to_string()),
                    (Number(1), "+"),
                ],
            );
            let y = 2 + dy * 2;
            group(y - 1, 1, &[(Caption, "Digit outline")]);
            group(
                y,
                dy,
                &[
                    (BadgeOutline(0), "Off"),
                    (BadgeOutline(1), "Auto"),
                    (BadgeOutline(2), "Black"),
                    (BadgeOutline(3), "White"),
                ],
            );
            group(
                y + dy,
                dy,
                &[
                    (BadgeStroke(-1), "−"),
                    (Caption, &format!("{}%", self.style.badge_stroke)),
                    (BadgeStroke(1), "+"),
                ],
            );
            group(y + dy * 2, dy, &[(ResetNumber, "Reset")])
        } else {
            group(dy, dy * 3, &[(Shade, "")]);
            group(dy * 4, dy, &[(Hue, "")]);
            let [r, g, b, _] = self.slot();
            group(
                dy * 5,
                dy,
                &[
                    (Color, &format!("#{r:02x}{g:02x}{b:02x}")),
                    (Sample, "Pick"),
                ],
            );
            for (i, title) in ["Shades", "Colours", "Recent"].into_iter().enumerate() {
                let y = dy * 6 + i * (dy + 1);
                group(y, 1, &[(Caption, title)]);
                let v: Vec<_> = (0..if i == 1 { SWATCHES.len() } else { 7 })
                    .map(|k| {
                        let c = match i {
                            0 => hsv(self.panel.hue, 1. - k as f32 / 7., 0.5 + k as f32 / 12.),
                            1 => SWATCHES[k],
                            _ => self.panel.recent.get(k).copied().unwrap_or(SWATCHES[k]),
                        };
                        (Swatch(c), "")
                    })
                    .collect();
                group(y + 1, dy, &v)
            }
        }
        cells
    }
    pub fn palette_image(&self, r: Rect, cw: usize, ch: usize) -> Image {
        use Action::*;
        let (w, h) = (r.w * cw, r.h * ch);
        let mut img = Image {
            width: w,
            height: h,
            mode: Mode::Auto,
            kind: "Tools",
            pixels: vec![[0; 4]; w * h],
            zoom: 0,
            x: 0,
            y: 0,
        };
        let unit = (ch / 8).max(1);
        workshop::cards(&mut img, cw, unit);
        let regular = Font::fine(false);
        let bold = Font::fine(true);
        let size = (ch as f32 * 0.8).round().clamp(8., 64.).min(2. * cw as f32);
        for cell in self.controls(r) {
            let a = cell.action;
            let (x0, y0) = ((cell.rect.x - r.x) * cw, (cell.rect.y - r.y) * ch);
            let (ww, hh) = (cell.rect.w * cw, cell.rect.h * ch);
            let active = match a {
                Pick(t) => t == self.tool,
                Bold => self.style.bold,
                Italic => self.style.italic,
                Kern => self.style.kern,
                Fill => self.style.fill,
                Family(n) => {
                    n == if self.style.mono {
                        1
                    } else if self.style.sans {
                        2
                    } else {
                        0
                    }
                }
                Align(n) => n == self.style.align,
                Outline(n) => n == self.style.outline,
                BadgeOutline(n) => n == self.style.badge_outline,
                Slot(slot) => self.panel.card == Card::Color(slot),
                Swatch(c) => {
                    c == if self.panel.card == Card::Color(true) {
                        self.secondary
                    } else {
                        self.style.color
                    }
                }
                _ => false,
            };
            let rect = Rect {
                x: x0,
                y: y0,
                w: ww,
                h: hh,
            };
            if workshop::button(&mut img, rect, a, active, unit) {
                continue;
            }
            let bg = match a {
                Slot(false) => self.style.color,
                Slot(true) => self.secondary,
                Swatch(c) => c,
                Handle | Caption | Palette | Fold => [14, 24, 42, 255],
                _ if active => [33, 62, 99, 255],
                _ => [25, 34, 54, 255],
            };
            if workshop::control(&mut img, rect, a, active, bg, unit) {
                continue;
            }
            for j in 1..hh.saturating_sub(1) {
                for i in 1..ww.saturating_sub(1) {
                    let x = i as f32 / ww as f32;
                    img.pixels[(y0 + j) * w + x0 + i] = match a {
                        Shade => hsv(self.panel.hue, x, 1. - j as f32 / hh as f32),
                        Hue => hsv(x, 1., 1.),
                        _ => bg,
                    };
                }
            }
            if !cell.label.is_empty() {
                let face = if y0 == 0 || a == Bold || a == Caption && x0 == 3 * cw {
                    &bold
                } else {
                    &regular
                };
                face.centered(
                    &mut Canvas::new(&mut img),
                    rect,
                    &cell.label,
                    size,
                    [236, 242, 255, 255],
                );
            }
        }
        img
    }
}
