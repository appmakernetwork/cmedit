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
        let mut x = left;
        let mut add = |s: &str, a| {
            let n = width::cells(s);
            if x + n <= left + width {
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
        add("Done ", Done);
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
        add("‹", Size(-1));
        // Prefer all five actions to a seven-cell colour value when
        // the full tool names only just fit.
        if (116..126).contains(&width) && p.selected.is_none() && p.text.is_none() {
            add(" # ", Color);
        } else {
            add(&p.style.hex(), Color);
        }
        add("› ", Size(1));
        if matches!(p.tool, Tool::Text | Tool::Number) {
            add(&format!("{}px ", p.style.size), Color)
        } else if p.tool.retouch() {
            add(&format!("{}px ", p.brush), Color)
        } else {
            add(&format!("{} ", p.style.width), Color);
            add("Fill ", Fill)
        }
        add("Undo ", Undo);
        add("Redo ", Redo);
        add("Copy", Copy);
        items
    }

    pub(in crate::editor) fn picture_bar_hit(&self, col: usize) -> Option<Action> {
        self.picture_bar().into_iter().find_map(|(x, label, a)| {
            (a != Action::Size(0) && (x..x + width::cells(&label)).contains(&col)).then_some(a)
        })
    }

    pub(in crate::editor) fn picture_popup(&mut self, x: usize, y: usize, at_pixel: bool) {
        let mut items = vec![];
        let mut add =
            |name: &str, hint: &str, a| items.push(Item::new(name, hint, Command::Picture(a)));
        let Some(p) = self.doc().picture.as_ref() else {
            return;
        };
        if p.cropping {
            if p.crop_pending() {
                add("Apply Crop", "Enter", Action::Apply);
                add("Reset Crop", "Bksp", Action::ResetCrop);
            }
            add("Cancel Crop", "Esc", Action::Cancel);
            self.menu = Some(Menu::popup(items, x, y));
            return;
        }
        if at_pixel {
            add("Pick Colour Here", "", Action::Sample);
            add("Set Source Here", "Alt+click", Action::Source);
        }
        if p.source.is_some() {
            add("Clear Source", "K", Action::ClearSource);
        }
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
        let (undo, redo) = p.history_labels();
        if let Some(name) = undo {
            add(&format!("Undo {name}"), "Ctrl+Z", Action::Undo);
        }
        if let Some(name) = redo {
            add(&format!("Redo {name}"), "Ctrl+Y", Action::Redo);
        }
        add("Copy Image", "Ctrl+C", Action::Copy);
        add("Save Picture As…", "Ctrl+Shift+S", Action::SaveAs);
        add("Drawing Colour…", "C", Action::Color);
        if p.selected.is_some() {
            add("Duplicate Drawing", "Ctrl+D", Action::Duplicate);
            add("Delete Drawing", "Del", Action::Delete);
        }
        add("Done Editing", "Esc", Action::Done);
        self.menu = Some(Menu::popup(items, x, y))
    }
}
