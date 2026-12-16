//! A document keeps only the faces it actually requests. Repeated family
//! declarations and failed lookups hit the same bounded table.
use super::Face;
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
pub(super) const MAX_FACES: usize = 32;
pub type Resolver<'a> = dyn Fn(&str, bool, bool) -> Option<Arc<Face>> + 'a;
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
    keys: HashMap<(String, bool, bool), u8>,
    bytes: usize,
}
impl<'a> Book<'a> {
    pub fn new(resolve: &'a Resolver<'a>) -> Self {
        Self {
            resolve,
            faces: vec![],
            keys: HashMap::new(),
            bytes: 0,
        }
    }
    pub fn select(&mut self, family: &str, bold: bool, italic: bool) -> u8 {
        let name = if family.len() > 512 {
            "sans-serif"
        } else {
            family.trim()
        };
        let key = (name.to_ascii_lowercase(), bold, italic);
        if let Some(id) = self.keys.get(&key) {
            return *id;
        }
        if self.keys.len() >= 64 || self.faces.len() >= MAX_FACES || self.bytes >= 48 * 1024 * 1024
        {
            return 0;
        }
        let face = (self.resolve)(name, bold, italic).unwrap_or_else(|| bundled(name));
        let id = if let Some(i) = self.faces.iter().position(|f| Arc::ptr_eq(f, &face)) {
            i as u8
        } else {
            let i = self.faces.len() as u8;
            self.bytes += face.bytes();
            self.faces.push(face);
            i
        };
        self.keys.insert(key, id);
        id
    }
    pub fn get(&self, id: u8) -> &Face {
        &self.faces[id as usize]
    }
    pub fn shared(&self, id: u8) -> Arc<Face> {
        self.faces[id as usize].clone()
    }
}
