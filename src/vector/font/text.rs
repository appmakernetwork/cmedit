//! Style IDs are stable across a layout. System faces enter the editor
//! only through a completed font-discovery job. Bundled typefaces are
//! decompressed and parsed only when a visible span needs that style.
use super::{Face, bundled};
use std::sync::{Arc, OnceLock};

pub fn style(mono: bool, bold: bool, italic: bool) -> u8 {
    (mono as u8) * 4 + (italic as u8) * 2 + bold as u8
}
pub(crate) fn embedded(id: u8) -> &'static Arc<Face> {
    static FACES: [OnceLock<Arc<Face>>; 8] = [const { OnceLock::new() }; 8];
    FACES[id as usize].get_or_init(|| {
        let data: &[u8] = match id {
            0 => return bundled("fine"),
            4 => return bundled("monospace"),
            1 => include_bytes!("../../../assets/CMeDitFine-Bold.ttf.deflate"),
            2 => include_bytes!("../../../assets/CMeDitFine-Italic.ttf.deflate"),
            3 => include_bytes!("../../../assets/CMeDitFine-BoldItalic.ttf.deflate"),
            5 => include_bytes!("../../../assets/CMeDitMono-Bold.ttf.deflate"),
            6 => include_bytes!("../../../assets/CMeDitMono-Italic.ttf.deflate"),
            _ => include_bytes!("../../../assets/CMeDitMono-BoldItalic.ttf.deflate"),
        };
        let raw = crate::formats::inflate::raw(data, 256 * 1024).expect("embedded text face");
        Arc::new(Face::parse(raw.into(), 0).expect("embedded text metrics"))
    })
}
#[derive(Clone, Default)]
pub struct TextFaces {
    pub version: u64,
    pub primary: Option<Arc<Face>>,
    pub fallback: Vec<Arc<Face>>,
}
impl TextFaces {
    pub fn face(&self, index: u8) -> &Arc<Face> {
        match index {
            0..=7 => embedded(index),
            8 => self.primary.as_ref().unwrap_or_else(|| embedded(4)),
            _ => self
                .fallback
                .get((index - 9) as usize)
                .unwrap_or_else(|| embedded(4)),
        }
    }
    pub fn select(&self, preferred: u8, c: char) -> (u8, usize) {
        if preferred == 4
            && let Some(f) = &self.primary
            && let Some(g) = f.glyph(c)
        {
            return (8, g);
        }
        if let Some(g) = self.face(preferred).glyph(c) {
            return (preferred, g);
        }
        // Keep a character available in the regular family when a bold
        // or italic variant has a narrower repertoire.
        if matches!(preferred,1..=3|5..=7) {
            return self.select(preferred & 4, c);
        }
        for (i, f) in self.fallback.iter().take(4).enumerate() {
            if let Some(g) = f.glyph(c) {
                return (9 + i as u8, g);
            }
        }
        (preferred, 0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn true_styles_are_distinct_and_have_full_repertoires() {
        for id in 0..8 {
            let f = embedded(id);
            assert_eq!(f.bold, id & 1 != 0, "{}", f.full_name);
            assert_eq!(f.italic, id & 2 != 0, "{}", f.full_name);
            for c in ['A', 'h', '0', '─', '→', '🔥', '🙂'] {
                assert!(f.glyph(c).is_some(), "{} {c}", f.full_name);
            }
            if id % 4 != 0 {
                let base = embedded(id & 4);
                assert_ne!(
                    f.path(f.glyph('h').unwrap()).0,
                    base.path(base.glyph('h').unwrap()).0
                );
            }
        }
    }
}
