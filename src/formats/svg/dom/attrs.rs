//! A short start tag usually borrows every value. Index its fields in
//! the source so a drawing made of small shapes needs no heap allocation
//! for each list of attributes. Longer or escaped attributes use the
//! full representation, including the original borrowed values.
use super::Attribute;

const N: usize = 6;

#[derive(Default, Debug, Copy, Clone)]
struct Span {
    start: u8,
    end: u8,
    name: u8,
    value: u8,
}
impl Span {
    fn token(self, src: &str) -> &str {
        &src[self.start as usize..self.end as usize]
    }
    fn pair(self, src: &str) -> (&str, &str) {
        let t = self.token(src);
        (&t[..self.name as usize], &t[self.value as usize..])
    }
}

#[derive(Debug, Default)]
pub(super) struct Short<'a> {
    src: &'a str,
    spans: [Span; N],
    count: u8,
}
impl<'a> Short<'a> {
    pub(super) fn new(src: &'a str) -> Option<Self> {
        (src.len() <= 255).then_some(Self {
            src,
            ..Self::default()
        })
    }
    pub(super) fn push(&mut self, token: &'a str, name: usize, value: usize) -> bool {
        let Some(slot) = self.spans.get_mut(self.count as usize) else {
            return false;
        };
        // The XML tokenizer returns a subslice of this tag, including
        // the single name token used for an unvalued attribute.
        let start = token.as_ptr().addr() - self.src.as_ptr().addr();
        let end = start + token.len();
        debug_assert!(end <= self.src.len() && name <= value && value <= token.len());
        *slot = Span {
            start: start as u8,
            end: end as u8,
            name: name as u8,
            value: value as u8,
        };
        self.count += 1;
        true
    }
    fn fields(&self) -> &[Span] {
        &self.spans[..self.count as usize]
    }
    pub(super) fn expand(&self) -> Vec<Attribute<'a>> {
        self.fields()
            .iter()
            .map(|s| Attribute::Raw(s.token(self.src), s.name as u16, s.value as u32))
            .collect()
    }
}

#[derive(Default, Debug)]
pub(super) enum Fields<'a> {
    #[default]
    Empty,
    Short(Short<'a>),
    Full(Box<[Attribute<'a>]>),
    Text(Box<str>),
}
impl<'a> Fields<'a> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Full(attrs) => attrs.len(),
            Self::Short(tag) => tag.count as usize,
            _ => 0,
        }
    }
    #[inline]
    pub(super) fn get(&self, k: &str) -> Option<&str> {
        match self {
            Self::Short(tag) => tag
                .fields()
                .iter()
                .rev()
                .find(|s| {
                    s.name as usize == k.len()
                        && &tag.src.as_bytes()[s.start as usize..s.start as usize + k.len()]
                            == k.as_bytes()
                })
                .map(|s| s.pair(tag.src).1),
            Self::Full(attrs) => attrs.iter().rev().find(|a| a.named(k)).map(|a| a.pair().1),
            _ => None,
        }
    }
    #[inline]
    pub(super) fn each<'s>(&'s self, mut add: impl FnMut(&'s str, &'s str)) {
        match self {
            Self::Short(tag) => {
                for span in tag.fields() {
                    let (k, v) = span.pair(tag.src);
                    add(k, v)
                }
            }
            Self::Full(attrs) => {
                for field in attrs {
                    let (k, v) = field.pair();
                    add(k, v)
                }
            }
            _ => {}
        }
    }
    pub(super) fn expand(self) -> Vec<Attribute<'a>> {
        match self {
            Self::Short(tag) => tag.expand(),
            Self::Full(fields) => fields.into_vec(),
            _ => vec![],
        }
    }
}
