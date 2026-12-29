//! Spacing is determined by the mathematical atoms on either side of a
//! boundary. A sign at the start of a row or after a relation is unary.
use super::{Composer, E, MathBox, grid, pt};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    level: u8, // display, inline, script, scriptscript
    pub cramped: bool,
}
impl Style {
    pub fn new(display: bool) -> Self {
        Self {
            level: u8::from(!display),
            cramped: false,
        }
    }
    pub fn display(self) -> bool {
        self.level == 0
    }
    pub fn cramp(self) -> Self {
        Self {
            cramped: true,
            ..self
        }
    }
    pub fn scripts(self) -> Self {
        Self {
            level: (self.level + 1).clamp(2, 3),
            ..self
        }
    }
    pub fn smaller(self) -> Self {
        Self {
            level: (self.level + 1).min(3),
            ..self
        }
    }
    pub fn cell(self) -> Self {
        Self {
            level: self.level.max(1),
            ..self
        }
    }
    pub fn em(self, base: f32) -> f32 {
        let factor = match self.level {
            2 => 0.70,
            3 => 0.50,
            _ => 1.,
        };
        (2. * base * factor).round_ties_even().max(2.) / 2.
    }
    pub fn superscript(self, em: f32) -> f32 {
        super::quant(
            em * if self.cramped {
                0.289
            } else if self.display() {
                0.413
            } else {
                0.363
            },
        )
    }
    pub fn script_size(self) -> bool {
        self.level >= 2
    }
}

/// Integer division on the same sub-twip grid as paragraph text.
pub(super) fn portion(em: f32, n: i64, d: i64) -> f32 {
    pt((grid(em) * n).div_euclid(d))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Class {
    #[default]
    Ord,
    Operator,
    Binary,
    Relation,
    Open,
    Close,
    Punct,
    Inner,
    Literal,
}
use Class::*;
impl Class {
    pub(super) fn of(c: char) -> Self {
        if "+-−±∓×÷·⋅∗∘∙⊕⊖⊗⊘⊙∧∨∩∪∖△▽†‡⨿".contains(c) {
            Binary
        } else if "=<>≤≥≠≈≡≢∼≃≅∝≪≫∈∉∋⊂⊃⊆⊇⊄⊅≺≻⪯⪰⊥∥⊢⊣⊨∣→←↔⇒⇐⇔↦⟶⟵⟷⟹⟸⟺≔≕≜:".contains(c)
        {
            Relation
        } else if "([{⟨〈⌈⌊⟦⟪".contains(c) {
            Open
        } else if ")]}⟩〉⌉⌋⟧⟫".contains(c) {
            Close
        } else if ",;".contains(c) {
            Punct
        } else if "∑∏∐∫∬∭∮∯∰⋃⋂⋁⋀⨁⨂⨀".contains(c) {
            Operator
        } else {
            Ord
        }
    }
    fn space(self, right: Self, style: Style, em: f32) -> f32 {
        match (self, right) {
            (Ord | Close | Inner, Operator) | (Operator, Ord | Operator) => portion(em, 1, 6),
            (Literal, _) | (_, Literal) => 0.,
            _ if style.script_size() => 0.,
            (Ord | Close | Inner, Binary) | (Binary, Ord | Operator | Open | Inner) => {
                portion(em, 2, 9)
            }
            (Ord | Operator | Close | Inner, Relation)
            | (Relation, Ord | Operator | Open | Inner) => portion(em, 5, 18),
            (Ord | Operator | Close, Inner)
            | (Punct, Ord | Operator | Relation | Open | Close | Punct | Inner)
            | (Inner, Ord | Open | Punct | Inner) => portion(em, 1, 6),
            _ => 0.,
        }
    }
}
impl MathBox {
    pub(super) fn atom(mut self, kind: Class) -> Self {
        self.first = kind;
        self.last = kind;
        self
    }
}

pub(super) fn pack(mut atoms: Vec<MathBox>, style: Style, em: f32) -> MathBox {
    let mut prev = None;
    for i in 0..atoms.len() {
        if atoms[i].first == Binary
            && atoms[i].last == Binary
            && (matches!(
                prev,
                None | Some(Binary | Operator | Relation | Open | Punct)
            ) || matches!(
                atoms.get(i + 1).map(|b| b.first),
                None | Some(Relation | Close | Punct)
            ))
        {
            atoms[i].first = Ord;
            atoms[i].last = Ord;
        }
        prev = Some(atoms[i].last);
    }
    let mut atoms = atoms.into_iter();
    let Some(mut out) = atoms.next() else {
        return MathBox::default();
    };
    for next in atoms {
        out.width += out.last.space(next.first, style, em);
        out.single = false;
        out.last = next.last;
        out.italic_end = next.italic_end;
        out.append(next);
    }
    out
}

impl Composer<'_, '_> {
    /// Keep adjacent ordinary symbols together so pair kerning survives,
    /// while exposing operators even in the middle of an OOXML text run.
    pub(super) fn atoms(&mut self, run: &E<'_>, em: f32, out: &mut Vec<MathBox>) {
        let props = run.all("rPr").find(|p| p.ns != super::node::Ns::Word);
        let literal = run.ns == super::node::Ns::Word
            || props.is_some_and(|p| p.flag("nor") == Some(true) || p.flag("lit") == Some(true));
        let mut marker = props
            .is_some_and(|p| p.flag("aln") == Some(true))
            .then_some(out.len());
        let mut remaining = super::MAX_RUN;
        for node in run.all("t") {
            if self.left == 0 {
                break;
            }
            let room = remaining.min(self.chars);
            let end = node
                .text
                .char_indices()
                .nth(room)
                .map_or(node.text.len(), |(i, _)| i);
            if end < node.text.len() {
                if self.chars <= remaining {
                    self.sheet.warn("equation text capped");
                    if self.glyphs <= room {
                        self.sheet.warn("equation glyph budget reached");
                    }
                } else {
                    self.sheet.warn("math run text capped");
                }
            }
            let text = &node.text[..end];
            let count = text.chars().count();
            remaining -= count;
            self.chars -= count;
            if text.is_empty() {
                continue;
            }
            if literal {
                out.push(self.text(text, em, Some(run)).atom(Literal));
                continue;
            }
            let mut ord = String::new();
            let mut space = false;
            for c in text.chars() {
                if c == '&' {
                    if !ord.is_empty() {
                        out.push(self.text(&ord, em, Some(run)));
                        ord.clear();
                    }
                    marker.get_or_insert(out.len());
                    continue;
                }
                if c.is_whitespace() {
                    space = true;
                    continue;
                }
                let kind = Class::of(c);
                if kind == Ord {
                    if space && !ord.is_empty() {
                        ord.push(' ');
                    }
                    ord.push(c);
                } else {
                    if !ord.is_empty() {
                        out.push(self.text(&ord, em, Some(run)));
                        ord.clear();
                    }
                    if self.left == 0 {
                        break;
                    }
                    out.push(
                        self.text(c.encode_utf8(&mut [0; 4]), em, Some(run))
                            .atom(kind),
                    );
                }
                space = false;
            }
            if !ord.is_empty() && self.left > 0 {
                out.push(self.text(&ord, em, Some(run)));
            }
        }
        if let Some(i) = marker
            && let Some(item) = out.get_mut(i)
        {
            item.alignment = Some(0.);
        }
    }
}
