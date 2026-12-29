//! Resolved document model. Paragraphs refer to neither XML nor ZIP
//! readers. Every length at this boundary is in typographic points.
use super::*;
use crate::vector::{Node, Pixel, font::Face};
pub const BLACK: Pixel = [0, 0, 0, 255];
pub const WHITE: Pixel = [255; 4];
pub const EMPTY: Pixel = [0; 4];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Underline {
    #[default]
    Single,
    Double,
    Thick,
    Dotted,
    Dash,
    DotDash,
    DotDotDash,
    Wave,
}

#[derive(Clone, PartialEq)]
pub struct Format {
    pub explicit_color: bool,
    pub symbols: Option<crate::vector::font::symbols::Symbols>,
    pub slots: Option<Arc<fonts::Slots>>,
    pub family: Arc<str>,
    pub size: f32,
    pub style: Emphasis,
    pub underline: Underline,
    pub underline_color: Option<Pixel>,
    pub double_strike: bool,
    pub color: Pixel,
    pub bg: Pixel,
    pub shift: f32,
    pub scale: f32,
    pub spacing: f32,
    pub kern: f32,
    pub script: i8,
    /// Generated note labels can have any vertical alignment. Keep their
    /// identity separate from authored subscript and superscript text.
    pub note_mark: bool,
    pub caps: bool,
    pub small: bool,
    pub hidden: bool,
}
impl Default for Format {
    fn default() -> Self {
        Self {
            family: "Times New Roman".into(),
            symbols: None,
            explicit_color: false,
            slots: None,
            size: 10.,
            style: Default::default(),
            underline: Underline::Single,
            underline_color: None,
            double_strike: false,
            color: BLACK,
            bg: EMPTY,
            shift: 0.,
            scale: 1.,
            spacing: 0.,
            kern: 0.,
            script: 0,
            note_mark: false,
            caps: false,
            small: false,
            hidden: false,
        }
    }
}
pub struct Font {
    pub face: Arc<Face>,
    pub fmt: Format,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    Distribute,
    Decimal,
}
impl Align {
    pub fn parse(s: &str) -> Self {
        match s {
            "center" => Self::Center,
            "right" | "end" => Self::Right,
            "both" | "justify" => Self::Justify,
            "distribute" => Self::Distribute,
            "decimal" => Self::Decimal,
            _ => Self::Left,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Tab {
    pub x: f32,
    pub align: Align,
    pub leader: Option<char>,
}
impl Tab {
    pub fn leader(s: &str) -> Option<char> {
        match s {
            "dot" => Some('.'),
            "hyphen" => Some('-'),
            "underscore" | "heavy" => Some('_'),
            "middleDot" => Some('·'),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub struct PositionTab {
    pub align: Align,
    pub indent: bool,
    pub leader: Option<char>,
}

#[derive(Clone, Copy, Default)]
pub struct LineRules {
    pub add_spacing: bool,
    pub tab: f32,
    pub shrink_spaces: bool,
    pub keep_manual_breaks: bool,
    pub split_page_break: bool,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum BorderStyle {
    #[default]
    Single,
    Thick,
    Double,
    Triple,
    Dotted,
    Dashed,
    DotDash,
    DotDotDash,
    Wave,
}
impl BorderStyle {
    fn rank(self) -> u8 {
        match self {
            Self::Triple => 7,
            Self::Double => 6,
            Self::Thick => 5,
            Self::Single => 4,
            Self::Wave => 3,
            Self::Dashed | Self::DotDash | Self::DotDotDash => 2,
            Self::Dotted => 1,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Border {
    pub color: Pixel,
    pub width: f32,
    pub space: f32,
    pub style: BorderStyle,
}
impl Border {
    pub fn span(self) -> f32 {
        self.width
            * match self.style {
                BorderStyle::Double => 3.,
                BorderStyle::Triple => 5.,
                _ => 1.,
            }
    }
    /// In a collapsed table a shared edge is painted once. Resolve by
    /// line weight, then style, then darker ink. An exact tie stays local.
    pub fn stronger(self, other: Self) -> Self {
        let priority = |b: Self| {
            let [r, g, blue, _] = b.color;
            let light = 2126 * r as u32 + 7152 * g as u32 + 722 * blue as u32;
            (b.style.rank(), std::cmp::Reverse(light))
        };
        if other.width > self.width || other.width == self.width && priority(other) > priority(self)
        {
            other
        } else {
            self
        }
    }
}
pub type Borders = [Border; 4];
#[derive(Clone, PartialEq)]
pub struct ParagraphStyle {
    pub no_wrap: bool,
    pub breaks: Option<Arc<lines::breaks::Rules>>,
    pub run: Format,
    pub align: Align,
    pub indent: [f32; 3],
    pub before: f32,
    pub after: f32,
    pub leading: Leading,
    pub keep_next: bool,
    pub keep: bool,
    pub widow: bool,
    pub new_page: bool,
    pub contextual: bool,
    pub snap: bool,
    pub bg: Pixel,
    pub borders: Borders,
    pub tabs: Vec<Tab>,
    pub numbering: Option<i32>,
    pub level: Option<usize>,
    pub key: Arc<str>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Leading {
    Auto(i32),
    Exact(f32),
    AtLeast(f32),
}
impl Default for ParagraphStyle {
    fn default() -> Self {
        Self {
            run: Default::default(),
            breaks: None,
            no_wrap: false,
            align: Default::default(),
            indent: [0.; 3],
            before: 0.,
            after: 0.,
            leading: Leading::Auto(240),
            keep_next: false,
            keep: false,
            widow: true,
            new_page: false,
            contextual: false,
            snap: true,
            bg: EMPTY,
            borders: Default::default(),
            tabs: vec![],
            numbering: None,
            level: None,
            key: "".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Break {
    Line,
    ClearLeft,
    ClearRight,
    ClearAll,
    Column,
    Page,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldKind {
    Page,
    Pages,
    SectionPages,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FieldFormat {
    #[default]
    Inherit,
    Decimal,
    LowerRoman,
    UpperRoman,
    LowerLetter,
    UpperLetter,
}
impl FieldFormat {
    pub fn display(self, n: usize, default: &str) -> String {
        let kind = match self {
            Self::Inherit => default,
            Self::Decimal => "decimal",
            Self::LowerRoman => "lowerRoman",
            Self::UpperRoman => "upperRoman",
            Self::LowerLetter => "lowerLetter",
            Self::UpperLetter => "upperLetter",
        };
        number::format(n, kind)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub kind: FieldKind,
    pub format: FieldFormat,
}
#[derive(Clone, Copy, Default)]
pub enum Wrap {
    #[default]
    None,
    Square,
    Tight,
    TopBottom,
}
#[derive(Clone, Copy, Default)]
pub struct Float {
    pub horizontal: Anchor,
    pub vertical: Anchor,
    pub wrap: Wrap,
    pub behind: bool,
    pub z: u32,
    pub distance: [f32; 4],
}
#[derive(Clone, Copy, Default)]
pub struct Anchor {
    pub outside: Option<bool>,
    pub absolute: bool,
    pub offset: f32,
    pub align: Align,
    pub paragraph: bool,
}

pub struct ImagePart {
    pub data: Arc<[u8]>,
    pub crop: [f32; 4],
    pub opacity: f32,
    pub svg: bool,
}
/// A picture within a drawing is decoded only when its page is painted.
/// The order relative to paths and outlines is retained across placement.
pub struct Picture {
    pub image: ImagePart,
    pub after: usize,
    pub area: crate::vector::Rect,
    pub transform: crate::vector::Matrix,
    pub mask: Arc<crate::vector::Path>,
}
#[derive(Clone)]
pub enum Graphic {
    Image {
        data: Arc<[u8]>,
        crop: [f32; 4],
        opacity: f32,
        svg: bool,
    },
    Shape(Arc<[Node]>),
    Composite(Arc<[Node]>, Arc<[Picture]>),
    Chart(Arc<chart::Chart>),
    WordArt {
        truncated: bool,
    },
    /// Inline math has no paragraph alignment of its own.
    Equation(Option<Align>),
    Placeholder,
}
#[derive(Clone)]
pub struct Object {
    pub w: f32,
    pub h: f32,
    pub descent: f32,
    pub graphic: Graphic,
    pub boxes: Vec<lines::Item>,
    pub float: Option<Float>,
    pub rotate: f64,
}
pub struct Run {
    pub font: Arc<Font>,
    pub content: Inline,
}
pub enum Inline {
    Text(Arc<str>),
    Break(Break),
    Tab(Option<PositionTab>),
    Field(Field, Arc<str>),
    Object(Arc<Object>),
    Note(i32),
    /// Transient until the end of the section has supplied its settings.
    NoteMark(i32, bool),
}
pub struct Paragraph {
    pub style: Arc<ParagraphStyle>,
    pub mark: Arc<Font>,
    pub runs: Vec<Run>,
    pub line: usize,
}
pub struct Cell {
    pub span: usize,
    pub row_span: usize,
    pub col: usize,
    pub width: f32,
    pub padding: [f32; 4],
    pub vertical: Align,
    pub bg: Pixel,
    pub borders: Borders,
    pub diagonals: Option<Box<[Border; 2]>>,
    pub content: Vec<Block>,
    pub rotate: i8,
}
pub struct Row {
    pub cells: Vec<Cell>,
    pub header: bool,
    pub cant_split: bool,
    pub exact: bool,
    pub height: f32,
    pub line: usize,
}
pub struct Table {
    pub auto: Option<std::sync::OnceLock<Vec<f32>>>,
    pub grid: Vec<f32>,
    pub width: f32,
    pub align: Align,
    pub indent: f32,
    pub rows: Vec<Row>,
}
pub enum Block {
    Para(Box<Paragraph>),
    Table(Box<Table>),
}
impl Block {
    pub fn line(&self) -> usize {
        match self {
            Self::Para(p) => p.line,
            Self::Table(t) => t.rows.first().map_or(0, |r| r.line),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Start {
    #[default]
    Next,
    Odd,
    Even,
    Continuous,
    Column,
}
#[derive(Clone, PartialEq)]
pub struct Section {
    pub end: usize,
    pub w: f32,
    pub h: f32,
    pub margins: [f32; 4],
    pub head: f32,
    pub foot: f32,
    pub cols: Vec<(f32, f32)>,
    pub separator: bool,
    pub start: Start,
    pub first: bool,
    pub header: [String; 3],
    pub footer: [String; 3],
    pub number: Option<usize>,
    pub format: String,
    pub pitch: f32,
}
impl Default for Section {
    fn default() -> Self {
        Self {
            end: 0,
            w: 612.,
            h: 792.,
            margins: [72.; 4],
            head: 36.,
            foot: 36.,
            cols: vec![(468., 0.)],
            separator: false,
            start: Start::Next,
            first: false,
            header: Default::default(),
            footer: Default::default(),
            number: None,
            format: String::new(),
            pitch: 0.,
        }
    }
}
#[derive(Default)]
pub struct Model {
    pub paper: Option<Pixel>,
    #[cfg(test)]
    pub trace: original_word_parse::Trace,
    pub blocks: Vec<Block>,
    pub sections: Vec<Section>,
    pub stories: HashMap<String, Vec<Block>>,
    pub notes: HashMap<i32, Vec<Block>>,
    pub page_notes: HashMap<i32, (usize, Arc<str>)>,
    pub note_separator: f32,
    pub endnotes: Option<usize>,
    pub rules: LineRules,
    pub even: bool,
    pub totals: bool,
    pub warnings: Vec<String>,
}
impl Model {
    pub fn empty(reason: &str) -> Self {
        let mut m = Self {
            sections: vec![Section::default()],
            ..Default::default()
        };
        if !reason.is_empty() {
            m.warn(reason);
        }
        m
    }
    pub fn warn(&mut self, note: &str) {
        if self.warnings.len() < 32 && !self.warnings.iter().any(|s| s == note) {
            self.warnings.push(note.to_string())
        }
    }
}
