//! Picture editing is per document. A read-only text buffer stays behind
//! this view, including during save confirmations, undo and cancellation.
use super::{Editor, Effect};
use crate::picture::{CropDrag, Frame, Plan, Product, Work};
pub(super) use crate::picture::{CropHit, crop_hit};
use crate::{
    dialog::Rect,
    picture::palette::{Card, Drag as PaletteDrag, SWATCHES, hsv},
};
use crate::{
    dialog::{Dialog, Field, Kind},
    document::Stamp,
    formats::image::{Encoding, Mode},
    input::{Button, Key, Mouse, Nav},
    picture::{Action, Point, Shape, Tool},
};
use std::{path::PathBuf, sync::Arc};
mod tools;

fn resize_target(
    d: &Dialog,
    original: (usize, usize),
    decoded: (usize, usize),
) -> Result<(usize, usize), &'static str> {
    let n = |i| d.value(i).trim().parse::<usize>().unwrap_or(0);
    let dims = (n(0), n(1));
    crate::picture::resize::validate(original, dims)?;
    if decoded != original
        && (dims.0 > decoded.0.saturating_mul(8) || dims.1 > decoded.1.saturating_mul(8))
    {
        return Err("Cannot upscale decoded pixels more than 8×");
    }
    Ok(dims)
}

pub(super) enum AfterRaster {
    Key(Key),
    Picture(Action),
}

impl Editor {
    pub fn editing_picture(&self) -> bool {
        self.doc().image.is_some() && self.doc().picture.as_ref().is_some_and(|p| p.editing)
    }
    pub(super) fn clear_brush_hover(&mut self) {
        if let Some(p) = self.doc_mut().picture.as_mut() {
            p.hover = None;
        }
    }
    pub(super) fn check_brush_hover(&mut self) {
        let Some(p) = self.doc().picture.as_ref().filter(|p| p.hover.is_some()) else {
            return;
        };
        if !p.tool.hovers()
            || p.cropping
            || p.source_pick
            || p.dragging
            || self.explorer.dragging
            || self.panel.visible
            || self.picture_busy && !matches!(self.raster, Some(Work::Stroke))
            || !self.picture_mouse_active()
        {
            self.clear_brush_hover();
        }
    }

