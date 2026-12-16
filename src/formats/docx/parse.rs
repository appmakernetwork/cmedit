//! Resolve body, headers, footnotes, styles, list labels and section
//! properties. Body XML and the style tables die at the end of this pass.
use super::{
    model::*,
    node::{Element as E, Ns},
    number::Numbers,
    package::Package,
    style::Sheet,
    *,
};
use crate::vector::font::Resolver;

pub(super) const BLOCKS: usize = 200000;
pub(super) const TABLE_DEPTH: u8 = 8;
pub(super) const FIELD_DEPTH: usize = 16;

pub fn document(pkg: &Package, resolve: &Resolver<'_>, stop: &dyn Fn() -> bool) -> Result<Model> {
    if stop() {
        return Err("Cancelled");
    }
    let Some(body) = pkg.xml(&pkg.main) else {
        return Ok(Model::empty("Invalid DOCX body"));
    };
    let styles = pkg.tree("styles");
    let numbering = pkg.tree("numbering");
    let settings = pkg.tree("settings");
    let compat = settings.as_ref().and_then(|s| s.child("compat"));
    let mode = compat
        .and_then(|s| {
            s.all("compatSetting")
                .filter(|v| v.attr("name") == "compatibilityMode")
                .find_map(E::n)
        })
        .unwrap_or(0);
    let mut sheet = Sheet::new(pkg, styles.as_ref(), resolve);
    sheet.base.breaks = lines::breaks::Rules::read(settings.as_ref());
    let list = Numbers::new(numbering.as_ref(), &sheet);
    let mut cx = Parser {
        pkg,
        base: &pkg.main,
        sheet,
        list,
        model: Model {
            rules: LineRules {
                tab: settings
                    .as_ref()
                    .and_then(|e| e.num("defaultTabStop"))
                    .filter(|&v| v > 0)
                    .map_or(36., |v| (v as f32 / 20.).clamp(1., 720.)),
                shrink_spaces: mode >= 15,
                add_spacing: compat
                    .and_then(|s| s.flag("doNotUseHTMLParagraphAutoSpacing"))
                    .unwrap_or(false),
                split_page_break: compat
                    .and_then(|s| s.flag("splitPgBreakAndParaMark"))
                    .unwrap_or(false),
                keep_manual_breaks: compat
                    .and_then(|s| s.flag("doNotExpandShiftReturn"))
                    .unwrap_or(false),
            },
            even: settings
                .as_ref()
                .and_then(|e| e.flag("evenAndOddHeaders"))
                .unwrap_or(false),
            ..Model::default()
        },
        gutter_top: settings
            .as_ref()
            .and_then(|e| e.flag("gutterAtTop"))
            .unwrap_or(false),
        spent: 0,
        stop,
        field: vec![],
        note: None,
        note_styles: notes::Style::defaults(settings.as_ref()),
        section_notes: vec![],
        section_start: 0,
        shapes: 0,
        charts: HashMap::new(),
        diagrams: HashMap::new(),
        chart_points: 1_000_000,
        art_bytes: 16 << 20,
        box_depth: 0,
        vml_types: Default::default(),
        table_text: vec![],
        box_style: (false, None),
        theme_xml: pkg.tree("theme"),
    };
    if let Some(family) = settings
        .as_ref()
        .and_then(|s| s.child("mathPr"))
        .map(|s| s.get("mathFont"))
        && !family.trim().is_empty()
        && family.len() <= 512
    {
        cx.sheet.math_family = style::key(family.trim());
    }
    if let Some(pr) = settings.as_ref().and_then(|s| s.child("mathPr")) {
        if pr.flag("dispDef") == Some(false) {
            cx.model.warn("Equations use their local display settings");
        }
        if pr.child("brkBin").is_some() {
            cx.model
                .warn("Math line breaking uses the available page width");
        }
    }
    let default_font = cx.sheet.font(cx.sheet.base.run.clone());
    cx.model.note_separator = default_font.metrics().into_iter().sum();
    let (root, _body_lines) = match node::body_root(body, stop, |e| cx.body(&e)) {
        Err(msg @ ("Malformed DOCX XML" | "Incomplete DOCX XML" | "DOCX has no document body")) => {
            return Ok(Model::empty(msg));
        }
        other => other?,
    };
    #[cfg(test)]
    {
        cx.model.trace.body_lines = _body_lines;
    }
    if settings
        .as_ref()
        .and_then(|s| s.flag("displayBackgroundShape"))
        .unwrap_or(false)
    {
        cx.model.paper = root
            .child("background")
            .and_then(|b| cx.sheet.theme.color(b, "color"));
    }
    if cx.model.sections.is_empty() || cx.section_start < cx.model.blocks.len() {
        cx.section(None)
    }
    if cx.model.blocks.is_empty() {
        cx.model.warn("No visible DOCX paragraphs");
    }
    let mut parts: Vec<_> = pkg
        .story_parts()
        .filter(|(kind, _)| matches!(*kind, "header" | "footer" | "footnotes" | "endnotes"))
        .collect();
    parts.sort_unstable();
    parts.dedup();
    for (kind, name) in parts.into_iter().take(96) {
        cx.base = name;
        cx.field.clear();
        if stop() {
            return Err("Cancelled");
        }
        let Some(root) = pkg.xml(name).and_then(node::tree) else {
            continue;
        };
        if kind == "header" || kind == "footer" {
            let mut story = vec![];
            cx.children(&root, &mut story, 0)?;
            cx.model.stories.insert(name.into(), story);
        } else {
            for note in root.children.iter().take(65536) {
                if !matches!(note.attr("type").as_ref(), "" | "normal")
                    || note.name
                        != if kind == "endnotes" {
                            "endnote"
                        } else {
                            "footnote"
                        }
                {
                    continue;
                }
                let Some(id) = note
                    .int("id")
                    .filter(|i| *i >= 0)
                    .and_then(|n| n.checked_add(1))
                else {
                    continue;
                };
                let id = if kind == "endnotes" { -id } else { id };
                cx.note = Some(id);
                let mut content = vec![];
                cx.children(note, &mut content, 0)?;
                cx.model.notes.insert(id, content);
            }
            cx.note = None;
        }
    }
    for section in &mut cx.model.sections {
        for key in section.header.iter_mut().chain(&mut section.footer) {
            if !cx.model.stories.contains_key(key) {
                key.clear();
            }
        }
    }
    let endnotes = notes::number_stories(
        &mut cx.model,
        &cx.note_styles,
        &cx.section_notes,
        stop,
        &mut cx.spent,
    )?;
    #[cfg(test)]
    {
        cx.model.trace.endnotes.clone_from(&endnotes);
        cx.model.trace.bytes = cx.spent;
        cx.model.trace.fonts = std::mem::take(&mut cx.sheet.font_trace);
    }
    for id in endnotes {
        if let Some(mut blocks) = cx.model.notes.remove(&id) {
            if !blocks.is_empty() {
                cx.model.endnotes.get_or_insert(cx.model.blocks.len());
            }
            cx.model.blocks.append(&mut blocks)
        }
    }
    if let Some(last) = cx.model.sections.last_mut() {
        last.end = cx.model.blocks.len()
    }
    if pkg.unverified {
        cx.model.warn(crate::formats::zip::UNVERIFIED);
    }
    for note in cx.sheet.warnings {
        cx.model.warn(note);
    }
    if cx.sheet.style_cycle.get() {
        cx.model
            .warn("Circular style inheritance has been cut short");
    }
    Ok(cx.model)
}
#[derive(Default)]
struct FieldState {
    instruction: String,
    reading: bool,
    skip: bool,
}
struct Parser<'a> {
    pkg: &'a Package,
    base: &'a str,
    sheet: Sheet<'a>,
    list: Numbers<'a>,
    model: Model,
    gutter_top: bool,
    spent: usize,
    stop: &'a dyn Fn() -> bool,
    field: Vec<FieldState>,
    note: Option<i32>,
    note_styles: [notes::Style; 2],
    section_notes: Vec<[notes::Style; 2]>,
    section_start: usize,
    shapes: usize,
    charts: objects::Charts<'a>,
    diagrams: HashMap<(&'a str, u32, u32), (Graphic, Vec<lines::Item>)>,
    chart_points: usize,
    art_bytes: usize,
    box_depth: usize,
    vml_types: vml::Types,
    table_text: Vec<&'a E<'a>>,
    box_style: (bool, Option<crate::vector::Pixel>),
    theme_xml: Option<E<'a>>,
}
fn field(instr: &str, pkg: &Package, cached: &str, totals: &mut bool) -> Option<Inline> {
    let mut words = instr.split_whitespace();
    let name = words.next()?;
    if name.eq_ignore_ascii_case("TITLE") {
        return pkg.title.clone().map(Inline::Text);
    }
    if name.eq_ignore_ascii_case("AUTHOR") {
        return pkg.author.clone().map(Inline::Text);
    }
    let kind = if name.eq_ignore_ascii_case("PAGE") {
        FieldKind::Page
    } else if name.eq_ignore_ascii_case("NUMPAGES") {
        FieldKind::Pages
    } else if name.eq_ignore_ascii_case("SECTIONPAGES") {
        FieldKind::SectionPages
    } else {
        return None;
    };
    let mut format = FieldFormat::Inherit;
    if words.any(|s| s == r"\*") {
        format = match words.next() {
            Some("roman") => FieldFormat::LowerRoman,
            Some("ROMAN" | "Roman") => FieldFormat::UpperRoman,
            Some("alphabetic") => FieldFormat::LowerLetter,
            Some("ALPHABETIC" | "Alphabetic") => FieldFormat::UpperLetter,
            Some("Arabic" | "arabic") => FieldFormat::Decimal,
            _ => FieldFormat::Inherit,
        };
    }
    *totals |= kind != FieldKind::Page;
    let shown = if cached.len() <= 32 && cached.bytes().all(|c| c.is_ascii_digit()) {
        cached
    } else {
        ""
    };
    Some(Inline::Field(Field { kind, format }, shown.into()))
}
impl Parser<'_> {
    fn charge(&mut self, n: usize) -> Result<()> {
        if (self.stop)() {
            return Err("Cancelled");
        }
        self.spent = self.spent.saturating_add(n);
        if self.spent > 128 * 1024 * 1024 {
            return Err("DOCX model limit");
        }
        Ok(())
    }
    fn body(&mut self, e: &E<'_>) -> Result<()> {
        self.charge(64)?;
        if e.cut {
            self.model
                .warn("A document block exceeded the XML budget and was cut short");
        }
        if self.model.blocks.len() >= BLOCKS {
            return Err("DOCX block limit");
        }
        match (e.ns, e.name) {
            (Ns::Word, "p") => {
                let p = self.paragraph(e)?;
                let section = e.child("pPr").and_then(|t| t.child("sectPr"));
                self.model.blocks.push(Block::Para(Box::new(p)));
                if let Some(s) = section {
                    self.section(Some(s))
                }
            }
            (Ns::Word, "tbl") => {
                let t = self.table(e, 0)?;
                self.model.blocks.push(Block::Table(Box::new(t)));
            }
            (Ns::Word, "sectPr") => {
                // Keep a final explicit section after a paragraph break.
                // Its empty mark points to the last real source paragraph.
                if !self.model.blocks.is_empty() && self.section_start == self.model.blocks.len() {
                    let line = self
                        .model
                        .blocks
                        .iter()
                        .rev()
                        .find_map(|b| match b {
                            Block::Para(p) => Some(p.line),
                            _ => None,
                        })
                        .unwrap_or(0);
                    let style = self.sheet.paragraph(None);
                    let mark = self.sheet.font(style.run.clone());
                    self.charge(512)?;
                    self.model.blocks.push(Block::Para(Box::new(Paragraph {
                        line,
                        style: self.sheet.shared_style(style),
                        mark,
                        runs: vec![],
                    })));
                }
                self.section(Some(e));
            }
            (Ns::Word, "del" | "moveFrom" | "sdtPr" | "altChunk") => (),
            _ => {
                for c in &e.children {
                    self.body(c)?
                }
            }
        }
        Ok(())
    }
    fn children(&mut self, e: &E<'_>, out: &mut Vec<Block>, depth: u8) -> Result<()> {
        for c in &e.children {
            match (c.ns, c.name) {
                (Ns::Word, "p") => out.push(Block::Para(Box::new(self.paragraph(c)?))),
                (Ns::Word, "tbl") if depth < TABLE_DEPTH => {
                    out.push(Block::Table(Box::new(self.table(c, depth)?)))
                }
                (Ns::Word, "tbl") => {
                    // Flatten the rest without another table layout frame.
                    self.model
                        .warn("Nested table limit. Deep cells are shown as paragraphs");
                    let mut pending = vec![c];
                    while let Some(part) = pending.pop() {
                        match (part.ns, part.name) {
                            (Ns::Word, "p") => {
                                out.push(Block::Para(Box::new(self.paragraph(part)?)))
                            }
                            (
                                Ns::Word,
                                "tr" | "tc" | "tbl" | "sdt" | "sdtContent" | "ins" | "customXml"
                                | "moveTo",
                            ) => pending.extend(part.children.iter().rev()),
                            _ => (),
                        }
                    }
                }
                (Ns::Word, "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo")
                | (Ns::Markup, "AlternateContent") => self.children(c, out, depth)?,
                _ => (),
            }
        }
        Ok(())
    }
    fn section(&mut self, e: Option<&E<'_>>) {
        if self.model.sections.len() >= 4096 {
            return;
        }
        let mut s = Section {
            end: self.model.blocks.len(),
            ..Default::default()
        };
        if let Some(prev) = self.model.sections.last() {
            s.header.clone_from(&prev.header);
            s.footer.clone_from(&prev.footer)
        }
        if let Some(e) = e {
            if let Some(page) = e.child("pgSz") {
                s.w = page.pt("w").unwrap_or(s.w);
                s.h = page.pt("h").unwrap_or(s.h);
            }
            if let Some(m) = e.child("pgMar") {
                for (i, k) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    s.margins[i] = m.pt(k).unwrap_or(s.margins[i]);
                }
                let side = if self.gutter_top {
                    0
                } else if e.flag("rtlGutter").unwrap_or(false) {
                    1
                } else {
                    3
                };
                s.margins[side] =
                    s.margins[side].abs() + m.pt("gutter").unwrap_or(0.).clamp(0., 1584.);
                s.head = m.pt("header").unwrap_or(36.);
                s.foot = m.pt("footer").unwrap_or(36.);
            }
            if let Some(n) = e.child("pgNumType") {
                s.number = n.int("start").map(|n| n.clamp(0, 32767) as usize);
                s.format = n.attr("fmt").chars().take(64).collect();
            }
            s.start = match e.get("type").as_ref() {
                "oddPage" => Start::Odd,
                "evenPage" => Start::Even,
                "continuous" => Start::Continuous,
                "nextColumn" => Start::Column,
                _ => Start::Next,
            };
            s.first = e.flag("titlePg").unwrap_or(false);
            if let Some(grid) = e.child("docGrid")
                && matches!(
                    grid.attr("type").as_ref(),
                    "lines" | "linesAndChars" | "snapToChars"
                )
            {
                s.pitch = grid.pt("linePitch").unwrap_or(0.)
            }
            for r in &e.children {
                let target = match r.name {
                    "headerReference" => &mut s.header,
                    "footerReference" => &mut s.footer,
                    _ => continue,
                };
                let i = match r.attr("type").as_ref() {
                    "first" => 1,
                    "even" => 2,
                    _ => 0,
                };
                if let Some(path) = self.pkg.link(self.base, &r.relationship("id")) {
                    target[i] = path.to_owned()
                }
            }
        }
        let columns = e.and_then(|n| n.child("cols"));
        let equal =
            columns.is_none_or(|n| !matches!(n.attr("equalWidth").as_ref(), "0" | "false" | "off"));
        geometry(&mut s, equal, columns);
        self.section_notes
            .push(notes::Style::section(&self.note_styles, e));
        self.section_start = s.end;
        self.model.sections.push(s)
    }
    fn paragraph(&mut self, e: &E<'_>) -> Result<Paragraph> {
        self.charge(512)?;
        let pr = e.child("pPr");
        let mut style = self.sheet.paragraph(pr);
        style.no_wrap = self.box_style.0;
        if let Some(c) = self.box_style.1
            && pr
                .and_then(|p| p.child("rPr"))
                .and_then(|r| r.child("color"))
                .is_none()
        {
            style.run.color = c;
        }
        for props in &self.table_text {
            self.sheet.theme.character(&mut style.run, props);
        }
        self.charge(style.tabs.len() * 16)?;
        let mut runs = vec![];
        if let Some((mut label, font, suffix)) = self.list.label(&mut style, &self.sheet.theme) {
            if let Some(pr) = pr {
                self.sheet.theme.paragraph(&mut style, pr)
            }
            if suffix == Some(' ') {
                label.push(' ')
            }
            self.charge(label.len() + 192)?;
            let font = self.sheet.font(font);
            if !label.is_empty() {
                runs.push(Run {
                    font: font.clone(),
                    content: Inline::Text(label.into()),
                });
            }
            if suffix == Some('\t') {
                runs.push(Run {
                    font,
                    content: Inline::Tab(None),
                })
            }
        }
        let mark = self
            .sheet
            .font(self.sheet.run(&style.run, pr.and_then(|p| p.child("rPr"))));
        let mut p = Paragraph {
            style: self.sheet.shared_style(style),
            mark,
            runs,
            line: e.origin,
        };
        for c in &e.children {
            self.inline(c, &mut p, None, 0)?
        }
        self.normalize_runs(&mut p.runs)?;
        self.sheet
            .itemize(&mut p.runs, &mut self.spent, self.stop)?;
        Ok(p)
    }
    fn normalize_runs(&mut self, runs: &mut Vec<Run>) -> Result<()> {
        const LIMIT: usize = 2048;
        let compatible = |a: &Run, b: &Run| {
            matches!(a.content, Inline::Text(_))
                && matches!(b.content, Inline::Text(_))
                && Arc::ptr_eq(&a.font.face, &b.font.face)
                && a.font.fmt == b.font.fmt
        };
        if !runs
            .iter()
            .any(|r| matches!(&r.content, Inline::Text(t) if t.len()>LIMIT || t.is_empty()))
            && !runs.windows(2).any(|pair| compatible(&pair[0], &pair[1]))
        {
            return Ok(());
        }
        let mut items = std::mem::take(runs).into_iter().peekable();
        while let Some(run) = items.next() {
            let Inline::Text(ref text) = run.content else {
                runs.push(run);
                continue;
            };
            // Join once per group before splitting, including combining marks
            // which arrived in a separate XML run from their base character.
            let mut merged = std::borrow::Cow::Borrowed(text.as_ref());
            while let Some(next) = items.next_if(|other| compatible(&run, other)) {
                if let Inline::Text(t) = next.content {
                    merged.to_mut().push_str(&t);
                }
            }
            let mut rest = merged.as_ref();
            while !rest.is_empty() {
                let end = run_end(rest, LIMIT);
                if end < rest.len() {
                    self.charge(64)?;
                }
                runs.push(Run {
                    font: run.font.clone(),
                    content: Inline::Text(rest[..end].into()),
                });
                rest = &rest[end..];
            }
        }
        Ok(())
    }
    fn inline(
        &mut self,
        e: &E<'_>,
        p: &mut Paragraph,
        active: Option<Arc<Font>>,
        depth: u8,
    ) -> Result<()> {
        if depth >= 32 {
            return Ok(());
        }
        let mut font = active.unwrap_or_else(|| p.mark.clone());
        let push = |p: &mut Paragraph, content, font: &Arc<Font>| {
            p.runs.push(Run {
                font: font.clone(),
                content,
            })
        };
        match (e.ns, e.name) {
            (
                Ns::Word,
                "pPr"
                | "rPr"
                | "del"
                | "delText"
                | "moveFrom"
                | "sdtPr"
                | "lastRenderedPageBreak"
                | "commentReference",
            ) => return Ok(()),
            (Ns::Word, "r") => {
                let r = self.sheet.run(&p.style.run, e.child("rPr"));
                if r.hidden {
                    return Ok(());
                }
                font = self.sheet.text_font(r, e);
                self.charge(128)?
            }
            (Ns::Word, "fldChar") => {
                match e.attr("fldCharType").as_ref() {
                    "begin" => {
                        if self.field.len() < FIELD_DEPTH {
                            self.field.push(FieldState {
                                reading: true,
                                ..Default::default()
                            })
                        }
                    }
                    "separate" => {
                        if let Some((f, outer)) = self.field.split_last_mut()
                            && f.reading
                        {
                            f.reading = false;
                            // An instruction can contain a field of its own.
                            // Its result belongs to the code, not to the page.
                            if !outer.iter().any(|field| field.reading || field.skip)
                                && let Some(item) =
                                    field(&f.instruction, self.pkg, "", &mut self.model.totals)
                            {
                                push(p, item, &font);
                                f.skip = true
                            }
                        }
                    }
                    "end" => {
                        if let Some(f) = self.field.pop()
                            && f.reading
                            && !self.field.iter().any(|field| field.reading || field.skip)
                            && let Some(item) =
                                field(&f.instruction, self.pkg, "", &mut self.model.totals)
                        {
                            push(p, item, &font);
                        }
                    }
                    _ => (),
                }
                return Ok(());
            }
            (Ns::Word, "instrText") => {
                if let Some(f) = self.field.last_mut()
                    && f.instruction.len() < 4096
                {
                    f.instruction.extend(e.text.chars().take(4096))
                }
                return Ok(());
            }
            (Ns::Word, "fldSimple") if !self.field.iter().any(|f| f.reading || f.skip) => {
                let shown = e.find("t").map_or("", |t| t.text.trim());
                if let Some(item) = field(&e.attr("instr"), self.pkg, shown, &mut self.model.totals)
                {
                    let run = self.sheet.run(&font.fmt, e.find("rPr"));
                    push(p, item, &self.sheet.font(run));
                    return Ok(());
                }
            }
            (Ns::Word, "t") if self.field.last().is_some_and(|f| f.skip) => {
                let s = e.text.trim();
                if s.len() <= 32
                    && !s.is_empty()
                    && s.chars().all(|c| c.is_ascii_digit())
                    && let Some(run) = p.runs.last_mut()
                    && let Inline::Field(_, shown) = &mut run.content
                {
                    *shown = s.into();
                    run.font = font
                }
                return Ok(());
            }
            _ if self.field.iter().any(|f| f.reading || f.skip) => return Ok(()),
            (Ns::Word, "t") => {
                self.charge(e.text.len() + 64)?;
                if !e.text.is_empty() {
                    push(p, Inline::Text(e.text.as_ref().into()), &font)
                }
                return Ok(());
            }
            (Ns::Word, "pgNum") => push(
                p,
                Inline::Field(
                    Field {
                        kind: FieldKind::Page,
                        format: FieldFormat::Inherit,
                    },
                    "".into(),
                ),
                &font,
            ),
            (Ns::Word, "tab") => push(p, Inline::Tab(None), &font),
            (Ns::Word, "ptab") => push(
                p,
                Inline::Tab(Some(PositionTab {
                    align: Align::parse(&e.attr("alignment")),
                    indent: e.attr("relativeTo") == "indent",
                    leader: Tab::leader(&e.attr("leader")),
                })),
                &font,
            ),
            (Ns::Word, "cr" | "br") => {
                let kind = match e.attr("type").as_ref() {
                    "page" => Break::Page,
                    "column" => Break::Column,
                    _ => match e.attr("clear").as_ref() {
                        "left" => Break::ClearLeft,
                        "right" => Break::ClearRight,
                        "all" => Break::ClearAll,
                        _ => Break::Line,
                    },
                };
                push(p, Inline::Break(kind), &font);
            }
            (Ns::Word, "softHyphen" | "noBreakHyphen") => push(
                p,
                Inline::Text(
                    if e.name == "softHyphen" {
                        "\u{ad}"
                    } else {
                        "‑"
                    }
                    .into(),
                ),
                &font,
            ),
            (Ns::Word, "sym") => {
                if let Ok(cp) = u32::from_str_radix(&e.attr("char"), 16)
                    && let Some(ch) = char::from_u32(cp)
                {
                    let mut f = font.fmt.clone();
                    if !e.attr("font").is_empty() {
                        f.family = style::key(&e.attr("font"))
                    }
                    push(p, Inline::Text(ch.to_string().into()), &self.sheet.font(f))
                }
            }
            // Only a body reference creates a note. A *Ref inside a
            // note is its label, not another reference into the story.
            (Ns::Word, "footnoteReference" | "endnoteReference")
                if self.note.is_some() || self.base != self.pkg.main || self.box_depth != 0 =>
            {
                return Ok(());
            }
            (Ns::Word, "footnoteReference" | "endnoteReference" | "footnoteRef" | "endnoteRef") => {
                let end = e.name.starts_with("end");
                let id = self.note.or_else(|| {
                    e.int("id")
                        .filter(|n| *n >= 0)
                        .and_then(|n| n.checked_add(1))
                        .map(|id| if end { -id } else { id })
                });
                if let Some(id) = id {
                    let mut f = font.fmt.clone();
                    f.note_mark = true;
                    let custom =
                        matches!(e.attr("customMarkFollows").as_ref(), "1" | "true" | "on");
                    push(p, Inline::NoteMark(id, custom), &self.sheet.font(f));
                }
            }
            (Ns::Word, "drawing" | "pict" | "object") | (Ns::Math, "oMath" | "oMathPara") => {
                if matches!(e.name, "pict" | "object") {
                    self.vml_types.record(e);
                    if e.name == "pict" && e.children.iter().all(|c| c.name == "shapetype") {
                        return Ok(());
                    }
                }
                self.shapes += 1;
                if self.shapes > 4096 {
                    return Err("DOCX object limit");
                }
                let mut obj = objects::parse(
                    e,
                    self.base,
                    self.pkg,
                    &mut self.charts,
                    &mut self.sheet,
                    &font,
                );
                if obj.float.is_some() && e.find("wrapTight").is_some() {
                    self.model
                        .warn("A tight wrap was approximated by a rectangle");
                }
                if let Graphic::Chart(chart) = &obj.graphic {
                    if let Some(left) = self.chart_points.checked_sub(chart.points) {
                        self.chart_points = left;
                    } else {
                        self.model.warn("Too many chart points in the document");
                        obj.graphic = Graphic::Placeholder;
                    }
                }
                if self.box_depth < 4 && matches!(e.name, "pict" | "object") {
                    self.drawing(e, self.base, &mut obj)?;
                } else if self.box_depth < 4 && matches!(obj.graphic, Graphic::Placeholder) {
                    if let Some(diagram) = e.find("relIds") {
                        self.diagram(diagram, &mut obj)?;
                    } else if e.find("spPr").is_some()
                        || e.find("wgp").is_some()
                        || e.find("grpSp").is_some()
                    {
                        self.drawing(e, self.base, &mut obj)?;
                    }
                }
                if matches!(obj.graphic, Graphic::Placeholder) {
                    self.model
                        .warn("Unsupported drawing shown as a placeholder");
                }
                self.charge(
                    512 + match &obj.graphic {
                        Graphic::Chart(c) => c.cost(),
                        Graphic::Shape(items) => items.len() * 256,
                        Graphic::Composite(items, pics) => (items.len() + pics.len()) * 256,
                        Graphic::WordArt { .. } | Graphic::Equation(_) => {
                            obj.boxes.iter().map(lines::Item::cost).sum()
                        }
                        _ => 0,
                    },
                )?;
                push(p, Inline::Object(Arc::new(obj)), &font);
                return Ok(());
            }
            _ => (),
        }
        for c in &e.children {
            self.inline(c, p, Some(font.clone()), depth + 1)?
        }
        Ok(())
    }

    fn diagram(&mut self, d: &E<'_>, obj: &mut Object) -> Result<()> {
        let base = match self.pkg.diagram(self.base, &d.relationship("dm")) {
            Ok(base) => base,
            Err(msg) => {
                self.model.warn(msg);
                return Ok(());
            }
        };
        let key = (base, obj.w.to_bits(), obj.h.to_bits());
        if let Some((graphic, boxes)) = self.diagrams.get(&key) {
            obj.graphic = graphic.clone();
            obj.boxes.clone_from(boxes);
            obj.rotate = 0.;
            self.charge(obj.boxes.iter().map(lines::Item::cost).sum())?;
        } else if let Some(src) = self
            .pkg
            .xml(base)
            .filter(|s| s.len() <= 4 << 20 && s.len() <= self.art_bytes)
            && let Some(root) = node::tree(src)
        {
            self.art_bytes -= src.len();
            self.drawing(&root, base, obj)?;
            if self.diagrams.len() < 128 && obj.boxes.is_empty() {
                self.diagrams
                    .insert(key, (obj.graphic.clone(), obj.boxes.clone()));
            }
        } else {
            self.model.warn("Missing or oversized SmartArt drawing");
        }
        Ok(())
    }
    fn drawing_text(&mut self, body: &E<'_>, out: &mut Vec<Block>) -> Result<()> {
        for source in body.all("p") {
            let mut style = self.sheet.base.clone();
            style.no_wrap = self.box_style.0;
            style.run.color = self.box_style.1.unwrap_or(style.run.color);
            let pr = source.child("pPr");
            if let Some(pr) = pr {
                style.align = match pr.attr("algn").as_ref() {
                    "ctr" => Align::Center,
                    "r" => Align::Right,
                    "just" => Align::Justify,
                    _ => Align::Left,
                };
            }
            let mark = chart::text_font(&style.run, pr, &mut self.sheet);
            let mut p = Paragraph {
                style: self.sheet.shared_style(style),
                mark,
                runs: vec![],
                line: usize::MAX,
            };
            for r in &source.children {
                let content = if r.name == "br" {
                    Inline::Break(Break::Line)
                } else if let Some(n) = r.child("t") {
                    self.charge(128 + n.text.len())?;
                    Inline::Text(n.text.as_ref().into())
                } else {
                    continue;
                };
                p.runs.push(Run {
                    font: chart::text_font(&p.mark.fmt, Some(r), &mut self.sheet),
                    content,
                });
            }
            self.normalize_runs(&mut p.runs)?;
            self.sheet
                .itemize(&mut p.runs, &mut self.spent, self.stop)?;
            out.push(Block::Para(Box::new(p)));
        }
        Ok(())
    }
    fn drawing(&mut self, e: &E<'_>, base: &str, obj: &mut Object) -> Result<()> {
        self.box_depth += 1;
        let frames = if matches!(e.name, "pict" | "object") {
            vml::read(e, obj, &self.vml_types, &mut self.sheet, &mut self.model)
        } else {
            draw::drawing_in(
                e,
                obj,
                &self.sheet.theme,
                self.theme_xml.as_ref().and_then(|r| r.find("fmtScheme")),
                Some((self.pkg, base)),
                &mut |note| self.model.warn(note),
            )
        };
        for frame in frames {
            let mut story = vec![];
            let save = std::mem::take(&mut self.field);
            let prev = std::mem::replace(&mut self.box_style, (frame.no_wrap, frame.color));
            if frame.body.name == "txBody" {
                self.drawing_text(frame.body, &mut story)?;
            } else {
                self.children(frame.body, &mut story, 0)?;
            }
            let mut budget = 20000;
            if cap_box(&mut story, &mut budget, &mut self.model) {
                self.model.warn("a text box with too much text was cut");
            }
            self.box_style = prev;
            #[cfg(test)]
            self.model
                .trace
                .box_lines
                .extend(story.iter().filter_map(|b| match b {
                    Block::Para(p) => Some(p.line),
                    _ => None,
                }));
            #[cfg(test)]
            self.model
                .trace
                .box_marks
                .extend(story.iter().filter_map(|b| match b {
                    Block::Para(p) => Some(p.mark.fmt.color),
                    _ => None,
                }));
            self.field = save;
            let area = lines::Area {
                width: frame.rect.w,
                rules: self.model.rules,
                pitch: 0.,
                page: lines::PageNumber {
                    value: 1,
                    format: "decimal",
                },
                x: 0.,
                y: 0.,
                obstacles: &[],
            };
            #[cfg(test)]
            self.model.trace.box_widths.push(area.width);
            let mut budget = 128 * 1024;
            let layout = table::story(&story, area, &mut budget, true)?;
            let y = frame.rect.y + frame.align * (frame.rect.h - layout.height).max(0.);
            let m = frame.transform * crate::vector::Matrix::translate(frame.rect.x, y);
            self.charge(layout.cost())?;
            obj.boxes.extend(layout.ops.iter().map(|it| it.at(m)));
        }
        self.box_depth -= 1;
        Ok(())
    }

    fn table(&mut self, e: &E<'_>, depth: u8) -> Result<Table> {
        let pr = e.child("tblPr");
        let theme = &self.sheet.theme;
        let grid = e
            .child("tblGrid")
            .map(|g| {
                g.all("gridCol")
                    .take(63)
                    .map(|c| c.pt("w").unwrap_or(1.).max(1.))
                    .collect()
            })
            .unwrap_or_default();
        let mut table = Table {
            auto: pr
                .and_then(|p| p.child("tblLayout"))
                .is_none_or(|n| n.attr("type") != "fixed")
                .then(Default::default),
            grid,
            width: width(pr.and_then(|p| p.child("tblW"))),
            rows: vec![],
            align: pr.map_or(Align::Left, |p| Align::parse(&p.get("jc"))),
            indent: pr.and_then(|p| p.child("tblInd")?.pt("w")).unwrap_or(0.),
        };
        let mut default = [0., 5.4, 0., 5.4];
        let mut borders = Borders::default();
        let mut inner = [Border::default(); 2];
        let table_style = pr.map(|v| v.get("tblStyle")).unwrap_or_default();
        let chain = self.sheet.chain(&table_style);
        let look = pr.and_then(|p| p.child("tblLook"));
        let flags = look
            .and_then(|v| u16::from_str_radix(&v.val(), 16).ok())
            .unwrap_or_default();
        let set = |name, bit: u16| match look.map(|v| v.attr(name)).as_deref() {
            Some("1" | "true" | "on") => true,
            Some("0" | "false" | "off") => false,
            _ => flags & bit != 0,
        };
        let first_row = set("firstRow", 32);
        let last_row = set("lastRow", 64);
        let first_col = set("firstColumn", 128);
        let last_col = set("lastColumn", 256);
        let horizontal = !set("noHBand", 512);
        let vertical = !set("noVBand", 1024);
        let conditions = chain
            .iter()
            .flat_map(|s| s.all("tblStylePr"))
            .take(64)
            .map(|n| (n.attr("type"), n))
            .collect::<Vec<_>>();
        for props in chain.iter().filter_map(|s| s.child("tblPr")).chain(pr) {
            default = margins(props.child("tblCellMar"), default);
            let Some(n) = props.child("tblBorders") else {
                continue;
            };
            theme.borders(&mut borders, n);
            for (i, k) in ["insideH", "insideV"].iter().enumerate() {
                if let Some(b) = n.child(k) {
                    inner[i] = theme.border(b)
                }
            }
        }
        // Only a cell covering the same grid columns in the preceding
        // row can continue a merge. Keep the origin's explicit bottom
        // border, including an explicit 'nil' hiding the table default.
        let mut merge = [None::<(usize, usize, bool)>; 63];
        let mut header = true;
        let rows = e.all("tr").count();
        // A declared grid grows for additional cells, never for an
        // oversized span. With no grid, infer column positions from spans.
        let columns = if table.grid.is_empty() {
            63
        } else {
            let mut n = table.grid.len();
            for tr in e.all("tr").take(50000) {
                let outside = |key| {
                    tr.child("trPr")
                        .and_then(|p| p.num(key))
                        .unwrap_or(0)
                        .clamp(0, 63) as usize
                };
                n = n.max(
                    outside("gridBefore") + tr.all("tc").take(63).count() + outside("gridAfter"),
                );
                if n >= 63 {
                    break;
                }
            }
            n.min(63)
        };
        for (ri, tr) in e.all("tr").take(50000).enumerate() {
            let previous = std::mem::replace(&mut merge, [None; 63]);
            let pr = tr.child("trPr");
            let h = pr.and_then(|p| p.child("trHeight"));
            header &= pr.and_then(|v| v.flag("tblHeader")).unwrap_or(false);
            let mut row = Row {
                cells: vec![],
                header,
                cant_split: pr.and_then(|p| p.flag("cantSplit")).unwrap_or(false),
                height: h.and_then(|x| x.pt("val")).unwrap_or(0.).max(0.),
                exact: h.is_some_and(|v| v.attr("hRule") == "exact"),
                line: tr.row_origin(),
            };
            let mut col = pr
                .and_then(|p| p.num("gridBefore"))
                .unwrap_or(0)
                .clamp(0, columns as i32 - 1) as usize;
            let count = tr.all("tc").count();
            for (ci, tc) in tr.all("tc").take(63).enumerate() {
                self.charge(256)?;
                if col >= columns {
                    break;
                }
                let pr = tc.child("tcPr");
                let mut shaded = None;
                let saved = std::mem::take(&mut self.table_text);
                for (kind, n) in &conditions {
                    let applies = match kind.as_ref() {
                        "wholeTable" => true,
                        "firstRow" => first_row && ri == 0,
                        "lastRow" => last_row && ri + 1 == rows,
                        "firstCol" => first_col && ci == 0,
                        "lastCol" => last_col && ci + 1 == count,
                        "band1Horz" | "band2Horz" => {
                            horizontal
                                && (!first_row || ri > 0)
                                && (ri - usize::from(first_row)) % 2
                                    == usize::from(kind.starts_with("band2"))
                        }
                        "band1Vert" | "band2Vert" => {
                            vertical
                                && (!first_col || ci > 0)
                                && (ci - usize::from(first_col)) % 2
                                    == usize::from(kind.starts_with("band2"))
                        }
                        _ => false,
                    };
                    if applies {
                        if let Some(fill) = n.child("tcPr").and_then(|p| p.child("shd")) {
                            shaded = Some(self.sheet.theme.shading(fill));
                        }
                        if let Some(props) = n.child("rPr") {
                            self.table_text.push(props);
                        }
                    }
                }
                let span = pr
                    .and_then(|n| n.num("gridSpan"))
                    .unwrap_or(1)
                    .clamp(1, (columns - col) as i32) as usize;
                let mut cell = Cell {
                    col,
                    span,
                    row_span: 1,
                    width: width(pr.and_then(|n| n.child("tcW"))),
                    padding: margins(pr.and_then(|p| p.child("tcMar")), default),
                    vertical: match pr.map(|p| p.get("vAlign")).as_deref() {
                        Some("center") => Align::Center,
                        Some("bottom") => Align::Right,
                        _ => Align::Left,
                    },
                    bg: pr
                        .and_then(|p| p.child("shd"))
                        .map(|n| self.sheet.theme.shading(n))
                        .or(shaded)
                        .unwrap_or(EMPTY),
                    borders: std::array::from_fn(|i| {
                        if [ri == 0, ci + 1 == count, ri + 1 == rows, ci == 0][i] {
                            borders[i]
                        } else {
                            inner[i % 2]
                        }
                    }),
                    diagonals: None,
                    rotate: match pr.map(|p| p.get("textDirection")).as_deref() {
                        Some("btLr") => -1,
                        Some("tbRl" | "tbRlV") => 1,
                        _ => 0,
                    },
                    content: vec![],
                };
                let edges = pr.and_then(|p| p.child("tcBorders"));
                if let Some(n) = edges {
                    let theme = &self.sheet.theme;
                    theme.borders(&mut cell.borders, n);
                    let diagonals = ["tl2br", "tr2bl"].map(|name| {
                        n.child(name)
                            .map_or_else(Border::default, |e| theme.border(e))
                    });
                    if diagonals.iter().any(|b| b.width > 0.) {
                        cell.diagonals = Some(Box::new(diagonals))
                    }
                }
                if let Some(v) = pr.and_then(|p| p.child("vMerge")) {
                    if v.val() != "restart"
                        && let Some((a, b, override_bottom)) = previous[col]
                        && let Some(origin) = table.rows.get_mut(a).and_then(|r| r.cells.get_mut(b))
                        && origin.span == span
                    {
                        merge[col] = previous[col];
                        origin.row_span += 1;
                        if ri + 1 == rows && !override_bottom {
                            origin.borders[2] = borders[2];
                        }
                        cell.row_span = 0;
                    } else {
                        merge[col] = Some((
                            table.rows.len(),
                            ci,
                            edges.is_some_and(|n| n.child("bottom").is_some()),
                        ))
                    }
                }
                if cell.row_span > 0 {
                    self.children(tc, &mut cell.content, depth + 1)?;
                    if cell.content.is_empty() {
                        self.charge(512)?;
                        let style = self.sheet.paragraph(None);
                        let mark = self.sheet.font(style.run.clone());
                        let line = if tc.origin == usize::MAX {
                            usize::MAX
                        } else {
                            tc.origin.saturating_sub(1)
                        };
                        cell.content.push(Block::Para(Box::new(Paragraph {
                            style: self.sheet.shared_style(style),
                            mark,
                            runs: vec![],
                            line,
                        })));
                    }
                }
                self.table_text = saved;
                row.cells.push(cell);
                col += span;
            }
            if !row.cells.is_empty() {
                // Zero entries are resolved by the column fitter. Record the
                // grid extent even where w:tblGrid was omitted.
                if col > table.grid.len() {
                    table.grid.resize(col, 0.);
                }
                table.rows.push(row);
            }
        }
        Ok(table)
    }
}
/// Split only at a UTF-8 boundary. An adversarial all-mark sequence
/// must still make progress and respect the scalar limit.
// Charge text in reading order. Keep later paragraphs after cutting a
// single long line. A table that does not fit as a whole is omitted.
fn cap_box(blocks: &mut Vec<Block>, left: &mut usize, model: &mut Model) -> bool {
    for (i, b) in blocks.iter_mut().enumerate() {
        match b {
            Block::Table(t) => {
                if t.rows
                    .iter_mut()
                    .flat_map(|r| r.cells.iter_mut())
                    .any(|cell| cap_box(&mut cell.content, left, model))
                {
                    blocks.truncate(i);
                    return true;
                }
            }
            Block::Para(p) => {
                let mut line = 1000;
                let mut cut = false;
                p.runs.retain_mut(|run| match &mut run.content {
                    Inline::Text(s) => {
                        let n = s.chars().count();
                        let keep = (*left).min(n);
                        *left -= keep;
                        cut |= keep < n;
                        let keep = if p.style.no_wrap {
                            if keep > line {
                                model.warn("a text box line too long to show whole was cut");
                            }
                            let size = line.min(keep);
                            line -= size;
                            size
                        } else {
                            keep
                        };
                        if keep < n {
                            *s = s.chars().take(keep).collect::<String>().into();
                        }
                        keep != 0
                    }
                    Inline::Break(_) => {
                        line = 1000;
                        !cut
                    }
                    _ => !cut,
                });
                if cut {
                    blocks.truncate(i + 1);
                    return true;
                }
            }
        }
    }
    false
}
fn run_end(s: &str, limit: usize) -> usize {
    if s.len() <= limit {
        return s.len();
    }
    let Some((at, next)) = s.char_indices().nth(limit) else {
        return s.len();
    };
    let mark = |ch: char| crate::width::char_width(ch) == 0 && !ch.is_control();
    if mark(next)
        && let Some((base, _)) = s[..at].char_indices().rfind(|&(_, ch)| !mark(ch))
        && base > 0
    {
        return base;
    }
    at
}

