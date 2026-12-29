//! Resolve style inheritance while the XML is borrowed. A document's
//! style IDs are local and cycles end at the first repeated style.
use super::{model::*, node::Element as E, package::Package, *};
use crate::vector::{
    Pixel,
    font::{self, Face},
};
pub(super) const EMBEDDED: usize = 16;
pub(super) const STYLE_DEPTH: usize = 32;

pub fn key(s: &str) -> Arc<str> {
    if s.len() > 512 {
        Arc::from("")
    } else {
        s.into()
    }
}
/// Word's built-in headings when no matching paragraph style is supplied.
pub(super) fn heading_size(name: &str) -> Option<f32> {
    if name.is_empty() || name.len() > 512 {
        return None;
    }
    match name.replace(' ', "").to_ascii_lowercase().as_str() {
        "title" => Some(18.),
        "subtitle" | "heading2" => Some(15.),
        "heading1" => Some(16.),
        name if name.starts_with("heading") => Some(14.),
        _ => None,
    }
}
pub fn rgb(s: &str) -> Option<Pixel> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([r, g, b, 255])
}
/// Adjust HSL lightness while keeping hue and saturation. The channel
/// deviations about the midpoint scale with the available chroma.
pub(super) fn lightness(mut pixel: Pixel, mul: f32, offset: f32) -> Pixel {
    let [r, g, b, _] = pixel.map(f32::from);
    let mid = (r.max(g).max(b) + r.min(g).min(b)) * 0.5;
    let target = (mid * mul + 255. * offset).clamp(0., 255.);
    let factor = target.min(255. - target) / mid.min(255. - mid).max(0.5);
    for c in &mut pixel[..3] {
        *c = (target + (*c as f32 - mid) * factor).round() as u8;
    }
    pixel
}
#[derive(Clone, Default)]
pub struct Theme {
    pub colors: HashMap<String, Pixel>,
    pub major: Arc<str>,
    pub minor: Arc<str>,
    pub east: [Arc<str>; 2],
}
impl Theme {
    fn load(pkg: &Package) -> Self {
        let mut v = Self {
            major: "Calibri".into(),
            minor: "Calibri".into(),
            ..Default::default()
        };
        if let Some(t) = pkg.tree("theme") {
            for (name, family) in [("majorFont", &mut v.major), ("minorFont", &mut v.minor)] {
                if let Some(latin) = t.find(name).and_then(|n| n.child("latin")) {
                    *family = key(&latin.attr("typeface"))
                }
            }
            let lang = pkg
                .tree("settings")
                .and_then(|s| {
                    s.child("themeFontLang")
                        .map(|l| l.attr("eastAsia").to_lowercase())
                })
                .unwrap_or_default();
            let script = match lang.split('-').next() {
                Some("ja") => "Jpan",
                Some("ko") => "Hang",
                Some("zh") if matches!(lang.as_str(), "zh-hk" | "zh-tw" | "zh-mo" | "zh-hant") => {
                    "Hant"
                }
                Some("zh") => "Hans",
                _ => "",
            };
            for (i, name) in ["majorFont", "minorFont"].iter().enumerate() {
                if let Some(spec) = t.find(name) {
                    let pick = spec
                        .child("ea")
                        .filter(|x| !x.attr("typeface").is_empty())
                        .or_else(|| {
                            spec.all("font")
                                .find(|n| !script.is_empty() && n.attr("script") == script)
                        });
                    if let Some(n) = pick {
                        v.east[i] = key(&n.attr("typeface"));
                    }
                }
            }
            if let Some(s) = t.find("clrScheme") {
                for entry in s.children.iter().take(128) {
                    if let Some(color) = draw::color(entry, &v) {
                        v.colors.insert(entry.name.to_owned(), color);
                    }
                }
            }
        }
        v
    }
    pub fn get(&self, name: &str) -> Option<Pixel> {
        let k = match name {
            "text1" | "dark1" | "tx1" => "dk1",
            "text2" | "dark2" | "tx2" => "dk2",
            "background1" | "light1" | "bg1" => "lt1",
            "background2" | "light2" | "bg2" => "lt2",
            k => k,
        };
        self.colors.get(k).copied()
    }
    pub fn color(&self, e: &E<'_>, attr: &str) -> Option<Pixel> {
        let (name, shade, tint) = if attr == "fill" {
            ("themeFill", "themeFillShade", "themeFillTint")
        } else {
            ("themeColor", "themeShade", "themeTint")
        };
        let Some(mut c) = self.get(&e.attr(name)) else {
            return rgb(&e.attr(attr));
        };
        if let Ok(k) = u8::from_str_radix(&e.attr(tint), 16) {
            let amount = k as f32 / 255.;
            c = lightness(c, amount, 1. - amount);
        }
        if let Ok(k) = u8::from_str_radix(&e.attr(shade), 16) {
            c = lightness(c, k as f32 / 255., 0.);
        }
        Some(c)
    }
    pub fn shading(&self, e: &E<'_>) -> Pixel {
        let fill = self.color(e, "fill");
        let pattern = e.val();
        let ratio = match pattern.as_ref() {
            "nil" => return EMPTY,
            "solid" => 1.,
            s if s.starts_with("pct") => s[3..].parse::<u16>().unwrap_or(0).min(100) as f32 / 100.,
            _ => return fill.unwrap_or(EMPTY),
        };
        let mut result = fill.unwrap_or(WHITE);
        let ink = self.color(e, "color").unwrap_or(BLACK);
        for i in 0..3 {
            result[i] = (result[i] as f32 * (1. - ratio) + ink[i] as f32 * ratio).round() as u8;
        }
        result
    }
    pub fn border(&self, e: &E<'_>) -> Border {
        let style = match e.val().as_ref() {
            "" | "nil" | "none" => return Border::default(),
            "thick" => BorderStyle::Thick,
            "double" | "thinThickSmallGap" | "thinThickMediumGap" | "thinThickLargeGap"
            | "thickThinSmallGap" | "thickThinMediumGap" | "thickThinLargeGap" => {
                BorderStyle::Double
            }
            "thinThickThinSmallGap" | "thinThickThinMediumGap" | "thinThickThinLargeGap" => {
                BorderStyle::Triple
            }
            "triple" => BorderStyle::Triple,
            "dotted" => BorderStyle::Dotted,
            "dashed" | "dashSmallGap" => BorderStyle::Dashed,
            "dotDash" => BorderStyle::DotDash,
            "dotDotDash" => BorderStyle::DotDotDash,
            "wave" | "doubleWave" => BorderStyle::Wave,
            _ => BorderStyle::Single,
        };
        Border {
            color: self.color(e, "color").unwrap_or(BLACK),
            width: units::measure(&e.attr("sz"), 8.)
                .unwrap_or(0.5)
                .clamp(0.25, 6.),
            space: e.number("space").unwrap_or(0.).clamp(0., 31.),
            style,
        }
    }
    pub fn borders(&self, b: &mut Borders, n: &E<'_>) {
        for (i, name) in ["top", "right", "bottom", "left"].iter().enumerate() {
            if let Some(v) = n.child(name).or_else(|| match i {
                1 => n.child("end"),
                3 => n.child("start"),
                _ => None,
            }) {
                b[i] = self.border(v)
            }
        }
    }
    pub fn character(&self, r: &mut Format, n: &E<'_>) {
        self.apply_character(r, n, None);
    }
    /// A paragraph or character style toggles its inherited emphasis. A
    /// basedOn chain defines a single style, so all its members use the
    /// same base. Direct formatting instead sets the flag unconditionally.
    fn apply_character(&self, r: &mut Format, n: &E<'_>, base: Option<&Format>) {
        let mut strike = None;
        let mut double_strike = None;
        let mut highlight = None;
        for c in &n.children {
            let toggle = |flag: fn(&Format) -> bool| c.on() && !base.is_some_and(flag);
            match c.name {
                "rFonts" => {
                    let face = c.attr("ascii");
                    let alt = c.attr("hAnsi");
                    let theme = c.attr("asciiTheme");
                    let theme = if theme.is_empty() {
                        c.attr("hAnsiTheme")
                    } else {
                        theme
                    };
                    if theme.starts_with("major") {
                        r.family = self.major.clone()
                    } else if theme.starts_with("minor") {
                        r.family = self.minor.clone()
                    } else if !face.is_empty() {
                        r.family = key(&face)
                    } else if !alt.is_empty() {
                        r.family = key(&alt)
                    }
                    fonts::Slots::update(r, c, self);
                }
                "b" => r.style.bold = toggle(|f| f.style.bold),
                "i" => r.style.italic = toggle(|f| f.style.italic),
                "u" => {
                    r.style.underline = c.on();
                    r.underline = match c.val().as_ref() {
                        "double" => Underline::Double,
                        "thick" => Underline::Thick,
                        "dotted" | "dottedHeavy" => Underline::Dotted,
                        "dash" | "dashedHeavy" | "dashLong" | "dashLongHeavy" => Underline::Dash,
                        "dotDash" | "dashDotHeavy" => Underline::DotDash,
                        "dotDotDash" | "dashDotDotHeavy" => Underline::DotDotDash,
                        "wave" | "wavyHeavy" | "wavyDouble" => Underline::Wave,
                        _ => Underline::Single,
                    };
                    if !r.style.underline
                        || !c.attr("color").is_empty()
                        || !c.attr("themeColor").is_empty()
                    {
                        r.underline_color = self.color(c, "color");
                    }
                }
                "strike" => strike = Some(toggle(|f| f.style.strike && !f.double_strike)),
                "dstrike" => double_strike = Some(toggle(|f| f.double_strike)),
                "caps" => r.caps = toggle(|f| f.caps),
                "smallCaps" => r.small = toggle(|f| f.small),
                // webHidden applies to the Web Layout view only.
                "vanish" => r.hidden = c.on(),
                "sz" => {
                    if let Some(sz) = units::measure(&c.val(), 2.) {
                        r.size = sz.clamp(1., 1638.)
                    }
                }
                "position" => {
                    r.shift = units::measure(&c.val(), 2.)
                        .unwrap_or(0.)
                        .clamp(-512., 512.)
                }
                "vertAlign" => {
                    r.script = match c.val().as_ref() {
                        "superscript" => 1,
                        "subscript" => -1,
                        _ => 0,
                    }
                }
                "w" => r.scale = (c.n().unwrap_or(100) as f32 / 100.).clamp(0.01, 6.),
                "spacing" => r.spacing = c.pt("val").unwrap_or(0.).clamp(-1584., 1584.),
                "kern" => r.kern = units::measure(&c.val(), 2.).unwrap_or(0.),
                "color" => {
                    let color = self.color(c, "val");
                    r.color = color.unwrap_or(BLACK);
                    r.explicit_color = color.is_some();
                }
                "shd" => r.bg = self.shading(c),
                "highlight" => {
                    let color = match c.val().as_ref() {
                        "yellow" => [255, 255, 0, 255],
                        "green" => [0, 255, 0, 255],
                        "blue" => [0, 0, 255, 255],
                        "red" => [255, 0, 0, 255],
                        "magenta" => [255, 0, 255, 255],
                        "cyan" => [0, 255, 255, 255],
                        "lightGray" => [192, 192, 192, 255],
                        "darkGray" => [128, 128, 128, 255],
                        "black" => BLACK,
                        "white" => WHITE,
                        _ => EMPTY,
                    };
                    highlight = Some(color);
                }
                _ => (),
            }
        }
        if let Some(c) = highlight {
            r.bg = c;
        }
        // Producers may explicitly clear the other strike style after
        // setting the active one. Property order must not erase the ink.
        if strike.is_some() || double_strike.is_some() {
            r.double_strike = double_strike.unwrap_or(false);
            r.style.strike = r.double_strike || strike.unwrap_or(false);
        }
    }
    pub fn paragraph(&self, p: &mut ParagraphStyle, n: &E<'_>) {
        for c in &n.children {
            match c.name {
                "jc" => p.align = Align::parse(&c.val()),
                "ind" => {
                    if let Some(x) = c.pt("start").or_else(|| c.pt("left")) {
                        p.indent[0] = x.clamp(-1584., 1584.)
                    }
                    if let Some(x) = c.pt("end").or_else(|| c.pt("right")) {
                        p.indent[1] = x.clamp(-1584., 1584.)
                    }
                    if let Some(x) = c.pt("hanging").map(|n| -n).or_else(|| c.pt("firstLine")) {
                        p.indent[2] = x.clamp(-1584., 1584.)
                    }
                }
                "spacing" => {
                    if let Some(x) = c.pt("before") {
                        p.before = x.clamp(0., 1584.)
                    }
                    if let Some(x) = c.pt("after") {
                        p.after = x.clamp(0., 1584.)
                    }
                    if matches!(c.attr("beforeAutospacing").as_ref(), "1" | "true" | "on") {
                        p.before = 14.;
                    }
                    if matches!(c.attr("afterAutospacing").as_ref(), "1" | "true" | "on") {
                        p.after = 14.;
                    }
                    if let Some(x) = c.int("line") {
                        p.leading = match c.attr("lineRule").as_ref() {
                            "exact" => Leading::Exact(x.unsigned_abs() as f32 * 0.05),
                            "atLeast" => Leading::AtLeast(x as f32 * 0.05),
                            _ => Leading::Auto(x.clamp(1, 31680)),
                        }
                    }
                }
                "keepNext" => p.keep_next = c.on(),
                "keepLines" => p.keep = c.on(),
                "pageBreakBefore" => p.new_page = c.on(),
                "widowControl" => p.widow = c.on(),
                "contextualSpacing" => p.contextual = c.on(),
                "snapToGrid" => p.snap = c.on(),
                "pBdr" => self.borders(&mut p.borders, c),
                "shd" => p.bg = self.shading(c),
                "numPr" => {
                    if let Some(i) = c.num("numId") {
                        p.numbering = (i > 0).then_some(i)
                    }
                    if let Some(i) = c.num("ilvl") {
                        p.level = Some(i.clamp(0, 8) as usize)
                    }
                }
                "tabs" => {
                    for tab in c.all("tab").take(128) {
                        let Some(x) = tab.pt("pos") else { continue };
                        p.tabs.retain(|t| t.x != x);
                        let kind = tab.val();
                        if !matches!(kind.as_ref(), "clear" | "bar") && p.tabs.len() < 128 {
                            p.tabs.push(Tab {
                                x,
                                align: Align::parse(&kind),
                                leader: Tab::leader(&tab.attr("leader")),
                            })
                        }
                    }
                    p.tabs.sort_by(|a, b| a.x.total_cmp(&b.x))
                }
                _ => (),
            }
        }
    }
}

