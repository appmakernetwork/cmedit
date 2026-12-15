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
    static FACES: [OnceLock<Arc<Face>>; 3] = [const { OnceLock::new() }; 3];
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
    FACES[i]
        .get_or_init(|| {
            let data: &[u8] = match i {
                0 => include_bytes!("../../../assets/CMeDitFine-Regular.ttf"),
                1 => include_bytes!("../../../assets/CMeDitMono-Regular.ttf"),
                _ => include_bytes!("../../../assets/CMeDitSans-Regular.ttf"),
            };
            Arc::new(Face::parse(data.into(), 0).expect("built-in TrueType font"))
        })
        .clone()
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