    pub(super) fn picture_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use Action::*;
        let edit = self.editing_picture();
        if edit && *key == Key::Esc && self.doc_mut().picture.as_mut()?.cancel_panel_drag() {
            return Some(vec![]);
        }
        if edit
            && let Some(p) = self.doc_mut().picture.as_mut()
            && let Some(field) = p.text.as_mut()
        {
            if let Key::Nav(n @ (Nav::Up | Nav::Down), _) = key {
                let (line, column) = field.line_col();
                let goal = *p.text_column.get_or_insert(column);
                let dest = if *n == Nav::Up {
                    line.saturating_sub(1)
                } else {
                    (line + 1).min(field.text.split('\n').count() - 1)
                };
                field.set_position(dest, goal);
                p.overlay += 1;
                return Some(vec![]);
            }
            if !matches!(key, Key::Mouse(_) | Key::Focus(_)) {
                p.text_column = None;
            }
            // Clamp the insertion, never the existing suffix of the label.
            let room = 2000usize.saturating_sub(field.text.chars().count());
            let edited = match key {
                Key::Char(c) if c.is_control() || room == 0 => return Some(vec![]),
                Key::ModEnter | Key::Ctrl('j') if room == 0 => return Some(vec![]),
                Key::Ctrl('j') => field.edit(&Key::ModEnter),
                Key::Paste(s) | Key::Truncated(s) => {
                    let chunk: String = s
                        .chars()
                        .filter(|&c| c == '\n' || !c.is_control())
                        .take(room)
                        .collect();
                    field.insert(&chunk);
                    true
                }
                _ => field.edit(key),
            };
            if edited {
                if let Some(s) = p.draft.as_mut() {
                    s.text.clone_from(&field.text)
                }
                p.overlay += 1;
                return Some(vec![]);
            }
            if *key == Key::Enter {
                return Some(self.picture_action(Apply));
            }
        }
        let crop = edit && self.doc().picture.as_ref().is_some_and(|p| p.cropping);
        if crop && let Key::Nav(n @ (Nav::Left | Nav::Right | Nav::Up | Nav::Down), mods) = key {
            let d = self.doc_mut();
            let (img, p) = (d.image.as_ref()?, d.picture.as_mut()?);
            let step = if mods.shift { 10. } else { 1. };
            let (dx, dy) = match n {
                Nav::Left => (-step, 0.),
                Nav::Right => (step, 0.),
                Nav::Up => (0., -step),
                _ => (0., step),
            };
            let f =
                Frame::new(img, p.draft.as_ref()?, p.angle).moved((img.width, img.height), dx, dy);
            p.draft = Some(f.shape(p.style));
            p.overlay += 1;
            return Some(vec![]);
        }
        let action = match key {
            Key::Backspace if crop => ResetCrop,
            Key::CtrlShift('s') => SaveAs,
            Key::Ctrl('s') if edit || self.doc().picture.is_some() => Save,
            Key::Ctrl('c') => Copy,
            Key::Ctrl('z') => Undo,
            Key::Ctrl('y') | Key::CtrlShift('z') => Redo,
            Key::Char('e' | 'E') if !edit => Edit,
            _ if !edit => return None,
            Key::Esc
                if self.doc().picture.as_ref().is_some_and(|p| {
                    p.cropping || p.draft.is_some() || p.selected.is_some() || p.source_pick
                }) =>
            {
                Cancel
            }
            Key::Esc => Done,
            Key::Tab => Palette,
            Key::Char('w' | 'W') => Swap,
            Key::Char('[') => Size(-1),
            Key::Char(']') => Size(1),
            Key::Char('{') => Size(-2),
            Key::Char('}') => Size(2),
            Key::Char('f' | 'F') => Fill,
            Key::Char('#') => Color,
            Key::Char(c @ '1'..='8') => Swatch(SWATCHES[*c as usize - '1' as usize]),
            Key::Char(c @ ('c' | 'C')) => {
                let p = self.doc().picture.as_ref()?;
                let custom = p.panel.recent.iter().find(|c| !SWATCHES.contains(c));
                let n = SWATCHES.len() + usize::from(custom.is_some());
                let i = SWATCHES
                    .iter()
                    .position(|&c| c == p.slot())
                    .unwrap_or(n - 1);
                let next = crate::dialog::cycle_index(i, n, *c == 'c');
                Swatch(*SWATCHES.get(next).or(custom)?)
            }
            Key::Char('j' | 'J') => Duplicate,
            Key::Char('e' | 'E') => Done,
            Key::Char('g' | 'G') => {
                let p = self.doc_mut().picture.as_mut()?;
                p.source_pick = true;
                p.hover = None;
                self.status = "Pick source — click a point or press Esc to cancel".into();
                return Some(vec![]);
            }
            Key::Backspace
                if self
                    .doc()
                    .picture
                    .as_ref()
                    .is_some_and(|p| p.tool.retouch()) =>
            {
                ClearSource
            }
            Key::Char('k' | 'K') => ClearSource,
            Key::Char('u' | 'U') => Undo,
            Key::Char('q' | 'Q') => Done,
            Key::Char(c) => Pick(Tool::key(*c)?),
            Key::Nav(Nav::Delete, _) | Key::Backspace => Delete,
            Key::Ctrl('d') => Duplicate,
            Key::Enter => Apply,
            Key::Mouse(m) => return self.picture_mouse(*m),
            _ => return None,
        };
        Some(self.picture_action(action))
    }

    pub(super) fn picture_action(&mut self, action: Action) -> Vec<Effect> {
        use Action::*;
        if self.doc().image.is_none() {
            return vec![];
        }
        if action == SaveAs || action == Save {
            return self.save_picture(action == SaveAs);
        }
        if let Some(p) = self.doc().picture.as_ref().filter(|p| p.cropping) {
            match action {
                Done | Copy | Turn(_) | Resize if p.crop_pending() => {
                    self.after_raster = Some(AfterRaster::Picture(action));
                    return self.begin_raster(Work::Crop(None));
                }
                Undo => return self.picture_action(Cancel),
                Redo => {
                    self.status = if p.depth().1 == 0 {
                        "Nothing to redo"
                    } else {
                        "Finish the crop first"
                    }
                    .into();
                    return vec![];
                }
                Turn(_) | Resize => {
                    let p = self.doc_mut().picture.as_mut().unwrap();
                    p.cancel();
                    p.tool = p.previous_tool;
                }
                Apply if !p.crop_pending() => {
                    let p = self.doc_mut().picture.as_mut().unwrap();
                    p.cancel();
                    p.tool = p.previous_tool;
                    self.status = "Crop unchanged".into();
                    return vec![];
                }
                Apply | Save | SaveAs | Cancel | ResetCrop | Size(_) | Copy | Done => (),
                _ => {
                    self.status = "Finish the crop first".into();
                    return vec![];
                }
            }
        }
        if action == Copy && self.defer_picture(action) {
            return vec![];
        }
        if action == Copy {
            if let Some(p) = &mut self.doc_mut().picture {
                p.place_text()
            }
            return vec![Effect::PictureOut(None)];
        }
        if self.config.readonly {
            self.status = "Image is read-only".into();
            return vec![];
        }
        if self.image_protocol().is_none() {
            self.status =
                "Editing needs a terminal that shows pictures in pixels and reports its cell size"
                    .into();
            return vec![];
        }
        if action == Edit && self.defer_picture(action) {
            return vec![];
        }
        if !self.editing_picture() && !matches!(action, Edit | Undo | Redo) {
            return vec![];
        }
        let d = self.doc_mut();
        if action == Edit
            && let Some(photo) = &mut d.photo
        {
            Arc::make_mut(d.image.as_mut().unwrap()).fit(0);
            photo.crop = None;
            if photo.den == 1 && !photo.failed {
                d.photo = None;
            }
        }
        let den = d.photo.as_ref().map_or(1, |photo| photo.den);
        let img = Arc::make_mut(d.image.as_mut().unwrap());
        let p = d.picture.get_or_insert_with(Default::default);
        p.panel.revision += 1;
        if matches!(action, Palette | Done | Pick(_) | Fill) {
            p.cancel_panel_drag();
            p.panel.card = Card::Closed;
        }
        if action == Palette {
            p.palette = !p.palette;
            p.generation += 1;
            p.panel.drag = None;
            p.hover = None;
            return vec![];
        }
        self.status = match action {
            Edit => {
                crate::picture::font::Font::request_labels();
                p.editing = true;
                p.generation += 1;
                img.mode = Mode::Auto;
                if d.photo.as_ref().is_some_and(|p| p.failed) {
                    format!("Editing a 1/{den} preview — save to a new file")
                } else {
                    "Edit: drag to draw, right-click for tools".into()
                }
            }
            Done => {
                p.place_text();
                p.cancel();
                p.editing = false;
                p.generation += 1;
                p.selected = None;
                "Image view — E to edit".into()
            }
            ResetCrop if p.cropping => {
                p.reset_crop((img.width, img.height));
                "Crop reset".into()
            }
            Pick(Tool::Crop) => {
                let status = p.pick(Tool::Crop);
                p.reset_crop((img.width, img.height));
                status
            }
            Pick(t) => p.pick(t),
            Undo | Redo => {
                let redo = action == Redo;
                if img.pixels.len() > 1_000_000 {
                    if let Some(op) = p.pending_turn(redo) {
                        return self.begin_raster(Work::History(redo, op));
                    }
                    if p.has_patch(redo) {
                        return self.begin_raster(Work::Patch(redo));
                    }
                }
                let state = p.state;
                let message = p.undo(img, redo);
                if p.state != state {
                    p.swap_animation(&mut d.animation, !redo);
                    p.swap_photo(&mut d.photo, !redo);
                }
                message
            }
            Turn(t) => {
                p.place_text();
                p.cancel();
                return self.begin_raster(Work::Rotate(t));
            }
            Resize => {
                p.hover = None;
                p.place_text();
                let (w, h) = d.photo.as_ref().map_or((img.width, img.height), |p| p.full);
                self.dialog = Some(
                    Dialog::new(
                        Kind::PictureResize,
                        "Resize Image",
                        "",
                        &["Resize", "Cancel"],
                    )
                    .field("Width:", &w.to_string())
                    .field("Height:", &h.to_string())
                    .field("Percent:", "100")
                    .check("Keep proportions", true),
                );
                self.sync_picture_size(0);
                return vec![];
            }
            Cancel => {
                p.cancel();
                p.selected = None;
                if p.tool == Tool::Crop {
                    p.tool = p.previous_tool;
                    "Crop cancelled".into()
                } else {
                    "Cancelled".into()
                }
            }
            Apply if p.cropping => return self.begin_raster(Work::Crop(None)),
            Apply => {
                p.place_text();
                "Drawing placed".into()
            }
            Source => {
                if let Some(q) = p.pointer {
                    p.source = Some(q);
                    p.source_offset = None;
                    p.hover = None;
                    if p.tool == Tool::Heal {
                        "Source set — Heal: from source".into()
                    } else {
                        "Source set".into()
                    }
                } else {
                    p.source_pick = true;
                    "Click a source point".into()
                }
            }
            ClearSource => {
                p.source = None;
                p.source_offset = None;
                "Source cleared — Heal: auto".into()
            }
            Sample => {
                if let Some(q) = p.pointer {
                    let mut colour = p.presented_pixel(img, q);
                    colour[3] = 255;
                    p.put_colour(colour, true);
                }
                let [r, g, b, _] = p.slot();
                format!("Picked #{r:02x}{g:02x}{b:02x}")
            }
            Swatch(c) => {
                p.put_colour(c, true);
                let [r, g, b, _] = c;
                format!("Colour #{r:02x}{g:02x}{b:02x}")
            }
            Number(n) => {
                p.number = (i64::from(p.number) + i64::from(n)).clamp(1, 99_999) as u32;
                format!("Next number {}", p.number)
            }
            NextNumber => {
                self.dialog = Some(
                    Dialog::new(Kind::PictureNumber, "Next Number", "", &["Apply", "Cancel"])
                        .field("Number:", &p.number.to_string()),
                );
                return vec![];
            }
            Color => {
                let [r, g, b, _] = p.slot();
                self.dialog = Some(
                    Dialog::new(
                        Kind::PictureColor,
                        "Drawing Colour",
                        "",
                        &["Apply", "Cancel"],
                    )
                    .field("Hex:", &format!("#{r:02x}{g:02x}{b:02x}")),
                );
                return vec![];
            }
            Size(n) if p.cropping => {
                let delta = if n.abs() == 1 {
                    n * 10
                } else if n.abs() == 2 {
                    n / 2
                } else {
                    n
                };
                p.angle = (p.angle + delta as i16).clamp(-450, 450);
                p.overlay += 1;
                format!("Crop — Rotate {}", angle_label(p.angle))
            }
            Save | Copy | SaveAs => unreachable!(),
            _ => {
                match action {
                    TextSize(n) | Size(n) => {
                        const SIZES: &[usize] = &[
                            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16, 18, 20, 25, 30, 35, 40, 45,
                            50, 60, 70, 80, 90, 100, 125, 150, 175, 200, 225, 250,
                        ];
                        let old = p.style.width as usize;
                        p.brush = if n > 0 {
                            SIZES.iter().copied().find(|&n| n > old)
                        } else {
                            SIZES.iter().copied().rev().find(|&n| n < old)
                        }
                        .unwrap_or(old);
                        p.style.width = p.brush as f32;
                        p.style.size = p.style.width * 6.;
                    }
                    Swap => std::mem::swap(&mut p.style.color, &mut p.secondary),
                    Fill => p.style.fill = !p.style.fill,
                    Bold => p.style.bold = !p.style.bold,
                    Italic => p.style.italic = !p.style.italic,
                    Mono => {
                        p.style.mono = !p.style.mono;
                        p.style.sans = false
                    }
                    Family(f) => {
                        p.style.mono = f == 1;
                        p.style.sans = f == 2
                    }
                    Align(n) => p.style.align = n.min(3),
                    Outline(n) => p.style.outline = n,
                    Spacing(n) => p.style.spacing = (p.style.spacing + 2 * n as i16).clamp(-16, 50),
                    Stroke(n) => {
                        p.style.stroke =
                            (i16::from(p.style.stroke) + 2 * i16::from(n)).clamp(2, 30) as i8
                    }
                    ResetText => {
                        p.style = crate::picture::Style {
                            color: p.style.color,
                            width: p.style.width,
                            size: p.style.width * 6.,
                            badge_outline: p.style.badge_outline,
                            badge_stroke: p.style.badge_stroke,
                            ..crate::picture::Style::preferences()
                        }
                    }
                    BadgeOutline(n) => p.style.badge_outline = n.min(3),
                    BadgeStroke(n) => {
                        p.style.badge_stroke =
                            (i16::from(p.style.badge_stroke) + 2 * i16::from(n)).clamp(2, 30) as i8
                    }
                    ResetNumber => {
                        let defaults = crate::picture::Style::default();
                        p.style.badge_outline = defaults.badge_outline;
                        p.style.badge_stroke = defaults.badge_stroke;
                        p.number = 1 + p
                            .layers
                            .iter()
                            .filter(|s| s.tool == Tool::Number)
                            .filter_map(|s| s.text.parse::<u32>().ok())
                            .max()
                            .unwrap_or(0)
                    }
                    Kern => p.style.kern = !p.style.kern,
                    _ => {}
                }
                if let Some(s) = &mut p.draft {
                    s.style = p.style.decoded(den);
                    p.overlay += 1
                } else {
                    p.change_selected(action)
                }
                if matches!(action, Size(_)) {
                    let size = if matches!(p.tool, Tool::Text | Tool::Number) {
                        p.style.size as usize
                    } else {
                        p.brush
                    };
                    format!("Size {size} px")
                } else {
                    format!(
                        "{}   {}   Size {} px",
                        p.tool.name(),
                        p.style.hex(),
                        p.brush
                    )
                }
            }
        };
        vec![]
    }

    /// Map a physical pixel (or the centre of the reported cell) to image space.
    /// A drag owns its release, even if the pointer is outside the picture.
    fn image_point(&self, m: Mouse, dragging: bool, clamp: bool) -> Option<Point> {
        let (_, cw, ch) = self.image_protocol()?;
        let l = self.layout();
        let img = self.doc().image.as_ref()?;
        let g = img.pixel_geometry(l.view.width, l.view.height, cw, ch);
        let (x, y) = self.raw_pixel.unwrap_or_else(|| {
            (
                m.x.saturating_mul(cw).saturating_add(cw / 2),
                m.y.saturating_mul(ch).saturating_add(ch / 2),
            )
        });
        let axis = |v: usize,
                    cell: usize,
                    start: usize,
                    view: usize,
                    full: usize,
                    pan: usize,
                    n: usize| {
            let origin = (start + view.saturating_sub(full) / 2) * cell;
            if !dragging && !(origin..origin + view.min(full) * cell).contains(&v) {
                return None;
            }
            // Cell reports already include half the cell (rounded down).
            let centre = if self.raw_pixel.is_some() || cell % 2 == 1 {
                0.5
            } else {
                0.
            };
            let pos = v as f64 + centre - origin as f64 + (pan * cell) as f64;
            let v = pos * n as f64 / (full * cell) as f64;
            Some(if clamp {
                v.clamp(0., n as f64 - 0.001) as f32
            } else {
                v as f32
            })
        };
        Some(Point::new(
            axis(x, cw, l.left, l.view.width, g.width, g.left, img.width)?,
            axis(y, ch, l.top, l.view.height, g.height, g.top, img.height)?,
        ))
    }
    pub(super) fn picture_mouse(&mut self, m: Mouse) -> Option<Vec<Effect>> {
        let l = self.layout();
        let (dragging, tool) = self.doc().picture.as_ref().map(|p| (p.dragging, p.tool))?;
        if !dragging && (m.button == Button::Middle || self.doc().image_drag.is_some()) {
            let (_, cw, ch) = self.image_protocol()?;
            let d = self.doc_mut();
            if !m.pressed || m.button != Button::Middle {
                d.image_drag = None;
            } else {
                let im = Arc::make_mut(d.image.as_mut()?);
                let g = im.pixel_geometry(l.view.width, l.view.height, cw, ch);
                let now = crate::vector::Point::new(m.x as f32, m.y as f32);
                if !m.drag {
                    d.image_drag =
                        Some((now, crate::vector::Point::new(g.left as f32, g.top as f32)));
                } else if let Some((start, pan)) = d.image_drag {
                    im.x = ((pan.x + start.x - now.x) as usize)
                        .min(g.width.saturating_sub(l.view.width));
                    im.y = ((pan.y + start.y - now.y) as usize)
                        .min(g.height.saturating_sub(l.view.height));
                }
            }
            return Some(vec![]);
        }
        // A fresh press after a lost release first finishes the old
        // gesture at its last sample. The new press may target chrome.
        if dragging
            && tool != Tool::Crop
            && m.button == Button::Left
            && m.pressed
            && !m.drag
            && let Some(last) = self.doc().picture.as_ref()?.pointer
        {
            let release = Mouse {
                pressed: false,
                ..m
            };
            let mut fx = self.canvas_pointer(release, last, true, tool)?;
            if m.y == 0 && !self.picture_busy {
                fx.extend(self.mouse(m));
            } else if let Some(q) = self.image_point(m, false, true) {
                fx.extend(self.canvas_pointer(m, q, false, tool).unwrap_or_default());
            }
            return Some(fx);
        }
        if !dragging && let Some(effects) = self.palette_mouse(m) {
            return Some(effects);
        }
        if !dragging && m.button == Button::None && tool != Tool::Crop {
            if tool.hovers() && !self.doc().picture.as_ref()?.source_pick {
                let hover = self.image_point(m, false, true);
                self.doc_mut().picture.as_mut()?.hover = hover;
            }
            return Some(vec![]);
        }
        if !dragging {
            if m.y == 0 || m.x < l.left || m.y >= l.terminal_top {
                return None;
            }
            if m.y < l.top {
                if !m.mods.ctrl && matches!(m.button, Button::WheelUp | Button::WheelDown) {
                    return Some(self.picture_action(Action::Size(
                        if m.button == Button::WheelUp { 1 } else { -1 },
                    )));
                }
                if m.pressed
                    && !m.drag
                    && m.button == Button::Left
                    && let Some(a) = self.picture_bar_hit(m.x)
                {
                    if a == Action::Color {
                        let p = self.doc().picture.as_ref()?;
                        if let Some(&custom) = p.panel.recent.iter().find(|c| !SWATCHES.contains(c))
                            && custom != p.slot()
                        {
                            return Some(self.picture_action(Action::Swatch(custom)));
                        }
                    }
                    return Some(self.picture_action(a));
                }
                return Some(vec![]);
            }
        }
        if !dragging && tool == Tool::Crop && m.button == Button::Right && m.pressed {
            self.picture_popup(m.x, m.y, false);
            return Some(vec![]);
        }
        if tool == Tool::Crop && self.crop_pointer(m) {
            return Some(vec![]);
        }
        let Some(q) = self.image_point(m, dragging, true) else {
            if !m.pressed && dragging {
                self.doc_mut().picture.as_mut()?.cancel()
            }
            return Some(vec![]);
        };
        // A brush stroke and a sample click consume the previous hover.
        // Restore the ring only on terminals that actually send motion.
        let restore = self.motion_seen
            && tool.has_brush()
            && m.button == Button::Left
            && (dragging && !m.pressed
                || !dragging
                    && m.pressed
                    && !m.drag
                    && (m.mods.alt || self.doc().picture.as_ref()?.source_pick));
        let effects = self.canvas_pointer(m, q, dragging, tool);
        if restore {
            let hover = self.image_point(m, false, true);
            self.doc_mut().picture.as_mut()?.hover = hover;
        }
        effects
    }
    // The picture tool sees coordinates in source pixels. Only the
    // caller deals with mouse protocols, viewport clipping and panning.
    pub(super) fn canvas_pointer(
        &mut self,
        m: Mouse,
        q: Point,
        dragging: bool,
        tool: Tool,
    ) -> Option<Vec<Effect>> {
        if !dragging
            && matches!(m.button, Button::WheelUp | Button::WheelDown)
            && (m.mods.ctrl || tool == Tool::Crop)
        {
            if tool == Tool::Crop && m.mods.alt {
                return Some(
                    self.picture_action(Action::Size(if m.button == Button::WheelUp {
                        1
                    } else {
                        -1
                    })),
                );
            }
            self.picture_zoom(m, q);
            return Some(vec![]);
        }
        let motion_seen = self.motion_seen;
        // Keep thresholds in screen pixels for the entire gesture.
        let scale = if !dragging && m.pressed && m.button == Button::Left {
            self.image_protocol()
                .map(|(_, cw, ch)| {
                    let view = self.layout().view;
                    let img = self.doc().image.as_ref().unwrap();
                    let g = img.pixel_geometry(view.width, view.height, cw, ch);
                    (g.width * cw) as f32 / img.width.max(1) as f32
                })
                .unwrap_or(1.)
        } else {
            1.
        };
        if tool.retouch() && self.doc().photo.as_ref().is_some_and(|p| p.annotating) {
            self.status = "Picture detail is still being read — wait before retouching".into();
            return Some(vec![]);
        }
        let doc = self.doc_mut();
        let img = doc.image.as_ref()?;
        let dims = (img.width, img.height);
        let den = doc.photo.as_ref().map_or(1, |photo| photo.den.max(1));
        let p = doc.picture.as_mut()?;
        p.pointer = Some(q);
        let tip = p.brush_tip();
        if !dragging {
            if matches!(m.button, Button::WheelUp | Button::WheelDown) {
                if matches!(
                    tool,
                    Tool::Pen
                        | Tool::Marker
                        | Tool::Line
                        | Tool::Arrow
                        | Tool::Rect
                        | Tool::Oval
                        | Tool::Number
                ) || tool.retouch()
                {
                    if tool.hovers() && motion_seen {
                        p.hover = Some(q);
                    }
                    return Some(self.picture_action(Action::Size(
                        if m.button == Button::WheelUp { 1 } else { -1 },
                    )));
                }
                return None;
            }
            if !m.pressed || m.drag {
                return Some(vec![]);
            }
            if m.button == Button::Right {
                self.picture_popup(m.x, m.y, true);
                return Some(vec![]);
            }
            if m.button != Button::Left {
                return Some(vec![]);
            }
            if m.mods.alt || p.source_pick {
                p.source_pick = false;
                let action = if !matches!(p.panel.card, Card::Color(_))
                    && matches!(tool, Tool::Clone | Tool::Heal)
                {
                    Action::Source
                } else {
                    Action::Sample
                };
                return Some(self.picture_action(action));
            }
            p.hover = None;
            if m.mods.ctrl
                && let (Some(field), Some(draft)) = (&mut p.text, &p.draft)
            {
                if draft.hit(q) {
                    let line = ((q.y - draft.a().y) / (draft.style.size * 1.18)).floor() as usize;
                    let line = line.min(field.text.split('\n').count() - 1);
                    field.set_position(line, 0);
                    let (start, mut end) = (
                        field.cursor,
                        field.cursor
                            + field
                                .text
                                .split('\n')
                                .nth(line)
                                .unwrap_or_default()
                                .chars()
                                .count(),
                    );
                    let mut lo = start;
                    while lo < end {
                        let mid = (lo + end) / 2;
                        if q.x < (draft.caret(mid).x + draft.caret(mid + 1).x) * 0.5 {
                            end = mid;
                        } else {
                            lo = mid + 1;
                        }
                    }
                    field.cursor = lo;
                    p.text_column = None;
                    p.overlay += 1;
                }
                return Some(vec![]);
            }
            if matches!(tool, Tool::Text | Tool::Number)
                && let Err(reason) = crate::picture::font::Font::ready(p.style)
            {
                self.status = reason.into();
                return Some(vec![]);
            }
            p.place_text();
            p.stroke_den = den;
            let hit = p.hit(q);
            if let Some(i) = hit
                && (m.mods.ctrl || m.clicks > 1)
                && p.layers[i].tool == Tool::Text
            {
                let s = (*p.layers[i]).clone();
                p.style = s.style;
                p.style.width *= den as f32;
                p.style.size *= den as f32;
                p.brush = (p.style.width.round() as usize).clamp(1, 250);
                p.replacing = Some(i);
                p.generation += 1;
                let mut field = Field::new("", &s.text);
                field.pristine = false;
                p.text = Some(field);
                p.draft = Some(s);
                p.overlay += 1;
                p.tool = Tool::Text;
                self.status = "Edit text — Enter to place".into();
                return Some(vec![]);
            }
            let mut s = Shape::new(tool, p.style.decoded(den), q);
            match tool {
                Tool::Number => {
                    s.text = p.number.to_string();
                    p.place(s);
                    return Some(vec![]);
                }
                Tool::Text => {
                    p.text = Some(Field::new("", ""));
                    p.draft = Some(s);
                    p.overlay += 1;
                    self.status = "Type the message — Enter to place".into();
                    return Some(vec![]);
                }
                Tool::Erase => {
                    if let Some(i) = hit {
                        p.delete(i);
                        self.status = "Drawing erased — Ctrl+Z undoes".into()
                    }
                    return Some(vec![]);
                }
                Tool::Select => {
                    p.selected = hit;
                    let Some(i) = hit else {
                        self.status = "Select a drawing".into();
                        return Some(vec![]);
                    };
                    p.moving = Some(q);
                    p.replacing = hit;
                    p.generation += 1;
                    s = (*p.layers[i]).clone();
                    p.style = s.style;
                }
                Tool::Clone if p.source.is_none() => {
                    self.status = "Clone needs a source — Alt+click to set it".into();
                    return Some(vec![]);
                }
                _ => {}
            }
            p.stroke_id = p.stroke_id.wrapping_add(1);
            p.stroke_bounds = matches!(tool, Tool::Clone | Tool::Heal).then_some((q, q));
            p.draft = Some(s);
            p.drag_scale = scale;
            p.dragging = true;
            p.overlay += 1;
            return Some(vec![]);
        }
        if let Some(s) = p.draft.as_mut() {
            if let Some(last) = p.moving.as_mut() {
                s.translate(q.x - last.x, q.y - last.y);
                *last = q
            } else if let Some((a, b)) = p.stroke_bounds {
                // Check exactly the same clipped domain the worker allocates.
                // A refused move leaves the last valid prefix ready to apply.
                let bounds = (
                    Point::new(a.x.min(q.x), a.y.min(q.y)),
                    Point::new(b.x.max(q.x), b.y.max(q.y)),
                );
                match crate::picture::retouch::area(tool, tip, dims, bounds) {
                    Ok(_) => {
                        s.extend(q);
                        p.stroke_bounds = Some(bounds);
                    }
                    Err(err) if m.pressed => {
                        self.status = err.into();
                        return Some(vec![]);
                    }
                    Err(_) => {}
                }
            } else {
                s.drag_to(q, m.mods.shift || m.mods.ctrl, p.drag_scale)
            }
            p.overlay += 1
        }
        if m.pressed {
            return Some(vec![]);
        }
        p.dragging = false;
        p.stroke_bounds = None;
        if p.cropping {
            return Some(vec![]);
        }
        let s = p.draft.take()?;
        if p.replacing.is_none() && !s.visible_drag(p.drag_scale) {
            p.cancel();
            return Some(vec![]);
        }
        if tool.retouch() {
            if matches!(tool, Tool::Blur | Tool::Pixelate)
                && ((s.a().x - s.b().x).abs() < 1. || (s.a().y - s.b().y).abs() < 1.)
            {
                self.status = "Drag a rectangle to filter".into();
                return Some(vec![]);
            }
            if let Err(err) = p.queue_stroke(s) {
                self.status = err.into();
                return Some(vec![]);
            }
            p.overlay += 1;
            let waiting = p.strokes.len();
            if self.picture_busy {
                self.status = format!("{} ({waiting} queued)", tool.name());
                return Some(vec![]);
            }
            return Some(self.begin_raster(Work::Stroke));
        } else if p.replacing.is_some_and(|i| p.layers[i].points == s.points) {
            p.cancel();
            self.status = "Drag to move, Del to remove".into()
        } else {
            p.place(s);
            self.status = format!("{} — Ctrl+Z undoes", tool.name())
        }
        Some(vec![])
    }
    pub(super) fn save_picture(&mut self, as_copy: bool) -> Vec<Effect> {
        if self.defer_picture(if as_copy {
            Action::SaveAs
        } else {
            Action::Save
        }) {
            return vec![];
        }
        let readonly = self.config.readonly;
        let d = self.doc_mut();
        let reduced = d.reduced_source();
        let Some(img) = d.image.as_ref() else {
            return vec![];
        };
        let p = d.picture.get_or_insert_with(Default::default);
        p.place_text();
        if p.crop_pending() {
            return self.begin_raster(Work::Crop(Some(as_copy)));
        }
        let path = d
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from("picture.png"));
        let enc = Encoding::for_name(&path);
        if as_copy
            || enc.is_none()
            || readonly
            || d.path.is_none()
            || reduced
            || d.image_warning.is_some()
        {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let suffix = if p.modified() { "edited" } else { "copy" };
            let ext = if enc == Some(Encoding::Jpeg) {
                "jpg"
            } else {
                "png"
            };
            let seed = path.with_file_name(format!("{stem}-{suffix}.{ext}"));
            let mut dlg = Dialog::new(
                Kind::PictureSaveAs,
                "Save Picture As",
                if d.image_warning.is_some() {
                    "Recovered image. Save a copy to preserve the source."
                } else if reduced {
                    "Only preview pixels are available. Save as a different .png or .jpg."
                } else {
                    "Choose .png or .jpg"
                },
                &["Save", "Cancel"],
            )
            .field("Path:", &seed.to_string_lossy());
            dlg.fields[0].pristine = false;
            if !as_copy && enc.is_none() {
                self.status = format!("{} cannot be saved directly — choose PNG or JPEG", img.kind);
            }
            self.dialog = Some(dlg);
            return vec![];
        }
        if !p.modified() {
            self.status = if p.written {
                "No unsaved changes"
            } else {
                "Nothing to save"
            }
            .into();
            return self.resume();
        }
        let stamp = d.stamp;
        if p.written {
            return vec![Effect::PictureOut(Some((path, stamp)))];
        }
        self.confirm_picture(path, stamp, true);
        vec![]
    }
    pub(crate) fn confirm_picture(&mut self, path: PathBuf, stamp: Option<Stamp>, source: bool) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let note = if source {
            "The original cannot be restored."
        } else {
            "already exists. Replace it?"
        };
        let quality = if Encoding::for_name(&path) == Some(Encoding::Jpeg) {
            " JPEG loses a little quality."
        } else {
            ""
        };
        let msg = format!("{name} {note}{quality}");
        let mut d = Dialog::new(
            Kind::PictureReplace(path, stamp),
            "Replace Picture",
            &msg,
            &["Replace", "Cancel"],
        );
        d.focus = 1;
        self.dialog = Some(d)
    }
    pub(crate) fn picture_saved(
        &mut self,
        path: PathBuf,
        stamp: Stamp,
        kind: &'static str,
    ) -> Vec<Effect> {
        self.remember_file(&path);
        let d = self.doc_mut();
        d.path = Some(path);
        d.stamp = Some(stamp);
        d.disk_changed = false;
        d.image_warning = None;
        d.picture.get_or_insert_with(Default::default).saved();
        if let Some(img) = d.image.as_mut() {
            Arc::make_mut(img).kind = kind
        }
        let scale = d.photo.as_mut().map_or_else(String::new, |p| {
            p.pending = None;
            p.failed = false;
            p.annotating = false;
            if p.den > 1 {
                format!(" at 1/{} scale", p.den)
            } else {
                String::new()
            }
        });
        self.status = format!("Saved {}{scale} ({kind}, {} bytes)", d.name(), stamp.len);
        self.resume()
    }
    pub(super) fn sync_picture_size(&mut self, changed: usize) {
        use crate::picture::resize;
        let doc = &self.docs[self.active];
        let Some(img) = doc.image.as_ref() else {
            return;
        };
        let original = doc
            .photo
            .as_ref()
            .map_or((img.width, img.height), |p| p.full);
        let Some(d) = self
            .dialog
            .as_mut()
            .filter(|d| d.kind == Kind::PictureResize)
        else {
            return;
        };
        let number = |i| d.value(i).trim().parse::<isize>().ok().filter(|&v| v > 0);
        let put = |d: &mut Dialog, i: usize, value: usize| {
            d.fields[i] = Field::new(&d.fields[i].label, &value.to_string());
        };
        if changed == 2 {
            if let Ok(pct) = d.value(2).trim().parse::<f64>()
                && pct.is_finite()
                && pct > 0.
            {
                let (w, h) = resize::percent(original, pct);
                put(d, 0, w);
                put(d, 1, h);
            }
        } else if let Some(n) = number(changed) {
            let pct =
                |a: isize, b: usize| ((a as f64 * 100. / b.max(1) as f64).round() as usize).max(1);
            if d.checks[0].1 {
                let (w, h) = resize::fit_aspect(original, changed == 0, n);
                put(d, 1 - changed, if changed == 0 { h } else { w });
                put(
                    d,
                    2,
                    pct(n, if changed == 0 { original.0 } else { original.1 }),
                );
            } else {
                let ratio = number(0).zip(number(1)).and_then(|(w, h)| {
                    let pct_w = pct(w, original.0);
                    (pct_w == pct(h, original.1)).then_some(pct_w)
                });
                if let Some(n) = ratio {
                    put(d, 2, n)
                } else {
                    d.fields[2] = Field::new("Percent:", "");
                }
            }
        }
        d.note = match resize_target(d, original, (img.width, img.height)) {
            Ok((w, h)) => format!("{w}×{h} pixels"),
            Err(reason) => reason.into(),
        };
    }
    pub(super) fn submit_picture(&mut self, d: Dialog) -> Vec<Effect> {
        if self.doc().image.is_none() {
            return vec![];
        }
        match d.kind {
            Kind::PictureSaveAs => {
                let mut path = PathBuf::from(d.value(0));
                if path.extension().is_none()
                    && path.file_name().is_some()
                    && !d.value(0).ends_with(std::path::is_separator)
                {
                    path.set_extension("png");
                }
                if Encoding::for_name(&path).is_none() {
                    self.status = "Choose PNG or JPEG".into();
                    self.dialog = Some(Dialog {
                        note: "Use .png, .jpg or .jpeg".into(),
                        ..d
                    });
                } else {
                    return vec![Effect::PictureOut(Some((path, None)))];
                }
            }
            Kind::PictureResize => {
                let doc = self.doc();
                let img = doc.image.as_ref().unwrap();
                let decoded = (img.width, img.height);
                let original = doc.photo.as_ref().map_or(decoded, |p| p.full);
                match resize_target(&d, original, decoded) {
                    Ok((w, h)) => return self.begin_raster(Work::Resize(w, h)),
                    Err(reason) => {
                        self.status = reason.into();
                        self.dialog = Some(Dialog {
                            note: reason.into(),
                            ..d
                        });
                    }
                }
            }
            Kind::PictureNumber => match d.value(0).trim().parse::<u32>() {
                Ok(n @ 1..=99_999) => {
                    let p = self.doc_mut().picture.as_mut().unwrap();
                    p.number = n;
                    p.panel.revision += 1;
                    self.status = format!("Next number {n}");
                }
                _ => {
                    self.dialog = Some(Dialog {
                        note: "Enter a whole number from 1 to 99999".into(),
                        ..d
                    });
                }
            },
            Kind::PictureColor => {
                let text = d.value(0).trim();
                let hex = text.strip_prefix('#').unwrap_or(text);
                if matches!(hex.len(), 3 | 6)
                    && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    && let Ok(rgb) = u32::from_str_radix(hex, 16)
                {
                    let p = self.doc_mut().picture.as_mut().unwrap();
                    let channel = |n| {
                        if hex.len() == 3 {
                            ((rgb >> (4 * n)) as u8 & 15) * 17
                        } else {
                            (rgb >> (8 * n)) as u8
                        }
                    };
                    let (r, g, b) = (channel(2), channel(1), channel(0));
                    p.put_colour([r, g, b, 255], true);
                    self.status = format!("#{r:02x}{g:02x}{b:02x}");
                } else {
                    self.status = "Invalid colour — type three or six hex digits".into();
                    self.dialog = Some(Dialog {
                        note: "Enter three or six hex digits".into(),
                        ..d
                    });
                }
            }
            _ => {}
        }
        vec![]
    }
}