#[test]
fn text_runs_split_at_scalar_boundaries_and_bound_mark_only_input() {
    assert_eq!(run_end("αβγ\u{301}x", 3), "αβ".len());
    assert_eq!(run_end("中日a", 2), "中日".len());
    assert_eq!(run_end(&"\u{301}".repeat(3000), 2048), 4096);
}
/// Apply the same dimension limits to supplied and inherited defaults,
/// then size columns relative to the remaining body width.
pub(super) fn geometry(s: &mut Section, equal: bool, columns: Option<&E<'_>>) {
    use lines::{grid, pt};
    // Reserve half an inch of body wherever possible. Fit both margins
    // together on the layout grid, preserving their ratio and the total.
    fn fit(total: f32, a: f32, b: f32) -> (f32, f32) {
        let a = grid(a.abs().min(total));
        let b = grid(b.abs().min(total));
        let room = (grid(total) - grid(36.)).max(0);
        if a + b <= room {
            return (pt(a), pt(b));
        }
        let first = units::scale(a, room, a + b).clamp(0, room);
        (pt(first), pt(room - first))
    }
    s.w = s.w.clamp(7.2, 1584.);
    s.h = s.h.clamp(7.2, 1584.);
    s.pitch = s.pitch.clamp(0., s.h);
    s.head = s.head.clamp(0., s.h);
    s.foot = s.foot.clamp(0., s.h);
    let [t, r, b, l] = s.margins;
    let (l, r) = fit(s.w, l, r);
    let (t, b) = fit(s.h, t, b);
    s.margins = [t, r, b, l];
    let width = grid(s.w) - grid(l) - grid(r);
    s.cols = vec![(pt(width), 0.)];
    let Some(cols) = columns else { return };
    const LIMIT: usize = 45;
    s.separator = matches!(cols.attr("sep").as_ref(), "true" | "1" | "on");
    let mut sizes = Vec::new();
    if !equal {
        for col in cols.all("col").take(LIMIT) {
            if let Some(w) = col.pt("w") {
                sizes.push((grid(w), grid(col.pt("space").unwrap_or(0.).max(0.))));
            }
        }
    }
    if sizes.is_empty() {
        let count = cols.int("num").unwrap_or(1).clamp(1, LIMIT as i32) as i64;
        let gap = grid(cols.pt("space").unwrap_or(36.).max(0.)).min(width);
        let w = (width - (count - 1) * gap) / count;
        sizes.resize(count as usize, (w, gap));
    }
    sizes.last_mut().unwrap().1 = 0;
    let mut remaining = width;
    for &(w, gap) in &sizes {
        if w <= 0 || w > remaining || gap > remaining - w {
            return;
        }
        remaining -= w + gap;
    }
    s.cols = sizes.into_iter().map(|(w, gap)| (pt(w), pt(gap))).collect();
}