pub struct Sheet<'a> {
    #[cfg(test)]
    pub(super) font_trace: original_word_parse::FontTrace,
    pub theme: Theme,
    pub style_cycle: std::cell::Cell<bool>,
    pub warnings: Vec<&'static str>,
    pub base: ParagraphStyle,
    pub math_family: Arc<str>,
    default: Arc<str>,
    default_character: Option<Arc<str>>,
    entries: HashMap<Arc<str>, &'a E<'a>>,
    paragraphs: HashMap<Arc<str>, ParagraphStyle>,
    recent_styles: std::collections::VecDeque<Arc<ParagraphStyle>>,
    recent_fonts: std::collections::VecDeque<std::sync::Weak<Font>>,
    pub(super) embedded: HashMap<(String, bool, bool), Arc<Face>>,
    alternatives: HashMap<String, Vec<Arc<str>>>,
    pub book: font::Book<'a>,
}
impl<'a> Sheet<'a> {
    pub fn new(pkg: &Package, root: Option<&'a E<'a>>, resolve: &'a font::Resolver<'a>) -> Self {
        let theme = Theme::load(pkg);
        let mut base = ParagraphStyle::default();
        let mut entries = HashMap::new();
        let mut default: Arc<str> = "Normal".into();
        let mut default_character = None;
        if let Some(s) = root {
            if let Some(d) = s.child("docDefaults") {
                if let Some(r) = d.find("rPr") {
                    theme.character(&mut base.run, r)
                }
                if let Some(p) = d.find("pPr") {
                    theme.paragraph(&mut base, p)
                }
            }
            for entry in s.all("style").take(4096) {
                let id = key(&entry.attr("styleId"));
                if matches!(entry.attr("default").as_ref(), "1" | "true" | "on") {
                    match entry.attr("type").as_ref() {
                        "paragraph" => default = id.clone(),
                        "character" => default_character = Some(id.clone()),
                        _ => {}
                    }
                }
                entries.insert(id, entry);
            }
        }
        let mut alternatives = HashMap::new();
        let mut embedded = HashMap::new();
        #[cfg(test)]
        let mut font_trace = original_word_parse::FontTrace::default();
        let mut left = 32 * 1024 * 1024;
        if let (Some(part), Some(table)) = (pkg.part("fontTable"), pkg.tree("fontTable")) {
            for f in table.all("font").take(128) {
                let name = f.attr("name");
                if name.len() > 512 {
                    continue;
                }
                let names: Vec<_> = f
                    .all("altName")
                    .take(8)
                    .map(|v| key(&v.val()))
                    .filter(|v| !v.is_empty())
                    .collect();
                if !names.is_empty() {
                    alternatives.insert(name.to_ascii_lowercase(), names);
                }
                #[cfg(test)]
                font_trace.declaration(&name, f);
                for (kind, bold, italic) in [
                    ("embedRegular", false, false),
                    ("embedBold", true, false),
                    ("embedItalic", false, true),
                    ("embedBoldItalic", true, true),
                ] {
                    if let Some(entry) = f.child(kind)
                        && let Some(path) = pkg.link(part, &entry.relationship("id"))
                        && let Some(data) = pkg.bytes(path)
                        && data.len() <= left
                        && embedded.len() < EMBEDDED
                    {
                        left -= data.len();
                        let mut bytes = data.to_vec();
                        let guid = entry.attr("fontKey");
                        #[cfg(test)]
                        font_trace.programs.push((
                            name.to_string(),
                            bold,
                            italic,
                            path.into(),
                            guid.to_string(),
                        ));
                        if !guid.is_empty() && package::deobfuscate(&mut bytes, &guid).is_none() {
                            continue;
                        }
                        if let Some(face) = Face::parse(bytes.into(), 0) {
                            embedded
                                .insert((name.to_ascii_lowercase(), bold, italic), Arc::new(face));
                        }
                    }
                }
            }
        }
        Self {
            theme,
            style_cycle: std::cell::Cell::new(false),
            warnings: vec![],
            entries,
            default,
            default_character,
            math_family: "Cambria Math".into(),
            base,
            paragraphs: HashMap::new(),
            recent_styles: Default::default(),
            recent_fonts: Default::default(),
            embedded,
            alternatives,
            #[cfg(test)]
            font_trace,
            book: font::Book::word(resolve),
        }
    }
    pub(super) fn warn(&mut self, msg: &'static str) {
        if self.warnings.len() < 16 && !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }
    pub fn font(&mut self, mut fmt: Format) -> Arc<Font> {
        fmt.symbols = font::symbols::Symbols::family(&fmt.family);
        if let Some(prev) = self
            .recent_fonts
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .find(|f| f.fmt == fmt)
        {
            return prev;
        }
        let k = (
            fmt.family.to_ascii_lowercase(),
            fmt.style.bold,
            fmt.style.italic,
        );
        let face = if let Some(f) = self.embedded.get(&k) {
            f.clone()
        } else {
            let index = self.book.select(&fmt.family, k.1, k.2);
            let mut face = self.book.shared(index);
            if let Some(names) = self.alternatives.get(&k.0)
                && (face.count == 0
                    || face.family.starts_with("CMeDit")
                        && !face.family.eq_ignore_ascii_case(&fmt.family))
            {
                for name in names {
                    let next = self.book.select(name, k.1, k.2);
                    let candidate = self.book.shared(next);
                    if candidate.count > 0
                        && (!candidate.family.starts_with("CMeDit")
                            || candidate.family.eq_ignore_ascii_case(name))
                    {
                        face = candidate;
                        break;
                    }
                }
            }
            face
        };
        let font = Arc::new(Font { face, fmt });
        self.recent_fonts.truncate(31);
        self.recent_fonts.push_front(Arc::downgrade(&font));
        font
    }
    // Compare final values, including direct formatting and inherited
    // properties. The bounded hot set dies together with the style sheet.
    pub fn shared_style(&mut self, style: ParagraphStyle) -> Arc<ParagraphStyle> {
        if let Some(prev) = self.recent_styles.iter().find(|s| ***s == style) {
            return prev.clone();
        }
        let shared = Arc::new(style);
        self.recent_styles.truncate(15);
        self.recent_styles.push_front(shared.clone());
        shared
    }
    pub fn chain(&self, name: &str) -> Vec<&'a E<'a>> {
        let mut out: Vec<&'a E<'a>> = vec![];
        let mut current = key(name);
        for _ in 0..STYLE_DEPTH {
            let Some(&e) = self.entries.get(&current) else {
                break;
            };
            if out.iter().any(|&other| std::ptr::eq(other, e)) {
                self.style_cycle.set(true);
                break;
            }
            out.push(e);
            current = key(&e.get("basedOn"));
            if current.is_empty() {
                break;
            }
        }
        out.reverse();
        out
    }
    pub fn paragraph(&mut self, pr: Option<&E<'_>>) -> ParagraphStyle {
        let requested = pr.map(|p| key(&p.get("pStyle"))).unwrap_or_default();
        let (id, fallback) = if !requested.is_empty() && self.entries.contains_key(&requested) {
            (requested, None)
        } else {
            (self.default.clone(), heading_size(&requested))
        };
        let mut p = if let Some(p) = self.paragraphs.get(&id) {
            p.clone()
        } else {
            let mut p = self.base.clone();
            p.key = id.clone();
            for style in self.chain(&id) {
                if let Some(n) = style.child("pPr") {
                    self.theme.paragraph(&mut p, n)
                }
                if let Some(n) = style.child("rPr") {
                    self.theme
                        .apply_character(&mut p.run, n, Some(&self.base.run))
                }
            }
            if self.paragraphs.len() < 4096 {
                self.paragraphs.insert(id, p.clone());
            }
            p
        };
        // The cache key is the resolved style. Apply a missing heading's
        // fallback to this paragraph only, before direct formatting.
        if let Some(size) = fallback {
            p.run.size = size;
        }
        if let Some(pr) = pr {
            self.theme.paragraph(&mut p, pr)
        }
        p
    }
    pub fn run(&self, base: &Format, pr: Option<&E<'_>>) -> Format {
        let mut r = base.clone();
        let named = pr.map(|p| p.get("rStyle")).filter(|id| {
            !id.is_empty()
                && id.len() <= 512
                && self
                    .entries
                    .get(id.as_ref())
                    .is_some_and(|s| s.attr("type") == "character")
        });
        if let Some(id) = named.as_deref().or(self.default_character.as_deref()) {
            for s in self.chain(id) {
                if let Some(n) = s.child("rPr") {
                    self.theme.apply_character(&mut r, n, Some(base))
                }
            }
        }
        if let Some(pr) = pr {
            self.theme.character(&mut r, pr)
        }
        r
    }
}