impl Editor {
    fn begin_raster(&mut self, work: Work) -> Vec<Effect> {
        if self.doc().photo.as_ref().is_some_and(|p| p.annotating) {
            if work == Work::Stroke
                && let Some(edit) = &mut self.doc_mut().picture
            {
                edit.strokes.clear();
                edit.cancel();
            }
            self.error("Picture detail is still being read — please try again".into());
            return vec![];
        }
        self.picture_busy = true;
        self.raster = Some(work);
        let waiting = self
            .doc()
            .picture
            .as_ref()
            .map_or(0, |p| p.strokes.len().saturating_sub(1));
        let name = match work {
            Work::Stroke => "Painting",
            Work::Rotate(_) => "Turning",
            Work::History(true, _) | Work::Patch(true) => "Redoing",
            Work::History(false, _) | Work::Patch(false) => "Undoing",
            Work::Resize(_, _) => "Resizing",
            Work::Crop(_) => "Cropping",
        };
        self.status = if waiting > 0 {
            format!("{name} ({waiting} queued)")
        } else {
            format!("{name}…   Esc cancels")
        };
        vec![Effect::Raster(work)]
    }
    pub(super) fn busy_picture(&mut self, key: Key) -> Vec<Effect> {
        if key == Key::Esc {
            return vec![Effect::CancelPicture];
        }
        if self.raster == Some(Work::Stroke)
            && let Key::Mouse(m) = key
            && m.button == Button::Left
            && !m.mods.alt
            && !m.mods.ctrl
            && (self.doc().picture.as_ref().is_some_and(|p| p.dragging) || m.y >= self.layout().top)
        {
            return self.picture_mouse(m).unwrap_or_default();
        }
        if self.raster.is_some()
            && !matches!(self.after_raster, Some(AfterRaster::Picture(_)))
            && matches!(
                key,
                Key::Ctrl('c' | 's' | 'z' | 'y' | 'w' | 'q') | Key::CtrlShift('s')
            )
        {
            self.after_raster = Some(AfterRaster::Key(key));
        }
        vec![]
    }
    /// The driver runs the plan off the input thread and hands the result
    /// to `raster_done`, or calls `cancel_raster` when there is no plan.
    pub fn raster_plan(&mut self, work: Work) -> Option<Plan> {
        let d = self.doc_mut();
        Some(d.picture.as_mut()?.plan(d.id, d.image.clone()?, work))
    }
    pub fn raster_active(&self) -> bool {
        self.raster.is_some()
    }
    pub fn cancel_raster(&mut self) {
        self.picture_busy = false;
        self.after_raster = None;
        if let Some(work) = self.raster.take()
            && let Some(p) = self.doc_mut().picture.as_mut()
        {
            // A cancelled crop has not published pixels or consumed undo.
            // Leave its rectangle available for adjustment or another try.
            if matches!(work, Work::Crop(_)) && p.cropping {
                return;
            }
            p.painting = None;
            p.strokes.clear();
            p.cancel();
            if p.tool == Tool::Crop {
                p.tool = Tool::Pen
            }
        }
    }
    pub fn raster_done(&mut self, result: Result<Product, &'static str>) -> Vec<Effect> {
        self.picture_busy = false;
        let product = match result {
            Err(err) => {
                self.cancel_raster();
                self.error(err.into());
                return vec![];
            }
            Ok(p) => p,
        };
        let work = product.work;
        if self.raster != Some(work)
            || self.doc().id != product.id
            || self
                .doc()
                .picture
                .as_ref()
                .is_none_or(|p| p.state != product.state)
        {
            self.cancel_raster();
            self.error("Picture changed — operation cancelled".into());
            return vec![];
        }
        self.raster = None;
        let d = self.doc_mut();
        let img = Arc::make_mut(d.image.as_mut().unwrap());
        let p = d.picture.as_mut().unwrap();
        let state = p.state;
        let result = p.land(img, product);
        if p.state != state {
            p.update_photo(&mut d.photo, work, (img.width, img.height));
            p.swap_animation(
                &mut d.animation,
                matches!(work, Work::History(false, _) | Work::Patch(false)),
            );
        }
        if !p.strokes.is_empty() {
            return self.begin_raster(Work::Stroke);
        }
        self.status = result;
        let request = self.after_raster.take();
        if let Work::Crop(Some(as_copy)) = work {
            return self.save_picture(as_copy);
        }
        match request {
            Some(AfterRaster::Picture(action)) => self.picture_action(action),
            Some(AfterRaster::Key(key)) => self.update(key),
            None => vec![],
        }
    }
}

