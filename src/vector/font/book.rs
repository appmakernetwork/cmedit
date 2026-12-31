//! A document keeps only the faces it actually requests. Repeated family
//! declarations and failed lookups hit the same bounded table.
use super::Face;
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
pub(super) const WORD_FACES: usize = 24;
const BOOK_BYTES: usize = 48 * 1024 * 1024;
pub type Resolver<'a> = dyn Fn(&str, bool, bool) -> Option<Arc<Face>> + 'a;
/// Optional bounded character set for subsetting a large system font.
/// The provider can decline, for example when more text can arrive later.
pub(crate) type Letters<'a> = dyn Fn() -> Option<Arc<[char]>> + 'a;
pub(crate) type TextResolver<'a> = dyn Fn(&str, bool, bool, &Letters<'_>) -> Option<Arc<Face>> + 'a;
pub fn bundled(family: &str) -> Arc<Face> {
    bundled_face(family).load().expect("built-in TrueType font")
}

/// A cold face, a failed decode and a usable face are different states
/// for pointer tools. Querying readiness never starts a decode.
pub(crate) struct BundledFace {
    data: &'static [u8],
    loaded: OnceLock<Option<Arc<Face>>>,
}
impl BundledFace {
    pub(crate) const fn new(data: &'static [u8]) -> Self {
        Self {
            data,
            loaded: OnceLock::new(),
        }
    }
    pub(crate) fn load(&self) -> Option<Arc<Face>> {
        self.loaded
            .get_or_init(|| Face::parse(self.data.into(), 0).map(Arc::new))
            .clone()
    }
    pub(crate) fn ready(&self) -> Result<(), &'static str> {
        match self.loaded.get() {
            None => Err("Text font is still loading"),
            Some(None) => Err("No font available for picture labels"),
            Some(Some(_)) => Ok(()),
        }
    }
}
pub(crate) fn bundled_face(family: &str) -> &'static BundledFace {
    static FACES: [BundledFace; 3] = [
        BundledFace::new(include_bytes!("../../../assets/CMeDitFine-Regular.ttf")),
        BundledFace::new(include_bytes!("../../../assets/CMeDitMono-Regular.ttf")),
        BundledFace::new(include_bytes!("../../../assets/CMeDitSans-Regular.ttf")),
    ];
    let name = family.to_ascii_lowercase();
    let i = if name.contains("mono") || name.contains("courier") {
        1
    } else if name.contains("fine")
        || name.contains("serif") && !name.contains("sans")
        || name.contains("times")
    {
        0
    } else {
        2
    };
    &FACES[i]
}
pub struct Book<'a> {
    resolve: &'a Resolver<'a>,
    faces: Vec<Arc<Face>>,
    keys: HashMap<(String, bool, bool), u16>,
    ids: HashMap<usize, u16>,
    bytes: usize,
    substitute: bool,
    pub(crate) missing: bool,
}
impl<'a> Book<'a> {
    pub fn new(resolve: &'a Resolver<'a>) -> Self {
        Self {
            resolve,
            faces: vec![],
            keys: HashMap::new(),
            ids: HashMap::new(),
            bytes: 0,
            substitute: true,
            missing: false,
        }
    }
    pub(crate) fn word(resolve: &'a Resolver<'a>) -> Self {
        Self::provided(resolve)
    }
    pub(crate) fn provided(resolve: &'a Resolver<'a>) -> Self {
        Self {
            substitute: false,
            ..Self::new(resolve)
        }
    }
    pub fn select(&mut self, family: &str, bold: bool, italic: bool) -> u16 {
        let name = if family.len() > 512 {
            "sans-serif"
        } else {
            family.trim()
        };
        let key = (name.to_ascii_lowercase(), bold, italic);
        if let Some(id) = self.keys.get(&key) {
            return *id;
        }
        let (keys, faces) = if self.substitute {
            (4096, 4096)
        } else {
            (256, WORD_FACES)
        };
        if self.keys.len() >= keys || self.faces.len() >= faces || self.bytes >= BOOK_BYTES {
            return 0;
        }
        let face = (self.resolve)(name, bold, italic).unwrap_or_else(|| {
            self.missing = true;
            if self.substitute {
                bundled(name)
            } else {
                Face::missing()
            }
        });
        // Check the incoming face too. One collection can otherwise take
        // the book far over budget. Aliases do not add any font data.
        let ptr = Arc::as_ptr(&face) as usize;
        let id = if let Some(&id) = self.ids.get(&ptr) {
            id
        } else if face.bytes() > BOOK_BYTES - self.bytes {
            self.missing = true;
            0
        } else {
            let id = self.faces.len() as u16;
            self.bytes += face.bytes();
            self.faces.push(face);
            self.ids.insert(ptr, id);
            id
        };
        self.keys.insert(key, id);
        id
    }
    pub fn get(&self, id: u16) -> &Face {
        &self.faces[id as usize]
    }
    pub fn shared(&self, id: u16) -> Arc<Face> {
        self.faces[id as usize].clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_face_cannot_overshoot_the_book_allowance() {
        let resolve = |name: &str, _, _| Some(bundled(name));
        let mut book = Book::provided(&resolve);
        book.select("sans-serif", false, false);
        let mono = book.select("monospace", false, false);
        book.bytes = BOOK_BYTES - 1;
        assert_eq!(book.select("mono", false, false), mono);
        assert!(!book.missing);
        assert_eq!(book.select("serif", false, false), 0);
        assert!(book.missing);
        assert_eq!(book.bytes, BOOK_BYTES - 1);
        assert_eq!(book.faces.len(), 2);
    }
}