#[test]
fn section_fits_asymmetric_margins_and_rejects_overfull_columns() {
    let mut s = Section {
        w: 108.,
        h: 24.,
        margins: [-120., 48., 20., -96.],
        ..Default::default()
    };
    let cols = node::tree("<w:cols w:num='3' w:space='600'/>");
    geometry(&mut s, true, cols.as_ref());
    assert_eq!(s.margins, [0., 24., 0., 48.]);
    assert_eq!(s.cols, [(36., 0.)]);
    assert_eq!((s.head, s.foot), (24., 24.));
    let twice = s.clone();
    geometry(&mut s, true, cols.as_ref());
    assert!(s == twice);
}
fn margins(e: Option<&E<'_>>, mut padding: [f32; 4]) -> [f32; 4] {
    if let Some(m) = e {
        for (i, k) in ["top", "right", "bottom", "left"].iter().enumerate() {
            if let Some(x) = m.child(k).and_then(|n| n.pt("w")) {
                padding[i] = x.clamp(0., 200.)
            }
        }
    }
    padding
}
/// Negative values are fractions of the available column.
pub(super) fn width(n: Option<&E<'_>>) -> f32 {
    let Some(n) = n else { return 0. };
    match n.attr("type").as_ref() {
        "pct" => {
            -(units::percent(&n.attr("w"), 50)
                .unwrap_or(0)
                .clamp(0, 50_000) as f32
                / 5000.)
        }
        "auto" | "nil" => 0.,
        _ => n.pt("w").unwrap_or(0.).max(0.),
    }
}