pub(super) fn swept_angle(center: Point, origin: Point, q: Point, old: i16, whole: bool) -> i16 {
    let direction = |pt: Point| (pt.y - center.y).atan2(pt.x - center.x);
    let sweep = direction(q) - direction(origin);
    let value = old as f32 + sweep.sin().atan2(sweep.cos()).to_degrees() * 10.;
    let increment = if whole { 10. } else { 1. };
    ((value / increment + 0.5).floor() * increment).clamp(-450., 450.) as i16
}

impl Editor {
    fn crop_pointer(&mut self, m: Mouse) -> bool {
        let Some(q) = self.image_point(m, true, false) else {
            return false;
        };
        let Some((_, cw, ch)) = self.image_protocol() else {
            return false;
        };
        let view = self.layout().view;
        let Some(img) = self.doc().image.as_ref() else {
            return false;
        };
        let g = img.pixel_geometry(view.width, view.height, cw, ch);
        let scale = Point::new(
            (g.width * cw) as f32 / img.width as f32,
            (g.height * ch) as f32 / img.height as f32,
        );
        self.crop_at(m, q, scale, (0.6 * cw.max(ch) as f32).max(10.))
    }
    pub(super) fn crop_at(&mut self, m: Mouse, q: Point, scale: Point, tolerance: f32) -> bool {
        if matches!(m.button, Button::WheelUp | Button::WheelDown) {
            return false;
        }
        let view = self.layout().view;
        let Some((_, cw, ch)) = self.image_protocol() else {
            return false;
        };
        let d = self.doc_mut();
        let (Some(img), Some(p)) = (&d.image, &mut d.picture) else {
            return false;
        };
        let Some(s) = p.draft.as_mut() else {
            return false;
        };
        let dims = (img.width, img.height);
        let frame = Frame::new(img, s, p.angle);
        let zoom = scale.x.min(scale.y).max(1e-6);
        if let Some((origin, old)) = p.rotating {
            let center = frame.center();
            let clear = |pt: Point| center.distance(pt) * zoom >= 12.;
            if clear(q) {
                if clear(origin) {
                    p.angle = swept_angle(center, origin, q, old, m.mods.ctrl || m.mods.shift);
                } else {
                    p.rotating = Some((q, old));
                }
            }
            p.overlay += 1;
            if !m.pressed {
                p.dragging = false;
                p.rotating = None;
                p.pointer_shape = "grab";
            }
            self.status = format!(
                "Crop — Rotate {}   Ctrl or Shift for whole degrees",
                angle_label(p.angle)
            );
            return true;
        }
        if let Some(drag) = p.crop_drag {
            *s = drag.at(dims, p.angle, q, !m.pressed).shape(p.style);
            p.overlay += 1;
            if !m.pressed {
                p.dragging = false;
                p.crop_drag = None;
            }
            return true;
        }
        let g = img.pixel_geometry(view.width, view.height, cw, ch);
        let within = |pt: Point, margin: f32| {
            let x = pt.x * g.width as f32 / img.width as f32;
            let y = pt.y * g.height as f32 / img.height as f32;
            let dx = margin * g.width as f32 / (scale.x * img.width as f32);
            let dy = margin * g.height as f32 / (scale.y * img.height as f32);
            x >= g.left as f32 - dx
                && x <= (g.left + view.width.min(g.width)) as f32 + dx
                && y >= g.top as f32 - dy
                && y <= (g.top + view.height.min(g.height)) as f32 + dy
        };
        let local = frame.local(q);
        let whole = s.bounds()
            == (
                Point::default(),
                Point::new(img.width as f32, img.height as f32),
            );
        let mut hit = match crop_hit(frame, q, scale, tolerance, tolerance * 3.5) {
            side @ CropHit::Resize(..) if within(q, tolerance) => side,
            CropHit::Turn
                if within(frame.corner(local.x.signum(), local.y.signum()), tolerance) =>
            {
                CropHit::Turn
            }
            CropHit::Move if !whole && within(q, 0.) => CropHit::Move,
            _ if within(q, 0.) => CropHit::Draw,
            _ => {
                p.pointer_shape = "crosshair";
                return true;
            }
        };
        if m.mods.alt {
            hit = CropHit::Turn;
        }
        p.pointer_shape = match hit {
            CropHit::Turn => "grab",
            CropHit::Move => "move",
            CropHit::Resize(0, _) => "ns-resize",
            CropHit::Resize(_, 0) => "ew-resize",
            CropHit::Resize(x, y) if x * y > 0 => "nwse-resize",
            CropHit::Resize(..) => "nesw-resize",
            CropHit::Draw => "crosshair",
        };
        if m.pressed && m.button == Button::Left && !m.drag {
            p.dragging = true;
            if hit == CropHit::Turn {
                p.rotating = Some((q, p.angle));
                p.pointer_shape = "grabbing";
            } else {
                p.crop_drag = Some(CropDrag {
                    handle: hit,
                    from: q,
                    start: frame,
                    previous: Frame::from_shape(s, p.angle),
                    scale: zoom,
                });
                if hit == CropHit::Draw {
                    *s = Shape::new(Tool::Crop, p.style, q);
                }
            }
            p.overlay += 1;
        }
        true
    }
}

