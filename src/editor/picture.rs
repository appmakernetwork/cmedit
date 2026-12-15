//! Picture editing is per document. A read-only text buffer stays behind
//! this view, including during save confirmations, undo and cancellation.
use super::{Editor, Effect};
use crate::picture::{Frame, Plan, Product, Work};
use crate::{
    dialog::Rect,
    picture::palette::{Card, hsv},
};
use crate::{
    dialog::{Dialog, Field, Kind},
    document::Stamp,
    formats::image::{Encoding, Mode},
    input::{Button, Key, Mouse, Nav},
    menu::{Action as Command, Item, Menu},
    picture::{Action, Point, Shape, TOOLS, Tool, Turn},
    width,
};
use std::{path::PathBuf, sync::Arc};

impl Editor {
    pub fn editing_picture(&self) -> bool {
        self.doc().image.is_some() && self.doc().picture.as_ref().is_some_and(|p| p.editing)
    }
    pub fn picture_bar(&self) -> Vec<(usize, String, Action)> {
        use Action::*;
        let Some(p) = self.doc().picture.as_ref().filter(|p| p.editing) else {
            return vec![];
        };
        let mut items = vec![];
        let mut x = self.layout().left;
        let mut add = |label: &str, a| {
            items.push((x, label.to_owned(), a));
            x += width::cells(label) + 1;
        };
        if p.cropping {
            add("Apply", Apply);
            add("Cancel", Cancel);
            add("Rotate ‹", Size(-10));
            add(&format!("{:.1}°", p.angle as f32 / 10.), Size(0));
            add("›", Size(10));
            add(" [ ] 1°   { } 0.1°", Size(0));
        } else {
            add("Done", Done);
            add("Save", Save);
            if p.text.is_some() {
                add("Place", Apply);
                add("Cancel", Cancel);
                add("Bold", Bold);
                add("Italic", Italic);
                add("Mono", Mono);
                add("Kern", Kern);
            } else if p.selected.is_some() {
                add("Duplicate", Duplicate);
                add("Delete", Delete);
                add("Bold", Bold);
                add("Italic", Italic);
                add("Mono", Mono);
            } else {
                let short = self.layout().view.width < 112;
                for &(t, key, name) in TOOLS {
                    if short {
                        add(&key.to_ascii_uppercase().to_string(), Pick(t))
                    } else {
                        add(name, Pick(t))
                    }
                }
            }
            add("‹", Size(-1));
            add(&p.style.hex(), Color);
            add("›", Size(1));
            if p.tool == Tool::Text || p.tool == Tool::Number {
                add(&format!("{}px", p.style.size), Color)
            } else if p.tool.retouch() {
                add(&format!("{}px", p.brush), Color)
            } else {
                add(&format!("-{}+", p.style.width), Color);
                add("Fill", Fill)
            }
            add("Undo", Undo);
            add("Redo", Redo)
        }
        items
    }

    pub(super) fn picture_bar_hit(&self, col: usize) -> Option<Action> {
        self.picture_bar()
            .into_iter()
            .find_map(|(x, label, a)| (x..x + width::cells(&label)).contains(&col).then_some(a))
    }

