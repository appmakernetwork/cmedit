//! Inactive workbook views. A sheet's content is immutable. Keep positions
//! for every visited sheet and at most one additional small index, so
//! swapping between two worksheets is cheap even after a large jump.
use super::{Cell, Table};
use crate::buffer::Buffer;
use std::collections::BTreeMap;

struct Place {
    cell: Cell,
    anchor: Option<Cell>,
    top: usize,
    left: usize,
    x_off: usize,
    widths: BTreeMap<usize, usize>,
    heights: BTreeMap<usize, usize>,
}

#[derive(Default)]
pub(crate) struct Sheets {
    places: BTreeMap<usize, Place>,
    recent: Option<(usize, Table)>,
}

impl Sheets {
    pub(crate) fn switch(
        &mut self,
        old: usize,
        current: Option<Table>,
        next: Option<usize>,
        buffer: &Buffer,
    ) -> Option<Table> {
        // Take the incoming index before parking the outgoing one.
        let cached = if self.recent.as_ref().is_some_and(|(i, _)| Some(*i) == next) {
            self.recent.take().map(|(_, t)| t)
        } else {
            None
        };
        if let Some(mut t) = current {
            t.dragging = None;
            if next == Some(old) {
                return Some(t);
            }
            self.places.insert(
                old,
                Place {
                    cell: t.current,
                    anchor: t.anchor,
                    top: t.top,
                    left: t.left,
                    x_off: t.x_off,
                    widths: std::mem::take(&mut t.user_widths),
                    heights: std::mem::take(&mut t.user_heights),
                },
            );
            if t.rows() <= 100_000 && t.cells <= 500_000 {
                self.recent = Some((old, t));
            }
        }
        let i = next?;
        let mut table = cached.or_else(|| Table::build(buffer, ',').ok())?;
        if let Some(place) = self.places.remove(&i) {
            table.current = place.cell;
            table.anchor = place.anchor;
            table.top = place.top;
            table.left = place.left;
            table.x_off = place.x_off;
            table.user_widths = place.widths;
            table.user_heights = place.heights;
        }
        Some(table)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        csv::Cell,
        document::Document,
        formats::{Kind, Reader, Section},
    };

    #[test]
    fn independent_sheet_views_survive_index_eviction_and_listing() {
        let mut r = Reader::new(
            Kind::Xlsx,
            vec![
                Section::text("a", "a,b,c\n1,2,3\n4,5,6"),
                Section::text("b", "x\ny"),
                Section::text("c", "one"),
            ],
        );
        r.listing = Some(Section::text("", "listing").body);
        let mut d = Document::reader(r);
        let t = d.table.as_mut().unwrap();
        t.current = Cell::new(2, 2);
        t.anchor = Some(Cell::new(1, 1));
        t.user_widths.insert(1, 17);
        t.user_heights.insert(2, 3);
        (t.top, t.left) = (2, 1);
        d.set_part(1);
        d.table.as_mut().unwrap().current = Cell::new(1, 0);
        d.set_part(2);
        d.set_part(0);
        let t = d.table.as_ref().unwrap();
        assert_eq!(t.rect(), (Cell::new(1, 1), Cell::new(2, 2)));
        assert_eq!(
            (t.top, t.left, t.user_widths[&1], t.user_heights[&2]),
            (2, 1, 17, 3)
        );
        assert_eq!(d.cursor, t.text_position(&d.buffer));
        d.set_part(1);
        d.reader.as_mut().unwrap().show_listing = true;
        d.set_part(1);
        assert!(d.table.is_none());
        assert_eq!(d.buffer.text(), "listing");
        d.reader.as_mut().unwrap().show_listing = false;
        d.set_part(1);
        let t = d.table.as_ref().unwrap();
        assert_eq!(t.current, Cell::new(1, 0));
        assert_eq!(t.value(&d.buffer, t.current), "y");
        assert_eq!(d.reader.as_ref().unwrap().export().text(), "x\ny");
    }
}