fn angle_label(angle: i16) -> String {
    let sign = if angle < 0 { "−" } else { "" };
    format!("{sign}{:.1}°", angle.unsigned_abs() as f32 / 10.)
}

impl Editor {
    fn picture_zoom(&mut self, m: Mouse, anchor: Point) {
        let Some((_, cw, ch)) = self.image_protocol() else {
            return;
        };
        let l = self.layout();
        let view = l.view;
        let d = self.doc_mut();
        let Some(img) = d.image.as_mut().map(Arc::make_mut) else {
            return;
        };
        let level = match (m.button, img.zoom) {
            (Button::WheelUp, 0..=2) => 3,
            (Button::WheelUp, n) => n + 1,
            (_, 1..=3) => 0,
            (_, n) => n - 1,
        };
        img.fit(level);
        let g = img.pixel_geometry(view.width, view.height, cw, ch);
        let adjust = |pos: f32, len: usize, total: usize, at: usize, visible: usize| {
            ((pos * total as f32 / len as f32).floor() as usize)
                .saturating_sub(at)
                .min(total.saturating_sub(visible))
        };
        img.x = adjust(
            anchor.x,
            img.width,
            g.width,
            m.x.saturating_sub(l.left),
            view.width,
        );
        img.y = adjust(
            anchor.y,
            img.height,
            g.height,
            m.y.saturating_sub(l.top),
            view.height,
        );
        self.status = format!(
            "Zoom {:.0}%",
            (g.width * cw) as f64 * 100. / img.width as f64
        );
        let hover = self.image_point(m, false, true);
        if let Some(p) = self.doc_mut().picture.as_mut() {
            p.hover = p.hover.and(hover)
        }
    }
}