    pub(super) fn picture_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use Action::*;
        let edit = self.editing_picture();
        if edit
            && let Some(p) = self.doc_mut().picture.as_mut()
            && let Some(field) = p.text.as_mut()
        {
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
        let action = match key {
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
            Key::Char('c' | 'C' | '#') => Color,
            Key::Char('e' | 'E') => Done,
            Key::Char('g' | 'G') => {
                let p = self.doc_mut().picture.as_mut()?;
                p.source_pick = true;
                p.hover = None;
                self.status = "Click a source point — Esc cancels".into();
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
            self.status = "Editing needs a terminal that shows pictures in pixels".into();
            return vec![];
        }
        if action == Edit && self.defer_picture(action) {
            return vec![];
        }
        if !self.editing_picture() && !matches!(action, Edit | Undo | Redo) {
            return vec![];
        }
        let d = self.doc_mut();
        if action == Edit && d.photo.take().is_some() {
            Arc::make_mut(d.image.as_mut().unwrap()).fit(0);
        }
        let img = Arc::make_mut(d.image.as_mut().unwrap());
        let p = d.picture.get_or_insert_with(Default::default);
        p.panel.revision += 1;
        if action == Palette {
            p.palette = !p.palette;
            p.generation += 1;
            p.panel.drag = None;
            p.hover = None;
            return vec![];
        }
        self.status = match action {
            Edit => {
                p.editing = true;
                p.generation += 1;
                img.mode = Mode::Auto;
                "Edit: drag to draw, right-click for tools".into()
            }
            Done => {
                p.place_text();
                p.cancel();
                p.editing = false;
                p.generation += 1;
                p.selected = None;
                "Image view — E to edit".into()
            }
            Pick(Tool::Crop) => {
                let status = p.pick(Tool::Crop);
                let mut frame = Shape::new(Tool::Crop, p.style, Point::default());
                frame.extend(Point::new(img.width as f32, img.height as f32));
                p.draft = Some(frame);
                status
            }
            Pick(t) => p.pick(t),
            Undo | Redo => {
                let redo = action == Redo;
                if img.pixels.len() > 1024 * 1024
                    && let Some(op) = p.pending_turn(redo)
                {
                    return self.begin_raster(Work::History(redo, op));
                }
                p.undo(img, redo)
            }
            Turn(t) => {
                p.place_text();
                p.cancel();
                return self.begin_raster(Work::Rotate(t));
            }
            Resize => {
                p.place_text();
                let (w, h) = (img.width, img.height);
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
                self.sync_picture_size();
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
                    p.style.color = p.presented_pixel(img, q);
                    p.style.color[3] = 255;
                }
                format!("Picked {}", p.style.hex())
            }
            Color => {
                self.dialog = Some(
                    Dialog::new(
                        Kind::PictureColor,
                        "Drawing Colour",
                        "",
                        &["Apply", "Cancel"],
                    )
                    .field("Hex:", &p.style.hex()),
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
                format!("Crop — Rotate {:.1}°", p.angle as f32 / 10.)
            }
            Save | Copy | SaveAs => unreachable!(),
            _ => {
                match action {
                    Size(n) if matches!(p.tool, Tool::Text | Tool::Number) => {
                        p.style.size = (p.style.size + n.signum() as f32 * 2.).clamp(5., 512.)
                    }
                    Size(n) => {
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
                    Align(n) => p.style.align = n.min(2),
                    Outline(n) => p.style.outline = n,
                    Spacing(n) => {
                        p.style.spacing = (p.style.spacing + 2 * n as i16).clamp(-16, 200)
                    }
                    Stroke(n) => {
                        p.style.stroke =
                            (i16::from(p.style.stroke) + 2 * i16::from(n)).clamp(1, 30) as i8
                    }
                    TextSize(n) => p.style.size = (p.style.size + n as f32 * 2.).clamp(5., 512.),
                    ResetText => {
                        p.style = crate::picture::Style {
                            color: p.style.color,
                            width: p.style.width,
                            ..Default::default()
                        }
                    }
                    Kern => p.style.kern = !p.style.kern,
                    Swatch(c) => p.style.color = c,
                    _ => {}
                }
                if let Some(s) = &mut p.draft {
                    s.style = p.style;
                    p.overlay += 1
                } else {
                    p.change_selected(action)
                }
                format!(
                    "{}   {}   Size {} px",
                    p.tool.name(),
                    p.style.hex(),
                    if p.tool.retouch() {
                        p.brush
                    } else {
                        p.style.width as usize
                    }
                )
            }
        };
        vec![]
    }

    fn picture_popup(&mut self, x: usize, y: usize) {
        let mut items = vec![];
        let mut add =
            |name: &str, hint: &str, a| items.push(Item::new(name, hint, Command::Picture(a)));
        add("Pick Colour Here", "", Action::Sample);
        add("Set Source Here", "Alt+click", Action::Source);
        add("Clear Source", "K", Action::ClearSource);
        add("Crop", "X", Action::Pick(Tool::Crop));
        for op in [
            Turn::Right,
            Turn::Left,
            Turn::Half,
            Turn::Horizontal,
            Turn::Vertical,
        ] {
            add(op.label(), "", Action::Turn(op))
        }
        add("Resize…", "", Action::Resize);
        add("Undo", "Ctrl+Z", Action::Undo);
        add("Redo", "Ctrl+Y", Action::Redo);
        add("Copy Image", "Ctrl+C", Action::Copy);
        add("Save Picture As…", "Ctrl+Shift+S", Action::SaveAs);
        add("Drawing Colour…", "C", Action::Color);
        add("Duplicate Drawing", "Ctrl+D", Action::Duplicate);
        add("Delete Drawing", "Del", Action::Delete);
        add("Done Editing", "Esc", Action::Done);
        self.menu = Some(Menu::popup(items, x, y))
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
        if !dragging && let Some(effects) = self.palette_mouse(m) {
            return Some(effects);
        }
        if !dragging && m.button == Button::None && tool != Tool::Crop {
            let hover = self.image_point(m, false, true);
            self.doc_mut().picture.as_mut()?.hover = hover;
            return Some(vec![]);
        }
        if !dragging {
            if m.y == 0 || m.x < l.left || m.y >= l.terminal_top {
                return None;
            }
            if m.y < l.top {
                if m.pressed
                    && !m.drag
                    && m.button == Button::Left
                    && let Some(a) = self.picture_bar_hit(m.x)
                {
                    return Some(self.picture_action(a));
                }
                return Some(vec![]);
            }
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
        self.canvas_pointer(m, q, dragging, tool)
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
        if !dragging && m.mods.ctrl && matches!(m.button, Button::WheelUp | Button::WheelDown) {
            self.picture_zoom(m, q);
            return Some(vec![]);
        }
        let doc = self.doc_mut();
        let img = doc.image.as_ref()?;
        let dims = (img.width, img.height);
        let p = doc.picture.as_mut()?;
        p.pointer = Some(q);
        if !dragging {
            if matches!(m.button, Button::WheelUp | Button::WheelDown) {
                if matches!(
                    tool,
                    Tool::Pen | Tool::Marker | Tool::Line | Tool::Arrow | Tool::Rect | Tool::Oval
                ) || tool.retouch()
                {
                    p.hover = Some(q);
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
                self.picture_popup(m.x, m.y);
                return Some(vec![]);
            }
            if m.button != Button::Left {
                return Some(vec![]);
            }
            if m.mods.alt || p.source_pick {
                p.source_pick = false;
                return Some(
                    self.picture_action(if matches!(tool, Tool::Clone | Tool::Heal) {
                        Action::Source
                    } else {
                        Action::Sample
                    }),
                );
            }
            p.hover = None;
            p.place_text();
            let hit = p.hit(q);
            if let Some(i) = hit
                && (m.mods.ctrl || m.clicks > 1)
                && p.layers[i].tool == Tool::Text
            {
                let s = (*p.layers[i]).clone();
                p.style = s.style;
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
            let mut s = Shape::new(tool, p.style, q);
            match tool {
                Tool::Number => {
                    s.text = p.number.to_string();
                    p.number = p.number.saturating_add(1);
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
                    self.status = "Alt+click sets the source".into();
                    return Some(vec![]);
                }
                _ => {}
            }
            p.stroke_id = p.stroke_id.wrapping_add(1);
            p.stroke_bounds = matches!(tool, Tool::Clone | Tool::Heal).then_some((q, q));
            p.draft = Some(s);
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
                match crate::picture::retouch::area(tool, p.brush, dims, bounds) {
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
                s.extend(q)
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
        let Some(img) = d.image.as_ref() else {
            return vec![];
        };
        let p = d.picture.get_or_insert_with(Default::default);
        p.place_text();
        if p.cropping && p.draft.is_some() {
            return self.begin_raster(Work::Crop(Some(as_copy)));
        }
        let path = d
            .path
            .clone()
            .unwrap_or_else(|| PathBuf::from("picture.png"));
        let enc = Encoding::for_name(&path);
        if as_copy || enc.is_none() || readonly || d.path.is_none() {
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
                "Choose .png or .jpg",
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
        d.picture.get_or_insert_with(Default::default).saved();
        if let Some(img) = d.image.as_mut() {
            Arc::make_mut(img).kind = kind
        }
        self.status = format!("Saved {} ({kind}, {} bytes)", d.name(), stamp.len);
        self.resume()
    }
    pub(super) fn sync_picture_size(&mut self) {
        let Some(img) = self.docs[self.active].image.as_ref() else {
            return;
        };
        let Some(d) = self
            .dialog
            .as_mut()
            .filter(|d| d.kind == Kind::PictureResize)
        else {
            return;
        };
        let n = |i| {
            d.value(i)
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.)
                .unwrap_or(0.)
        };
        let (w, h) = (img.width as f64, img.height as f64);
        let lock = d.checks[0].1;
        let scaled = |v: f64| v.round().clamp(1., 1e9) as usize;
        let mut to_set = vec![];
        match d.focus {
            2 if n(2) > 0. => {
                let f = n(2) / 100.;
                to_set = vec![(0, scaled(w * f)), (1, scaled(h * f))]
            }
            0 | 1 if n(d.focus) > 0. => {
                let f = if d.focus == 0 { n(0) / w } else { n(1) / h };
                if lock {
                    to_set.push((
                        1 - d.focus,
                        scaled(if d.focus == 0 { h * f } else { w * f }),
                    ))
                }
                to_set.push((2, scaled(f * 100.)));
            }
            _ => {}
        }
        for (i, v) in to_set {
            d.fields[i] = Field::new(&d.fields[i].label, &v.to_string())
        }
        d.note = format!("{}×{} pixels", d.value(0), d.value(1));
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
                let (w, h) = (
                    d.value(0).parse().unwrap_or(0),
                    d.value(1).parse().unwrap_or(0),
                );
                return self.begin_raster(Work::Resize(w, h));
            }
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
                    p.style.color = [channel(2), channel(1), channel(0), 255];
                    p.panel.remember(p.style.color);
                    if let Some(s) = p.draft.as_mut() {
                        s.style = p.style;
                        p.overlay += 1
                    } else {
                        p.change_selected(Action::Color)
                    }
                    self.status = p.style.hex()
                } else {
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
            Work::History(true, _) => "Redoing",
            Work::History(false, _) => "Undoing",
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
            && matches!(
                key,
                Key::Ctrl('c' | 's' | 'z' | 'y' | 'w' | 'q') | Key::CtrlShift('s')
            )
        {
            self.after_raster = Some(key);
        }
        vec![]
    }
    pub(crate) fn raster_plan(&mut self, work: Work) -> Option<Plan> {
        let d = self.doc_mut();
        Some(d.picture.as_mut()?.plan(d.id, d.image.clone()?, work))
    }
    pub(crate) fn cancel_raster(&mut self) {
        self.picture_busy = false;
        self.after_raster = None;
        if self.raster.take().is_some()
            && let Some(p) = self.doc_mut().picture.as_mut()
        {
            p.painting = None;
            p.strokes.clear();
            p.cancel();
            if p.tool == Tool::Crop {
                p.tool = Tool::Pen
            }
        }
    }
    pub(crate) fn raster_done(&mut self, result: Result<Product, &'static str>) -> Vec<Effect> {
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
        let result = p.land(img, product);
        if !p.strokes.is_empty() {
            return self.begin_raster(Work::Stroke);
        }
        self.status = result;
        let request = self.after_raster.take();
        if let Work::Crop(Some(as_copy)) = work {
            return self.save_picture(as_copy);
        }
        if let Some(key) = request {
            return self.update(key);
        }
        vec![]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CropHit {
    Draw,
    Corner(f32, f32),
    Turn,
}

pub(super) fn crop_hit(frame: Frame, q: Point, scale: Point, handle: f32, reach: f32) -> CropHit {
    let local = frame.local(q);
    let dx = (local.x.abs() - frame.w as f32 * 0.5) * scale.x;
    let dy = (local.y.abs() - frame.h as f32 * 0.5) * scale.y;
    let distance = dx.abs().max(dy.abs());
    if distance <= handle {
        CropHit::Corner(local.x, local.y)
    } else if dx.max(dy) > 0. && distance < reach {
        CropHit::Turn
    } else {
        CropHit::Draw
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
        self.crop_at(m, q, scale)
    }
    pub(super) fn crop_at(&mut self, m: Mouse, q: Point, scale: Point) -> bool {
        let d = self.doc_mut();
        let (Some(img), Some(p)) = (&d.image, &mut d.picture) else {
            return false;
        };
        let Some(s) = p.draft.as_mut() else {
            return false;
        };
        let frame = Frame::new(img, s, p.angle);
        if let Some((origin, old)) = p.rotating {
            p.angle = swept_angle(frame.center, origin, q, old, m.mods.ctrl);
            p.overlay += 1;
            if !m.pressed {
                p.dragging = false;
                p.rotating = None;
                p.pointer_shape = "grab";
            }
            self.status = format!("Crop — Rotate {:.1}°", p.angle as f32 / 10.);
            return true;
        }
        if p.dragging {
            return false;
        }
        let hit = if m.mods.alt {
            CropHit::Turn
        } else {
            crop_hit(frame, q, scale, 7., 36.)
        };
        p.pointer_shape = match hit {
            CropHit::Turn => "grab",
            CropHit::Corner(x, y) if x * y > 0. => "nwse-resize",
            CropHit::Corner(..) => "nesw-resize",
            CropHit::Draw => "crosshair",
        };
        if m.button == Button::None {
            return true;
        }
        if m.pressed && m.button == Button::Left && !m.drag {
            if hit == CropHit::Turn {
                p.dragging = true;
                p.rotating = Some((q, p.angle));
                p.pointer_shape = "grabbing";
                return true;
            }
            if let CropHit::Corner(x, y) = hit {
                let anchor = frame.corner(-x.signum(), -y.signum());
                *s = Shape::new(Tool::Crop, p.style, anchor);
                s.extend(q);
                p.dragging = true;
                p.overlay += 1;
                return true;
            }
        }
        false
    }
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
    pub fn floating_tools(&self) -> bool {
        self.doc()
            .picture
            .as_ref()
            .is_some_and(|p| p.editing && p.palette && !p.cropping)
            && self.cols.saturating_sub(self.sidebar()) >= 14
            && self
                .rows
                .saturating_sub(self.terminal.rows(self.rows, self.config.terminal_height))
                >= 16
    }
    pub fn tools_rect(&self) -> Option<Rect> {
        if !self.floating_tools() {
            return None;
        }
        let p = self.doc().picture.as_ref()?;
        let l = self.layout();
        let (w, h) = (
            if p.panel.card != Card::Closed && l.view.width >= 30 {
                38.min(l.view.width)
            } else {
                10
            },
            if l.view.height >= 22 { 22 } else { 12 },
        );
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
        if let Some((Handle, dx, dy)) = drag {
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
            Some((a, _, _)) => a == c.action,
            None => c.rect.contains(m.x, m.y),
        }) else {
            return Some(vec![]);
        };
        let action = cell.action;
        if action != Handle {
            p.panel.revision += 1;
        }
        match action {
            Handle => p.panel.drag = Some((Handle, m.x - r.x, m.y - r.y)),
            Fold => p.panel.card = Card::Closed,
            Slot(second) => {
                p.panel.card = if p.panel.card == Card::Color(second) {
                    Card::Closed
                } else {
                    Card::Color(second)
                }
            }
            Pick(Tool::Text) => {
                if p.tool != Tool::Text && p.selected.is_none() && p.text.is_none() {
                    p.pick(Tool::Text);
                    p.panel.card = Card::Closed;
                    return Some(vec![]);
                }
                p.panel.card = if p.panel.card == Card::Text {
                    Card::Closed
                } else {
                    Card::Text
                }
            }
            Shade | Hue | Swatch(_) => {
                let pos = |v: usize, start: usize, n: usize| {
                    v.saturating_sub(start).min(n - 1) as f32 / (n - 1).max(1) as f32
                };
                let x = pos(m.x, cell.rect.x, cell.rect.w);
                let y = pos(m.y, cell.rect.y, cell.rect.h);
                let color = match action {
                    Hue => {
                        p.panel.hue = x;
                        hsv(x, 1., 1.)
                    }
                    Swatch(c) => c,
                    _ => hsv(p.panel.hue, x, 1. - y),
                };
                if m.pressed && !matches!(action, Swatch(_)) {
                    p.panel.drag = Some((action, 0, 0))
                } else {
                    p.panel.drag = None;
                    p.panel.remember(color);
                }
                if p.panel.card == Card::Color(true) {
                    p.secondary = color
                } else {
                    p.style.color = color;
                    if let Some(draft) = p.draft.as_mut() {
                        draft.style.color = color;
                        p.overlay += 1
                    } else if p.panel.drag.is_none() {
                        p.change_selected(action)
                    }
                }
            }
            Caption => {}
            _ => return Some(self.picture_action(action)),
        }
        Some(vec![])
    }
}
