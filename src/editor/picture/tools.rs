//! Derive toolbar drawing and click targets from a single cell layout.
//! The popup only offers operations applicable to the current selection.
use super::{Editor, angle_label};
use crate::{
    menu::{Action as Command, Item, Menu},
    picture::{Action, Frame, TOOLS, Tool, Turn},
    width,
};

impl Editor {
    pub fn picture_bar(&self) -> Vec<(usize, String, Action)> {
        use Action::*;
        let Some(p) = self.doc().picture.as_ref().filter(|p| p.editing) else {
            return vec![];
        };
        let layout = self.layout();
        let left = layout.left;
        let width = layout.view.width;
        let mut items = Vec::new();
        let end = left + width;
        let room = if p.cropping {
            end
        } else {
            end.saturating_sub(5)
        };
        let mut x = left;
        let mut add = |s: &str, a| {
            let n = width::cells(s);
            if x + n <= room {
                // The single spaces separating ordinary labels are gaps.
                // Padded crop controls deliberately include both edges.
                let label = if !p.cropping && a != Pick(Tool::Crop) {
                    s.trim_end()
                } else {
                    s
                };
                items.push((x, label.to_owned(), a));
                x += n;
            }
        };
        if p.cropping {
            let img = self.doc().image.as_ref().unwrap();
            let Some(shape) = p.draft.as_ref() else {
                return vec![];
            };
            let (w, h) = Frame::new(img, shape, p.angle).out_size();
            let label = angle_label(p.angle);
            // Reserve a fixed field for both the angle and the dimensions
            // so none of the controls move beneath a held pointer.
            let digits = img.width.to_string().len() + img.height.to_string().len() + 1;
            if width >= 28 {
                add(" ‹ ", Size(-10));
                let prefix = if width >= 43 { " Rotate " } else { " " };
                add(&format!("{prefix}{label:>6} "), Size(0));
                add(" › ", Size(10));
                if width >= 43 {
                    add("│", Size(0));
                    add(" Reset ", ResetCrop);
                }
                if width >= 54 + digits {
                    let dims = format!("{w}×{h}");
                    add(&format!("│ Crop {dims:>digits$} "), Size(0));
                }
                // Both buttons together occupy fourteen cells.
                items.push((left + width - 14, " Apply ".into(), Apply));
                items.push((left + width - 7, "Cancel ".into(), Cancel));
            } else {
                add("‹", Size(-10));
                add(&format!("{label:>6}"), Size(0));
                add("›", Size(10));
                add(" Apply", Apply);
                add(" Cancel", Cancel);
            }
            return items;
        }
        add("Save ", Save);
        if p.text.is_some() {
            add("Place ", Apply);
            add("Cancel ", Cancel);
            add("Bold ", Bold);
            add("Italic ", Italic);
            add("Mono ", Mono);
            add("Kern ", Kern);
        } else if p.selected.is_some() {
            add("Duplicate ", Duplicate);
            add("Delete ", Delete);
            add("Bold ", Bold);
            add("Italic ", Italic);
            add("Mono ", Mono);
        } else {
            for &(t, key, name) in TOOLS {
                let name = if t == Tool::Marker { "Marker" } else { name };
                if width >= 116 {
                    add(&format!("{name} "), Pick(t));
                } else if t == Tool::Crop {
                    add(" X ", Pick(t));
                } else {
                    add(&format!("{} ", key.to_ascii_uppercase()), Pick(t));
                }
            }
        }
        if (75..116).contains(&width) || width >= 135 {
            for (i, colour) in crate::picture::palette::SWATCHES.into_iter().enumerate() {
                add(&(i + 1).to_string(), Swatch(colour));
            }
        }
        // Prefer all five actions to a seven-cell colour value when
        // the full tool names only just fit.
        let compact = ((75..84).contains(&width) || (116..126).contains(&width))
            && p.selected.is_none()
            && p.text.is_none();
        let custom = !crate::picture::palette::SWATCHES.contains(&p.style.color);
        match (compact, custom) {
            (true, true) => add("‹#›", Color),
            (true, false) => add(" # ", Color),
            (false, true) => add(&format!("‹{}› ", p.style.hex()), Color),
            (false, false) => add(&format!("{} ", p.style.hex()), Color),
        }
        let text = matches!(p.tool, Tool::Text | Tool::Number);
        let size = if text { p.style.size as usize } else { p.brush };
        add("-", Size(-1));
        add(&size.to_string(), Size(0));
        add("+ ", Size(1));
        if !text && !p.tool.retouch() {
            add("Fill ", Fill)
        }
        add("Undo ", Undo);
        add("Redo ", Redo);
        add("Copy", Copy);
        if width >= 4 {
            items.push((end - 4, "Done".into(), Done));
        }
        items
    }

    pub(in crate::editor) fn picture_bar_hit(&self, col: usize) -> Option<Action> {
        self.picture_bar().into_iter().find_map(|(x, label, a)| {
            (a != Action::Size(0) && (x..x + width::cells(&label)).contains(&col)).then_some(a)
        })
    }

    pub(in crate::editor) fn picture_popup(&mut self, x: usize, y: usize, at_pixel: bool) {
        let Some(p) = self.doc().picture.as_ref() else {
            return;
        };
        let mut items = Vec::new();
        let item = |name: &str, key: &str, action| Item::new(name, key, Command::Picture(action));
        if p.cropping {
            if p.crop_pending() {
                items.push(item("Apply Crop", "Enter", Action::Apply));
                items.push(item("Reset Crop", "Bksp", Action::ResetCrop));
            }
            items.push(item("Cancel Crop", "Esc", Action::Cancel));
        } else {
            let (undo, redo) = p.history_labels();
            if let Some(name) = undo {
                items.push(item(&format!("Undo {name}"), "Ctrl+Z", Action::Undo));
            }
            if let Some(name) = redo {
                items.push(item(&format!("Redo {name}"), "Ctrl+Y", Action::Redo));
            }
            if !items.is_empty() {
                items.push(Item::separator());
            }

            if at_pixel {
                items.push(item("Set Source Here", "Alt+click", Action::Source));
            }
            if p.source.is_some() {
                items.push(item("Clear Source", "K", Action::ClearSource));
            }
            if at_pixel {
                items.push(item("Pick Colour Here", "", Action::Sample));
            }
            items.push(item("Drawing Colour…", "#", Action::Color));
            if p.selected.is_some() {
                items.push(item("Duplicate Drawing", "J", Action::Duplicate));
                items.push(item("Delete Drawing", "Del", Action::Delete));
            }
            items.push(Item::separator());
            items.push(item("Crop / Straighten…", "X", Action::Pick(Tool::Crop)));
            for op in [
                Turn::Left,
                Turn::Right,
                Turn::Half,
                Turn::Horizontal,
                Turn::Vertical,
            ] {
                items.push(item(op.label(), "", Action::Turn(op)));
            }
            items.push(item("Resize…", "", Action::Resize));
            items.push(Item::separator());
            items.push(item("Copy Image", "Ctrl+C", Action::Copy));
            items.push(item("Save", "Ctrl+S", Action::Save));
            items.push(item("Save Picture As…", "Ctrl+Shift+S", Action::SaveAs));
        }
        items.push(Item::separator());
        items.push(item("Done Editing", "E", Action::Done));
        self.menu = Some(Menu::popup(items, x, y));
    }
}