impl Editor {
    // Size against the full canvas. Hiding the panel to sample a pixel
    // must not move the image under the cursor.
    fn palette_size(&self) -> Option<(usize, usize)> {
        let p = self.doc().picture.as_ref()?;
        if !p.editing || !p.palette || p.cropping {
            return None;
        }
        let (_, cw, ch) = self.caps.pixels()?;
        let cols = self
            .cols
            .saturating_sub(self.sidebar() + usize::from(self.config.vertical_bar));
        let rows = self
            .rows
            .saturating_sub(3 + self.terminal.rows(self.rows, self.config.terminal_height));
        if cols < 10 || rows < 12 || !(1..=64).contains(&cw) || !(1..=80).contains(&ch) {
            return None;
        }
        let w = if p.panel.card != Card::Closed && cols >= 30 {
            38.min(cols)
        } else {
            10
        };
        let h = if rows >= 22 { 22 } else { 12 };
        (cw * ch * w * h <= 1_048_576).then_some((w, h))
    }
    pub fn floating_tools(&self) -> bool {
        self.palette_size().is_some()
    }
    pub fn tools_rect(&self) -> Option<Rect> {
        let (w, h) = self.palette_size()?;
        let p = self.doc().picture.as_ref()?;
        if p.source_pick && matches!(p.panel.card, Card::Color(_)) {
            return None;
        }
        let l = self.layout();
        if w > l.view.width || h > l.view.height {
            return None;
        }
        let (x, y) = p.panel.position.unwrap_or((l.left + 1, l.top + 1));
        Some(Rect {
            x: x.clamp(l.left, l.left + l.view.width - w),
            y: y.clamp(l.top, l.terminal_top - h),
            w,
            h,
        })
    }
    fn palette_mouse(&mut self, m: Mouse) -> Option<Vec<Effect>> {
        use Action::*;
        let r = self.tools_rect()?;
        let p = self.doc_mut().picture.as_mut()?;
        let drag = p.panel.drag;
        if !r.contains(m.x, m.y) && drag.is_none() {
            return None;
        }
        p.hover = None;
        if m.button != Button::Left && drag.is_none() {
            return Some(vec![]);
        }
        if let Some(PaletteDrag::Move { dx, dy, .. }) = drag {
            p.panel.position = Some((m.x.saturating_sub(dx), m.y.saturating_sub(dy)));
            if !m.pressed {
                p.panel.drag = None
            }
            return Some(vec![]);
        }
        if drag.is_none() && (!m.pressed || m.drag) {
            return Some(vec![]);
        }
        let Some(cell) = p.controls(r).into_iter().find(|c| match drag {
            Some(PaletteDrag::Colour { action, .. }) => action == c.action,
            Some(PaletteDrag::Move { .. }) => false,
            None => c.rect.contains(m.x, m.y),
        }) else {
            return Some(vec![]);
        };
        let action = cell.action;
        if action != Handle {
            p.panel.revision += 1;
        }
        match action {
            Handle => {
                p.panel.drag = Some(PaletteDrag::Move {
                    dx: m.x - r.x,
                    dy: m.y - r.y,
                    old: p.panel.position,
                })
            }
            Sample => {
                p.source_pick = true;
                self.status = "Pick colour — click a pixel or press Esc to cancel".into();
            }
            Fold => p.panel.card = Card::Closed,
            Slot(second) => {
                p.panel.card = if p.panel.card == Card::Color(second) {
                    Card::Closed
                } else {
                    Card::Color(second)
                }
            }
            Pick(tool @ (Tool::Text | Tool::Number)) => {
                // A second click on the active tool opens its properties.
                let card = if tool == Tool::Text {
                    Card::Text
                } else {
                    Card::Number
                };
                if p.tool != tool && p.selected.is_none() && p.text.is_none() {
                    p.pick(tool);
                    p.panel.card = Card::Closed;
                    return Some(vec![]);
                }
                p.panel.card = if p.panel.card == card {
                    Card::Closed
                } else {
                    card
                }
            }
            Shade | Hue | Swatch(_) => {
                let pos = |v: usize, start: usize, n: usize| {
                    v.saturating_sub(start).min(n - 1) as f32 / (n - 1).max(1) as f32
                };
                let x = pos(m.x, cell.rect.x, cell.rect.w);
                let y = pos(m.y, cell.rect.y, cell.rect.h);
                if drag.is_none() && !matches!(action, Swatch(_)) {
                    p.panel.drag = Some(PaletteDrag::Colour {
                        action,
                        old: p.slot(),
                        hue: p.panel.hue,
                    });
                }
                let color = match action {
                    Hue => {
                        p.panel.hue = x;
                        hsv(x, 1., 1.)
                    }
                    Swatch(c) => c,
                    _ => hsv(p.panel.hue, x, 1. - y),
                };
                if !m.pressed {
                    p.panel.drag = None;
                }
                p.put_colour(color, p.panel.drag.is_none());
            }
            Caption => {}
            _ => return Some(self.picture_action(action)),
        }
        Some(vec![])
    }
}
