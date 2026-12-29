//! Objects are scanned in physical order. Later definitions win even when
//! a previous version lives inside an object stream. Stream bytes always
//! stay out of the tokeniser, and cross-reference offsets are not trusted.
use super::{Lexer, MAX_FILE, MAX_PAGES, Result, number, objects, string_bytes};
use crate::vector::{Matrix, Rect};
use std::{
    collections::{BTreeMap, HashSet},
    ops::Range,
    sync::Arc,
};
pub(super) type Dict = BTreeMap<String, Value>;
#[derive(Clone, Debug, Default)]
pub(super) enum Value {
    #[default]
    Null,
    Bool(bool),
    Num(f32),
    Name(Arc<str>),
    String(Arc<[u8]>),
    Array(Arc<[Value]>),
    Dict(Arc<Dict>),
    Ref(usize),
}
impl Value {
    pub fn name(&self) -> &str {
        if let Self::Name(v) = self { v } else { "" }
    }
    pub fn id(&self) -> Option<usize> {
        if let Self::Ref(r) = self {
            Some(*r)
        } else {
            None
        }
    }
    pub fn num(&self) -> Option<f32> {
        if let Self::Num(v) = self {
            Some(*v)
        } else {
            None
        }
    }
    pub fn int(&self) -> Option<usize> {
        self.num()
            .filter(|v| *v >= 0. && *v <= i32::MAX as f32)
            .map(|v| v as usize)
    }
    pub fn flag(&self) -> bool {
        matches!(self, Self::Bool(true))
    }
    pub fn bytes(&self) -> &[u8] {
        if let Self::String(v) = self { v } else { &[] }
    }
    pub fn get(&self, key: &str) -> &Self {
        if let Self::Dict(d) = self
            && let Some(v) = d.get(key)
        {
            v
        } else {
            &Self::Null
        }
    }
    pub fn array(&self) -> &[Self] {
        if let Self::Array(a) = self { a } else { &[] }
    }
    pub fn at(&self, i: usize) -> &Self {
        self.array().get(i).unwrap_or(&Self::Null)
    }
    pub fn nums<const N: usize>(&self) -> Option<[f32; N]> {
        let s = self.array();
        if s.len() < N {
            return None;
        }
        let mut a = [0.; N];
        for (v, x) in a.iter_mut().zip(s) {
            *v = x.num()?
        }
        Some(a)
    }
    pub fn rect(&self) -> Option<Rect> {
        let [x, y, a, b] = self.nums()?;
        let r = Rect::new(x.min(a), y.min(b), (x - a).abs(), (y - b).abs());
        (r.w > 0. && r.h > 0. && r.w.is_finite() && r.h.is_finite()).then_some(r)
    }
    pub fn matrix(&self) -> Matrix {
        self.nums().map(Matrix::new).unwrap_or_default()
    }
}
pub(super) fn name(s: &[u8]) -> String {
    let mut s = s.strip_prefix(b"/").unwrap_or(s);
    s = &s[..s.len().min(1024)];
    if !s.contains(&b'#') {
        return String::from_utf8_lossy(s).into_owned();
    }
    let mut out = Vec::with_capacity(s.len());
    while let Some((&c, rest)) = s.split_first() {
        if c == b'#'
            && rest.len() >= 2
            && let (Some(a), Some(b)) = (
                (rest[0] as char).to_digit(16),
                (rest[1] as char).to_digit(16),
            )
        {
            out.push((a * 16 + b) as u8);
            s = &rest[2..]
        } else {
            out.push(c);
            s = rest
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
impl<'a> Lexer<'a> {
    pub(super) fn value(
        &mut self,
        token: &'a [u8],
        budget: &mut usize,
        depth: usize,
        refs: bool,
    ) -> Option<Value> {
        if depth > 48 {
            return None;
        }
        let cost = 1 + token.len() / 128;
        if *budget < cost {
            *budget = 0;
            return None;
        }
        *budget -= cost;
        Some(match token {
            b"<<" => {
                let mut dict = Dict::new();
                loop {
                    let k = self.next()?;
                    if k == b">>" {
                        break;
                    }
                    // Some producers leave a single unmatched '>' after
                    // the preceding value. A lone delimiter is never a key.
                    if k == b">" && !dict.is_empty() {
                        *budget = budget.checked_sub(1)?;
                        continue;
                    }
                    if !k.starts_with(b"/") || dict.len() >= 16384 {
                        return None;
                    }
                    let v = self.next()?;
                    dict.insert(name(k), self.value(v, budget, depth + 1, refs)?);
                }
                Value::Dict(Arc::new(dict))
            }
            b"[" => {
                let mut items = vec![];
                loop {
                    let next = self.next()?;
                    if next == b"]" {
                        break;
                    }
                    if items.len() >= 500_000 {
                        return None;
                    }
                    items.push(self.value(next, budget, depth + 1, refs)?)
                }
                Value::Array(items.into())
            }
            b"true" => Value::Bool(true),
            b"false" => Value::Bool(false),
            b"null" => Value::Null,
            [b'/', ..] => Value::Name(name(token).into()),
            [b'(' | b'<', ..] => Value::String(string_bytes(token).into()),
            _ => {
                if refs
                    && token.len() <= 12
                    && let Some(id) = number::<usize>(token)
                {
                    let save = self.at;
                    if self.next().and_then(number::<u32>).is_some() && self.next() == Some(b"R") {
                        return Some(Value::Ref(id));
                    }
                    self.at = save;
                }
                if token.len() > 64 {
                    return None;
                }
                Value::Num(number::<f32>(token).filter(|v| v.is_finite())?)
            }
        })
    }
}
fn parse(s: &[u8], budget: &mut usize) -> Value {
    let mut lex = Lexer::new(s);
    lex.next()
        .and_then(|token| lex.value(token, budget, 0, true))
        .unwrap_or_default()
}
pub(super) struct Entry {
    pub value: Value,
    stream: Option<Range<usize>>,
    pos: usize,
}
#[derive(Clone)]
pub(super) struct Page {
    pub id: usize,
    pub resources: Value,
    pub size: Rect,
    pub to_scene: Matrix,
}
pub struct Pdf {
    data: Vec<u8>,
    entries: BTreeMap<usize, Entry>,
    pub(super) pages: Vec<Page>,
    pub(super) hidden: HashSet<usize>,
}
impl Pdf {
    #[cfg(test)]
    pub(crate) fn source_lease(&self) -> Option<std::sync::Weak<str>> {
        // The catalog type name is owned by the parsed object table.
        self.entries
            .values()
            .find_map(|entry| match entry.value.get("Type") {
                Value::Name(name) if &**name == "Catalog" => Some(Arc::downgrade(name)),
                _ => None,
            })
    }
    pub fn len(&self) -> usize {
        self.pages.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
    pub fn size(&self, n: usize) -> Option<Rect> {
        self.pages.get(n).map(|p| p.size)
    }
    pub(super) fn image_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries
            .iter()
            .filter_map(|(&id, obj)| (obj.value.get("Subtype").name() == "Image").then_some(id))
    }
    pub(super) fn lookup(&self, id: usize) -> &Value {
        self.entries.get(&id).map_or(&Value::Null, |e| &e.value)
    }
    pub(super) fn resolve<'a>(&'a self, mut v: &'a Value) -> &'a Value {
        for _ in 0..16 {
            if let Value::Ref(id) = v {
                v = self.lookup(*id)
            } else {
                return v;
            }
        }
        &Value::Null
    }
    pub(super) fn field<'a>(&'a self, o: &'a Value, k: &str) -> &'a Value {
        self.resolve(self.resolve(o).get(k))
    }
    pub(super) fn raw(&self, id: usize) -> Option<&[u8]> {
        let e = self.entries.get(&id)?;
        let raw = self.data.get(e.stream.clone()?)?;
        // An indirect Length is not available during the initial scan.
        // The fallback range includes the EOL before endstream. Trim it
        // only when the resolved length confirms where the data ends.
        if let Some(n) = self.field(&e.value, "Length").int()
            && n <= raw.len()
            && raw.len() - n <= 16
            && raw[n..].iter().all(|b| super::white(*b))
        {
            return Some(&raw[..n]);
        }
        Some(raw)
    }
    pub(super) fn stream<'a>(
        &'a self,
        id: usize,
        budget: &mut usize,
    ) -> Result<std::borrow::Cow<'a, [u8]>> {
        let data = self.raw(id).ok_or("Missing PDF stream")?;
        super::stream::decode(self, self.lookup(id), data, budget, false, &|| false)
    }
    pub fn open(data: Vec<u8>) -> Result<Self> {
        Self::open_checked(data, &|| false)
    }
    pub fn open_checked(data: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Self> {
        if data.len() > MAX_FILE || !super::sniff(&data) {
            return Err("Not a supported PDF");
        }
        let raw = objects(&data, stop)?;
        let mut entries = BTreeMap::new();
        let mut budget = 2_000_000usize;
        let mut compressed = vec![];
        for (id, obj) in raw {
            if stop() {
                return Err("Cancelled");
            }
            let pos = obj.dict.as_ptr() as usize - data.as_ptr() as usize;
            let stream = obj.stream.map(|s| {
                let start = s.as_ptr() as usize - data.as_ptr() as usize;
                start..start + s.len()
            });
            let value = parse(obj.dict, &mut budget);
            if budget == 0 {
                return Err("PDF object limit");
            }
            if value.get("Type").name() == "ObjStm" {
                compressed.push(id)
            }
            entries.insert(id, Entry { value, stream, pos });
        }
        let mut file = Self {
            data,
            entries,
            pages: vec![],
            hidden: HashSet::new(),
        };
        let mut decoded = 128 * 1024 * 1024;
        for id in compressed {
            if stop() {
                return Err("Cancelled");
            }
            let obj = file.lookup(id);
            let n = file.field(obj, "N").int().unwrap_or(0).min(100_000);
            let Some(first) = file.field(obj, "First").int() else {
                continue;
            };
            let pos = file.entries[&id].pos;
            let Ok(bytes) = file.stream(id, &mut decoded) else {
                continue;
            };
            let Some((head, body)) = bytes.split_at_checked(first) else {
                continue;
            };
            let mut header = Lexer::new(head);
            let offsets: Vec<(usize, usize)> = (0..n)
                .map_while(|_| Some((number(header.next()?)?, number(header.next()?)?)))
                .collect();
            let mut extra = vec![];
            for (i, &(key, start)) in offsets.iter().enumerate() {
                let end = offsets.get(i + 1).map_or(body.len(), |o| o.1);
                if let Some(src) = body.get(start..end)
                    && file.entries.get(&key).is_none_or(|e| e.pos < pos)
                {
                    if src.len() > decoded {
                        return Err("PDF object stream limit");
                    }
                    decoded -= src.len();
                    extra.push((
                        key,
                        Entry {
                            value: parse(src, &mut budget),
                            pos,
                            stream: None,
                        },
                    ));
                }
                if budget == 0 || file.entries.len() + extra.len() > 200_000 {
                    return Err("PDF object limit");
                }
            }
            file.entries.extend(extra)
        }
        file.page_tree()?;
        Ok(file)
    }
    fn page_tree(&mut self) -> Result<()> {
        let catalog = self
            .entries
            .values()
            .filter(|e| e.value.get("Type").name() == "Catalog")
            .max_by_key(|e| e.pos)
            .map(|e| e.value.clone())
            .unwrap_or_default();
        let oc = self.field(&catalog, "OCProperties");
        let default = self.field(oc, "D");
        self.hidden = self
            .field(default, "OFF")
            .array()
            .iter()
            .filter_map(Value::id)
            .collect();
        let mut stack: Vec<_> = catalog.get("Pages").id().into_iter().collect();
        let mut seen = HashSet::new();
        let mut ids = vec![];
        while let Some(id) = stack.pop() {
            if ids.len() >= MAX_PAGES || seen.len() >= 100_000 {
                break;
            }
            if !seen.insert(id) {
                continue;
            }
            let obj = self.lookup(id);
            if obj.get("Type").name() == "Page" {
                ids.push(id)
            } else {
                stack.extend(
                    self.field(obj, "Kids")
                        .array()
                        .iter()
                        .rev()
                        .filter_map(Value::id)
                        .take(100_000usize.saturating_sub(stack.len())),
                )
            }
        }
        if ids.is_empty() {
            ids = self
                .entries
                .iter()
                .filter(|(_, e)| e.value.get("Type").name() == "Page")
                .map(|(&i, _)| i)
                .take(MAX_PAGES)
                .collect()
        }
        for id in ids {
            let mut entry = self.lookup(id);
            let (mut media, mut crop, mut angle, mut resources) = (None, None, None, None);
            let scale = self
                .field(entry, "UserUnit")
                .num()
                .unwrap_or(1.)
                .clamp(0.01, 75000.);
            for _ in 0..48 {
                media = media.or_else(|| self.field(entry, "MediaBox").rect());
                crop = crop.or_else(|| self.field(entry, "CropBox").rect());
                angle = angle.or_else(|| self.field(entry, "Rotate").num());
                if resources.is_none() && !matches!(entry.get("Resources"), Value::Null) {
                    resources = Some(entry.get("Resources").clone())
                }
                let Some(p) = entry.get("Parent").id() else {
                    break;
                };
                entry = self.lookup(p);
            }
            let mut area = media.or(crop).unwrap_or(Rect::new(0., 0., 612., 792.));
            if let Some(r) = crop {
                let clip = r.intersection(area);
                if clip.w > 0. && clip.h > 0. {
                    area = clip
                }
            }
            let (w, h) = (area.w, area.h);
            let (width, height, m) = match (angle.unwrap_or(0.) as i32).rem_euclid(360) {
                90 => (h, w, Matrix(0., 1., 1., 0., 0., 0.)),
                180 => (w, h, Matrix(-1., 0., 0., 1., w, 0.)),
                270 => (h, w, Matrix(0., -1., -1., 0., h, w)),
                _ => (w, h, Matrix(1., 0., 0., -1., 0., h)),
            };
            let to_scene = Matrix::scale(scale, scale) * m * Matrix::translate(-area.x, -area.y);
            let size = Rect::new(0., 0., width * scale, height * scale);
            if !to_scene.valid() || size.w > 1e8 || size.h > 1e8 || size.w < 0.01 || size.h < 0.01 {
                return Err("Invalid PDF page box");
            }
            self.pages.push(Page {
                id,
                resources: resources.unwrap_or_default(),
                size,
                to_scene,
            });
        }
        if self.pages.is_empty() {
            return Err("No readable PDF page tree");
        }
        Ok(())
    }
    pub(super) fn contents(&self, n: usize) -> Vec<usize> {
        let page = self.lookup(self.pages[n].id);
        let value = page.get("Contents");
        if let Value::Array(items) = self.resolve(value) {
            items.iter().filter_map(Value::id).take(16384).collect()
        } else {
            value.id().into_iter().collect()
        }
    }
}
