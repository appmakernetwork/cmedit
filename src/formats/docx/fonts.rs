//! Choose a run face before paragraph measurement. Retain the source
//! spelling and coalesce equal faces, so drawing and selection share the
//! same boundaries. A font book bounds both lookup work and retained data.
use super::{
    lines::breaks,
    model::{Font, Format, Inline, Run},
    node::Element,
    style::{Sheet, key},
};
use std::sync::Arc;

#[derive(Default, Clone, PartialEq)]
pub struct Slots {
    high: Option<Arc<str>>,
    pub(super) east: Option<Arc<str>>,
    complex: Option<Arc<str>>,
    hint: u8,
}
impl Slots {
    pub fn update(fmt: &mut Format, e: &Element<'_>, theme: &super::style::Theme) {
        let (major, minor) = (&theme.major, &theme.minor);
        let mut slots = fmt.slots.as_deref().cloned().unwrap_or_default();
        let apply = |name: &str, theme: &str, slot: &mut Option<Arc<str>>| {
            let value = e.attr(name);
            let theme = e.attr(theme);
            if theme.starts_with("major") {
                *slot = Some(major.clone());
            } else if theme.starts_with("minor") {
                *slot = Some(minor.clone());
            } else if !value.is_empty() {
                *slot = Some(key(&value));
            }
        };
        apply("hAnsi", "hAnsiTheme", &mut slots.high);
        apply("eastAsia", "eastAsiaTheme", &mut slots.east);
        let ea = e.attr("eastAsiaTheme");
        if !ea.is_empty()
            && let Some(name) = theme
                .east
                .get(usize::from(ea.starts_with("minor")))
                .filter(|s| !s.is_empty())
        {
            slots.east = Some(name.clone());
        }
        apply("cs", "cstheme", &mut slots.complex);
        match e.attr("hint").as_ref() {
            "eastAsia" => slots.hint = 2,
            "cs" => slots.hint = 3,
            "default" => slots.hint = 1,
            _ => (),
        }
        fmt.slots = (slots != Self::default()).then(|| Arc::new(slots));
    }
    fn index(&self, c: char) -> usize {
        match c as u32 {
            0..=127 => 0,
            0x590..=0x109f | 0x1780..=0x17ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefe => 3,
            _ if breaks::east_asian(c) => 2,
            0xa1
            | 0xa4
            | 0xa7
            | 0xa8
            | 0xaa
            | 0xad
            | 0xaf..=0xb4
            | 0xb6..=0xba
            | 0xbc..=0xbf
            | 0xd7
            | 0xf7
            | 0x2b0..=0x4ff
            | 0x2000..=0x27bf
            | 0xe000..=0xf8ff
            | 0xfb00..=0xfb1c => self.hint.max(1) as usize,
            _ => 1,
        }
    }
    fn name(&self, index: usize) -> Option<&Arc<str>> {
        match index {
            1 => self.high.as_ref(),
            2 => self.east.as_ref(),
            3 => self.complex.as_ref(),
            _ => None,
        }
    }
}
struct Chain {
    primary: Arc<Font>,
    tried: u8,
    alternatives: Vec<Arc<Font>>,
}
impl Chain {
    fn new(primary: Arc<Font>) -> Self {
        Self {
            primary,
            tried: 0,
            alternatives: vec![],
        }
    }
    fn find(&mut self, sheet: &mut Sheet<'_>, c: char) -> Option<Arc<Font>> {
        if self.primary.face.glyph(c).is_some() {
            return Some(self.primary.clone());
        }
        let (bit, preferred) = match c as u32 {
            0xf000..=0xf0ff => (4, "Noto Sans Symbols 2"),
            0x2190..=0x23ff | 0x27c0..=0x27ef | 0x2900..=0x2bff | 0x1d400..=0x1d7ff => {
                (8, "Cambria Math")
            }
            0..=0x52f | 0x1e00..=0x218f => (1, "sans-serif"),
            _ if breaks::east_asian(c) => (2, "Noto Sans CJK SC"),
            _ => (16, "DejaVu Sans"),
        };
        if self.tried & bit == 0 {
            self.tried |= bit;
            let fmt = &self.primary.fmt;
            let names = [
                preferred,
                if bit == 2 { "" } else { "sans-serif" },
                "Noto Sans Symbols 2",
                "DejaVu Sans",
            ];
            let count = if self.primary.face.count > 0 {
                names.len()
            } else {
                usize::from(bit != 1)
            };
            for name in &names[..count] {
                let i = sheet.book.select(name, fmt.style.bold, fmt.style.italic);
                let face = sheet.book.shared(i);
                if face.count != 0
                    && !Arc::ptr_eq(&face, &self.primary.face)
                    && !self
                        .alternatives
                        .iter()
                        .any(|f| Arc::ptr_eq(&face, &f.face))
                {
                    self.alternatives.push(Arc::new(Font {
                        face,
                        fmt: fmt.clone(),
                    }));
                }
            }
        }
        self.alternatives
            .iter()
            .find(|f| f.face.glyph(c).is_some())
            .cloned()
    }
    fn choose(
        &mut self,
        sheet: &mut Sheet<'_>,
        c: char,
        previous: Option<&Arc<Font>>,
    ) -> Arc<Font> {
        if breaks::extends(c)
            && let Some(previous) = previous
        {
            if previous.face.glyph(c).is_some() {
                return previous.clone();
            }
            return self.find(sheet, c).unwrap_or_else(|| previous.clone());
        }
        if let Some(symbols) = self.primary.fmt.symbols {
            if ('\u{f020}'..='\u{f0ff}').contains(&c) && self.primary.face.glyph(c).is_some() {
                return self.primary.clone();
            }
            for candidate in symbols.candidates(c) {
                if let Some(f) = self.find(sheet, candidate) {
                    return f;
                }
            }
        }
        self.find(sheet, c).unwrap_or_else(|| self.primary.clone())
    }
}
impl Sheet<'_> {
    /// Do not request a run's ASCII font if all of its text names a
    /// different slot. Keep the original formatting on the resolved run.
    pub(super) fn text_font(&mut self, fmt: Format, run: &Element<'_>) -> Arc<Font> {
        let slots = fmt.slots.as_deref();
        if slots.is_none_or(|s| s.east.is_none())
            && run
                .children
                .iter()
                .any(|n| n.name == "t" && !n.text.is_empty())
            && run
                .children
                .iter()
                .all(|n| n.name == "rPr" || n.name == "t" && n.text.chars().all(breaks::east_asian))
        {
            use crate::vector::font::family::{cjk, normalize};
            // Give the resolver the script as well as the original family.
            // Explicit Asian faces, slot choices and embedded fonts win.
            if fmt.family.len() <= 480
                && cjk(&normalize(&fmt.family)).is_none()
                && !self.embedded.contains_key(&(
                    fmt.family.to_ascii_lowercase(),
                    fmt.style.bold,
                    fmt.style.italic,
                ))
            {
                let name = format!("Noto Sans CJK, {}", fmt.family);
                let id = self.book.select(&name, fmt.style.bold, fmt.style.italic);
                if self.book.get(id).count > 0 {
                    return Arc::new(Font {
                        face: self.book.shared(id),
                        fmt,
                    });
                }
            }
        }
        if let Some(slots) = slots {
            let mut slot = None;
            for n in &run.children {
                if n.name == "rPr" {
                    continue;
                }
                if n.name != "t" {
                    return self.font(fmt);
                }
                for c in n.text.chars() {
                    let i = slots.index(c);
                    if i == 0 || slot.is_some_and(|j| j != i) {
                        return self.font(fmt);
                    }
                    slot = Some(i);
                }
            }
            if let Some(family) = slot.and_then(|i| slots.name(i))
                && family != &fmt.family
            {
                let font = self.font(Format {
                    family: family.clone(),
                    ..fmt.clone()
                });
                return Arc::new(Font {
                    face: font.face.clone(),
                    fmt: Format {
                        symbols: font.fmt.symbols,
                        ..fmt
                    },
                });
            }
        }
        self.font(fmt)
    }
    /// Route each bounded text chunk once. No new runs or string copies
    /// in the single-face case. Charge split runs before retaining them.
    pub(super) fn itemize(
        &mut self,
        runs: &mut Vec<Run>,
        spent: &mut usize,
        stop: &dyn Fn() -> bool,
    ) -> super::Result<()> {
        let old = std::mem::take(runs);
        runs.reserve(old.len());
        for run in old {
            let Inline::Text(text) = &run.content else {
                runs.push(run);
                continue;
            };
            if stop() {
                return Err("Cancelled");
            }
            let mut chains: [Option<Chain>; 4] = Default::default();
            chains[0] = Some(Chain::new(run.font.clone()));
            let slots = run.font.fmt.slots.as_deref();
            let mut start = 0;
            let mut current = run.font.clone();
            let mut base: Option<Arc<Font>> = None;
            for (offset, c) in text.char_indices() {
                let id = if c.is_ascii() {
                    0
                } else {
                    slots.map_or(0, |s| s.index(c))
                };
                let chain = chains[id].get_or_insert_with(|| {
                    let f = if let Some(family) = slots.and_then(|s| s.name(id))
                        && family != &run.font.fmt.family
                    {
                        self.font(Format {
                            family: family.clone(),
                            ..run.font.fmt.clone()
                        })
                    } else {
                        run.font.clone()
                    };
                    Chain::new(f)
                });
                let next = chain.choose(self, c, base.as_ref());
                if !breaks::extends(c) {
                    base = Some(next.clone());
                }
                if Arc::ptr_eq(&current, &next)
                    || (Arc::ptr_eq(&current.face, &next.face)
                        && current.fmt.symbols == next.fmt.symbols)
                {
                    continue;
                }
                if offset > start {
                    *spent = spent.saturating_add(256);
                    if *spent > 128 * 1024 * 1024 {
                        return Err("DOCX model limit");
                    }
                    runs.push(Run {
                        font: current,
                        content: Inline::Text(text[start..offset].into()),
                    });
                }
                start = offset;
                current = next;
            }
            runs.push(if start == 0 {
                Run {
                    font: current,
                    ..run
                }
            } else {
                Run {
                    font: current,
                    content: Inline::Text(text[start..].into()),
                }
            });
        }
        Ok(())
    }
}
