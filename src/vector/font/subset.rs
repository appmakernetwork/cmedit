//! Document-local reading of large system fonts for document text. The caller
//! supplies checked random access on a worker. The finished scene owns all
//! the data it needs, with no file handles, mappings or deferred reads.
use super::{
    Face, FontBytes, MAX_BYTES, Tables, cff, cmap, face_count, table_ranges, u16_at, u32_at,
};
use std::collections::BTreeSet;

const METADATA: [&[u8; 4]; 10] = [
    b"head", b"maxp", b"hhea", b"hmtx", b"OS/2", b"post", b"name", b"cmap", b"GPOS", b"kern",
];

impl Face {
    pub(crate) fn for_text(
        len: usize,
        chars: &[char],
        mut read: impl FnMut(usize, &mut [u8]) -> Option<()>,
    ) -> Option<Self> {
        if len > MAX_BYTES || chars.len() > super::MAX_LABEL_CHARS {
            return None;
        }
        let mut header = [0; 16];
        read(0, &mut header)?;
        let base = if header.starts_with(b"ttcf") {
            if face_count(&header) == 0 {
                return None;
            }
            let offset = u32_at(&header, 12)?;
            read(offset, &mut header)?;
            offset
        } else {
            0
        };
        let count = u16_at(&header, 4)?;
        if !header.starts_with(b"OTTO") || count > 512 {
            return None;
        }
        let mut directory = vec![0; 12 + 16 * count];
        read(base, &mut directory)?;
        let all = table_ranges(&directory, len)?;
        let program = all.get(b"CFF ")?.clone();
        if all.contains_key(b"glyf") || all.contains_key(b"loca") {
            return None;
        }
        let mut tables = Tables::new();
        let mut size = 0;
        for tag in METADATA {
            if let Some(range) = all.get(tag) {
                let end = size + range.len();
                if end > 2 * 1024 * 1024 {
                    return None;
                }
                tables.insert(*tag, size..end);
                size = end;
            }
        }
        let mut data = Vec::new();
        data.try_reserve_exact(size).ok()?;
        data.resize(size, 0);
        for (tag, dest) in &tables {
            read(all[tag].start, &mut data[dest.clone()])?;
        }
        let count = u16_at(&data[tables.get(b"maxp")?.clone()], 4)?;
        let cmap = &data[tables.get(b"cmap")?.clone()];
        let maps = cmap::read(cmap);
        let mut ids = BTreeSet::new();
        for &ch in chars {
            if let Some(gid) = maps
                .iter()
                .find_map(|m| m.glyph(cmap, ch).filter(|&g| g < count))
            {
                ids.insert(gid);
            }
        }
        let codes = cff::selected(&mut data, program, &ids, &mut read)?;
        if codes.glyphs.len() != count {
            return None;
        }
        tables.insert(*b"CFF ", size..data.len());
        Self::sfnt(FontBytes::File(data), tables, Some(Box::new(codes)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A tiny collection with two private dictionaries *after* CharStrings.
    // Its cmap names glyphs 1 and 2, which have different transforms.
    fn collection() -> Vec<u8> {
        let cmap = [0, 1, 3, 1, 0, 12, 6, 14, 0, 65, 2, 1, 2]
            .into_iter()
            .flat_map(u16::to_be_bytes)
            .collect::<Vec<_>>();
        let mut data = b"ttcf\0\x01\0\0\0\0\0\x01\0\0\0\x10OTTO\0\x03".to_vec();
        data.resize(28 + 16 * 3, 0);
        for (i, (name, contents)) in [
            (b"maxp", &[0, 0, 0x50, 0, 0, 4][..]),
            (b"cmap", &cmap),
            (
                b"CFF ",
                &include_bytes!("../../../tests/data/font/cid.cff")[..],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let at = 28 + i * 16;
            data[at..at + 4].copy_from_slice(name);
            let offset = data.len() as u32;
            data[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
            data[at + 12..at + 16].copy_from_slice(&(contents.len() as u32).to_be_bytes());
            data.extend_from_slice(contents);
        }
        data
    }

    fn load(data: &[u8], chars: &[char]) -> Option<Face> {
        Face::for_text(data.len(), chars, |offset, dest| {
            dest.copy_from_slice(data.get(offset..)?.get(..dest.len())?);
            Some(())
        })
    }

    #[test]
    fn selected_programs_keep_ids_paths_advances_and_private_dicts() {
        let data = collection();
        let full = Face::parse(data.as_slice().into(), 0).unwrap();
        for (ch, omitted) in [('A', 'B'), ('B', 'A')] {
            let selected = load(&data, &[ch, ch]).unwrap();
            assert!(selected.bytes() < full.bytes());
            let id = full.glyph(ch).unwrap();
            assert_eq!(selected.glyph(ch), Some(id));
            assert_eq!(selected.glyph(omitted), None);
            let unloaded = selected.pdf_glyph(omitted).unwrap();
            assert_eq!(Some(unloaded), full.glyph(omitted));
            assert!(selected.omitted(unloaded));
            assert!(!selected.omitted(id));
            assert!(!full.path(id).0.is_empty());
            assert_eq!(selected.path(id).0, full.path(id).0);
            assert_eq!(selected.advance(id), full.advance(id));
            assert_eq!(selected.cid(id + 99), Some(id));
            assert!(selected.path(full.glyph(omitted).unwrap()).0.is_empty());
        }
    }

    #[test]
    fn pdf_retries_a_missed_outline_once_before_publishing_the_page() {
        use crate::{
            formats::pdf::Pdf,
            vector::{self, Matrix},
        };
        use std::{cell::Cell, sync::Arc};
        let data = collection();
        let pdf = Pdf::open(
            b"%PDF-1.5\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj
2 0 obj <</Type/Pages/MediaBox [0 0 100 100]/Kids[3 0 R]>> endobj
3 0 obj <</Type/Page/Parent 2 0 R/Resources <</Font <</F 5 0 R>>>>/Contents 4 0 R>> endobj
4 0 obj <<>> stream
BT /F 40 Tf 20 30 Td (B) Tj ET
endstream
endobj
5 0 obj <</Type/Font/Subtype/TrueType/BaseFont/Test/Encoding/WinAnsiEncoding>> endobj
"
            .to_vec(),
        )
        .unwrap();
        let full = Arc::new(Face::parse(data.as_slice().into(), 0).unwrap());
        let expected = pdf
            .render(0, &|_, _, _| Some(full.clone()), &|| false)
            .unwrap();
        let raster = |page: &vector::Scene| {
            vector::render(page, 100, 100, Matrix::ID, [0; 4], &|| false)
                .unwrap()
                .image
                .pixels
        };
        let pixels = raster(&expected);
        assert!(pixels.iter().any(|&p| p != [255; 4]));
        for preview in [None, Some(false), Some(true)] {
            let calls = Cell::new(0);
            let page = pdf
                .display(
                    0,
                    &|_, _, _, letters| {
                        calls.set(calls.get() + 1);
                        if let Some(requested) = letters() {
                            assert_eq!(&*requested, &['B']);
                            // Simulate a program that the prediction pass missed.
                            Some(Arc::new(load(&data, &['A']).unwrap()))
                        } else {
                            Some(full.clone())
                        }
                    },
                    &|| false,
                    preview,
                )
                .unwrap();
            assert_eq!(calls.get(), 2);
            assert_eq!(page.glyphs.len(), 1);
            assert_eq!(raster(&page), pixels);
        }
    }

    #[test]
    fn a_large_unused_program_is_neither_read_in_full_nor_retained() {
        // Simulate a 24 MiB hole in the last, unrequested glyph of cid.cff.
        // Relocate the three top-DICT offsets, last INDEX offset and both
        // private dictionaries without allocating the hole in the test.
        const HOLE: usize = 24 << 20;
        let mut data = collection();
        let base = data.len() - include_bytes!("../../../tests/data/font/cid.cff").len();
        let gap = base + 169;
        for at in [
            72,
            base + 51,
            base + 63,
            base + 70,
            base + 125,
            base + 206,
            base + 247,
        ] {
            let n = u32_at(&data, at).unwrap() + HOLE;
            data[at..at + 4].copy_from_slice(&(n as u32).to_be_bytes());
        }
        let mut requested = 0;
        let small = Face::for_text(data.len() + HOLE, &['A', 'B'], |at, bytes| {
            requested += bytes.len();
            assert!(requested <= 400 * 1024);
            if at >= gap + HOLE {
                bytes.copy_from_slice(data.get(at - HOLE..)?.get(..bytes.len())?);
            } else {
                let visible = bytes.len().min(gap.checked_sub(at)?);
                bytes[..visible].copy_from_slice(&data[at..at + visible]);
                bytes[visible..].fill(0);
            }
            Some(())
        })
        .unwrap();
        assert!(small.bytes() < 512);
        let full = Face::parse(collection().into(), 0).unwrap();
        for id in 1..=2 {
            assert_eq!(small.path(id).0, full.path(id).0);
            assert_eq!(small.advance(id), full.advance(id));
        }
    }

    #[test]
    fn a_short_read_or_an_invalid_index_never_publishes_a_partial_font() {
        let mut data = collection();
        for n in 0..data.len() {
            assert!(load(&data[..n], &['A']).is_none());
        }
        let mut calls = 0;
        let face = Face::for_text(data.len(), &['A'], |at, dest| {
            calls += 1;
            if dest.len() == 13 {
                // the requested Type 2 program
                return None;
            }
            dest.copy_from_slice(&data[at..at + dest.len()]);
            Some(())
        });
        assert!(face.is_none());
        assert!(calls > 5);
        let base = data.len() - include_bytes!("../../../tests/data/font/cid.cff").len();
        // Point the second INDEX offset past the end of the table.
        data[base + 113..base + 117].fill(255);
        assert!(load(&data, &['A']).is_none());
        assert!(Face::for_text(MAX_BYTES + 1, &[], |_, _| panic!()).is_none());
        assert!(
            Face::for_text(
                500,
                &vec!['A'; super::super::MAX_LABEL_CHARS + 1],
                |_, _| panic!()
            )
            .is_none()
        );
    }
}
