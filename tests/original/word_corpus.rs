//! DocxParseSpec corpusTests. Keep invalid ZIPs as bytes, never file paths.
//! All checks use the actual package and model readers. Only the clean
//! corpus is also compared with the original independent reflow oracle.
use super::*;
use crate::formats::{docx::lines, inflate, zip::original_archive::package_bytes};
use std::{
    collections::{BTreeSet, HashSet},
    time::{Duration, Instant},
};

type Issues = BTreeSet<&'static str>;
type Zip = Archive<Cursor<Vec<u8>>>;
const SAMPLES: [&str; 3] = [
    "t1_table_spans_borders.docx",
    "t2_footnotes_endnotes.docx",
    "t1_numbering_multilevel.docx",
];

/// Keep every failing file in the comparison even though the top-level
/// inventory deliberately abbreviates long diagnostics.
#[derive(Default)]
struct Errors(Vec<String>);
impl Errors {
    fn record(&mut self, name: &str, problem: impl std::fmt::Display) {
        self.0.push(format!("{name} {problem}"));
    }
    #[track_caller]
    fn check(self, t: &mut Checks, id: usize) {
        let crc = inflate::crc32(self.0.join("\n").as_bytes());
        if std::env::var_os("CMEDIT_ORIGINAL_VERBOSE").is_some() {
            for error in &self.0 {
                eprintln!("#{id} {error}")
            }
        }
        t.eq(id, (self.0.len(), crc, self.0.first()), (0, 0, None));
    }
}
pub(in crate::formats::docx) fn inputs() -> Zip {
    let packed = bytes("corpus.zip.zlib");
    let zip = inflate::zlib(&packed, 4 << 20).unwrap();
    Archive::open(Cursor::new(zip)).unwrap()
}
fn sane(s: &Section) -> bool {
    let [top, right, bottom, left] = s.margins;
    let w = s.w - left - right;
    let h = s.h - top - bottom;
    let used = s
        .cols
        .iter()
        .enumerate()
        .map(|(i, (width, gap))| width + if i + 1 < s.cols.len() { *gap } else { 0. })
        .sum::<f32>();
    (7.2..=1584.).contains(&s.w)
        && (7.2..=1584.).contains(&s.h)
        && s.margins.iter().all(|&d| d >= 0.)
        && w >= 36f32.min(s.w) - 0.001
        && h >= 36f32.min(s.h) - 0.001
        && [s.head, s.foot, s.pitch]
            .iter()
            .all(|&v| (0. ..=s.h).contains(&v))
        && (1..=45).contains(&s.cols.len())
        && s.cols.iter().all(|&(width, gap)| width > 0. && gap >= 0.)
        && used <= w + 0.001
}
fn table_ok(t: &Table) -> bool {
    let cols = t.grid.len();
    let mut headers = true;
    (1..=63).contains(&cols)
        && !t.rows.is_empty()
        && t.grid.iter().all(|&w| w >= 0.)
        && t.rows.iter().enumerate().all(|(index, row)| {
            let allowed = headers || !row.header;
            headers &= row.header;
            allowed
                && !row.cells.is_empty()
                && row.cells.iter().all(|c| {
                    c.span > 0
                        && c.col + c.span <= cols
                        && (c.row_span == 0) == c.content.is_empty()
                        && index + c.row_span.max(1) <= t.rows.len()
                })
                && row
                    .cells
                    .windows(2)
                    .all(|cs| cs[0].col + cs[0].span <= cs[1].col)
        })
}
fn embedded(o: &Object, pkg: &Package) -> bool {
    if let Graphic::Image { data, .. } = &o.graphic
        && !pkg.contains_payload(data)
    {
        return false;
    }
    if let Graphic::Composite(_, pictures) = &o.graphic
        && pictures
            .iter()
            .any(|p| !pkg.contains_payload(&p.image.data))
    {
        return false;
    }
    o.boxes.iter().all(|it| match &it.op {
        lines::Op::Object(child) => embedded(child, pkg),
        _ => true,
    })
}
fn walk(blocks: &[Block], pkg: &Package, issues: &mut Issues, check_images: bool) -> usize {
    let mut count = blocks.len();
    for block in blocks {
        match block {
            Block::Table(table) => {
                if !table_ok(table) {
                    issues.insert("table");
                }
                for cell in table.rows.iter().flat_map(|r| &r.cells) {
                    count += walk(&cell.content, pkg, issues, check_images);
                }
            }
            Block::Para(p) => {
                if p.mark.fmt.family.is_empty()
                    || p.runs.iter().any(|r| r.font.fmt.family.is_empty())
                {
                    issues.insert("font");
                }
                if texts(p).any(|s| s.is_empty() || s.chars().count() > 2048) {
                    issues.insert("run");
                }
                // A Rust anchor owns its float. There cannot be a dangling
                // index, but a shared object cannot stand in for two anchors.
                let mut anchored = HashSet::new();
                for obj in items(p) {
                    if obj.float.is_some() && !anchored.insert(std::ptr::from_ref(obj)) {
                        issues.insert("anchor");
                    }
                    if check_images && !embedded(obj, pkg) {
                        issues.insert("image outside package");
                    }
                }
            }
        }
    }
    count
}
fn problems(pkg: &Package, m: &Model, check_images: bool) -> Issues {
    let mut problems = Issues::new();
    // Section starts are implicit. Check coverage through the last
    // source block, excluding the separately appended endnote story.
    let sections = &m.sections;
    let n = body(m).len();
    if sections.is_empty()
        || sections.windows(2).any(|s| s[0].end > s[1].end)
        || sections.last().is_none_or(|s| s.end != m.blocks.len())
        || (n != 0 && sections.len() >= 2 && sections[sections.len() - 2].end >= n)
    {
        problems.insert("sections");
    }
    if !sections.iter().all(sane) {
        problems.insert("geometry");
    }
    if sections
        .iter()
        .flat_map(|s| s.header.iter().chain(&s.footer))
        .any(|id| !id.is_empty() && !m.stories.contains_key(id))
    {
        problems.insert("header link");
    }
    let ids = ords(m);
    if !ids.is_sorted()
        || ids.first().is_some_and(|&x| x != 0)
        || ids.iter().any(|&x| x >= m.trace.body_lines)
    {
        problems.insert("ordinals");
    }
    let mut count = walk(body(m), pkg, &mut problems, check_images);
    let available = m
        .notes
        .keys()
        .chain(&m.trace.endnotes)
        .copied()
        .collect::<HashSet<_>>();
    if refs(body(m)).iter().any(|id| !available.contains(id)) {
        problems.insert("note link");
    }
    let end = &m.blocks[n..];
    for story in m
        .notes
        .values()
        .chain(m.stories.values())
        .map(Vec::as_slice)
        .chain([end])
    {
        if !non_body(story) {
            problems.insert("story ordinal");
        }
        if !refs(story).is_empty() {
            problems.insert("story reference");
        }
        count += walk(story, pkg, &mut problems, check_images);
    }
    if depth(body(m)) > 8 {
        problems.insert("table depth");
    }
    if count > 200001 {
        problems.insert("block limit");
    }
    problems
}
fn inspect(raw: &[u8], seconds: u64) -> super::super::Result<(Package, Model, Duration)> {
    let pkg = Package::read(Cursor::new(raw), &|| false)?;
    let start = Instant::now();
    let timeout = Duration::from_secs(seconds);
    let m = parse::document(&pkg, &|_, _, _| None, &|| start.elapsed() > timeout)?;
    let elapsed = start.elapsed();
    if elapsed > timeout {
        return Err("parse timeout");
    }
    Ok((pkg, m, elapsed))
}
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '•' | '\u{ad}' | '\u{e000}'..='\u{f8ff}'))
        .collect()
}
fn model_text(m: &Model) -> String {
    let mut out = String::new();
    for p in paragraphs(body(m)) {
        for (i, run) in p.runs.iter().enumerate() {
            // List labels and raised note marks are objects in DocModel.
            // Rust emits them as separate runs before the source/anchor.
            if i == 0 && p.style.numbering.is_some() && p.runs.len() > 1 {
                continue;
            }
            if run.font.fmt.note_mark
                && p.runs
                    .get(i + 1)
                    .is_some_and(|r| matches!(r.content, Inline::Note(_)))
            {
                continue;
            }
            if let Inline::Text(s) | Inline::Field(_, s) = &run.content {
                out.push_str(s)
            }
        }
    }
    norm(&out)
}
fn strip_math(mut xml: &str) -> String {
    let mut out = String::new();
    while let Some((before, rest)) = xml.split_once("<m:oMath") {
        out.push_str(before);
        let close = if rest.starts_with("Para") {
            "</m:oMathPara>"
        } else {
            "</m:oMath>"
        };
        let Some((tag, after)) = rest.split_once('>') else {
            return out;
        };
        if tag.ends_with('/') {
            xml = after
        } else if let Some((_, after)) = after.split_once(close) {
            xml = after
        } else {
            return out;
        }
    }
    out.push_str(xml);
    out
}

fn features(name: &str, m: &Model) -> Option<bool> {
    let ps = pars(m);
    let objects = super::super::original_word_model::objects(m);
    Some(match name{
        "t1_numbering_formats.docx"=>ps.iter().filter(|p| p.style.numbering.is_some() && p.runs.len()>1).count()>=7,
        "t1_table_spans_borders.docx"=>body(m).iter().any(|b| matches!(b,Block::Table(t) if t.rows.iter().flat_map(|r|&r.cells).any(|c|c.row_span>1))),
        "t1_headers_footers.docx"=>m.stories.len()>=3,
        "t2_footnotes_endnotes.docx"=>!m.notes.is_empty()&&!m.trace.endnotes.is_empty(),
        "t1_inline_images.docx"=>objects.iter().filter(|o|matches!(o.graphic,Graphic::Image{..})).count()>=2,
        "t25_chart_bar.docx"=>objects.iter().any(|o|matches!(o.graphic,Graphic::Chart(_))),
        "t25_math_omml.docx"=>objects.iter().filter(|o|matches!(o.graphic,Graphic::Equation(_))).count()>=3,
        "t2_float_square.docx"=>ps.iter().any(|p|items(p).iter().any(|o|o.float.is_some())),
        "t1_sections_pages.docx"=>m.sections.len()>=3,
        "t1_fields_page.docx"=>m.stories.values().flat_map(|s|paragraphs(s)).flat_map(|p|&p.runs).any(|r|matches!(r.content,Inline::Field(..))),
        "t1_styles_theme.docx"=>ps.iter().flat_map(|p|&p.runs).any(|r|matches!(r.content,Inline::Text(_))&&r.font.fmt.style.bold),
        _=>return None,
    })
}

fn validate(raw: &[u8], seconds: u64, images: bool) -> (Option<String>, Duration) {
    // The Haskell harness permits rejection of a broken central directory.
    // A ZIP that opened but failed to yield a Word model is a difference.
    if Archive::open(Cursor::new(raw)).is_err() {
        return (None, Duration::ZERO);
    }
    match inspect(raw, seconds) {
        Err(e) => (Some(e.to_owned()), Duration::ZERO),
        Ok((pkg, m, elapsed)) => {
            let issues = problems(&pkg, &m, images);
            ((!issues.is_empty()).then(|| format!("{issues:?}")), elapsed)
        }
    }
}
fn mutations(name: &str, raw: &[u8], parts: &str, errors: &mut Errors) -> usize {
    let mut doc = Archive::open(Cursor::new(raw)).unwrap();
    let paths = doc
        .entries
        .iter()
        .map(|e| e.name.clone())
        .collect::<Vec<_>>();
    let contents = paths
        .iter()
        .map(|s| doc.member(s).unwrap())
        .collect::<Vec<_>>();
    let mut count = 0;
    for part in parts.split('\t') {
        let i = paths.iter().position(|s| s == part).unwrap();
        let original = &contents[i];
        assert!(!original.is_empty());
        let mut cuts = (1..=6).map(|k| original.len() * k / 7).collect::<Vec<_>>();
        cuts.dedup();
        for op in ["truncate", "flip"] {
            for &at in &cuts {
                let mut changed = original.clone();
                if op == "truncate" {
                    changed.truncate(at)
                } else {
                    changed[at] ^= 0x5a
                }
                let mut files = paths
                    .iter()
                    .zip(&contents)
                    .map(|(n, data)| (n.as_str(), data.as_slice()))
                    .collect::<Vec<_>>();
                files[i].1 = &changed;
                let input = package_bytes(&files);
                count += 1;
                // Only the payload changed. This must still be a valid ZIP.
                assert!(Archive::open(Cursor::new(&input)).is_ok());
                if let (Some(e), _) = validate(&input, 5, false) {
                    errors.record(name, format!("{part} {op} {at} {e}"));
                }
            }
        }
    }
    count
}
fn check_text(xml: &str, m: &Model, want: &str) -> Option<String> {
    let light = reflow::read(&strip_math(xml), &|| false);
    let reflow = match light {
        Ok(r) => norm(&r.body.text()),
        Err(e) => return Some(e.to_string()),
    };
    let model = model_text(m);
    let mut reasons = vec![];
    for (source, got) in [("model", model), ("reflow", reflow)] {
        if want != got {
            let first = want
                .chars()
                .zip(got.chars())
                .take_while(|(l, r)| l == r)
                .count();
            let a = want.chars().skip(first).take(20).collect::<String>();
            let b = got.chars().skip(first).take(20).collect::<String>();
            reasons.push(format!(
                "{source} at {first} expected {a:?}, got {b:?} ({:08x})",
                inflate::crc32(got.as_bytes())
            ));
        }
    }
    (!reasons.is_empty()).then(|| reasons.join(", "))
}

pub(super) fn run(t: &mut Checks) {
    let mut zip = inputs();
    let files = zip
        .entries
        .iter()
        .map(|e| e.name.clone())
        .collect::<Vec<_>>();
    let mut checks: [Errors; 9] = Default::default();
    let mut counts = [0; 5];
    for path in files {
        let (folder, name) = path.split_once('/').unwrap();
        if folder == "reflow" {
            continue;
        }
        let raw = zip.member(&path).unwrap();
        match folder {
            "fixtures" => {
                counts[0] += 1;
                let oracle = zip.text(&format!("reflow/{name}")).unwrap();
                let mut fields = oracle.lines();
                let count: usize = fields.next().unwrap().parse().unwrap();
                let index: Vec<usize> = fields
                    .next()
                    .unwrap()
                    .split_whitespace()
                    .map(|n| n.parse().unwrap())
                    .collect();
                let parts = fields.next().unwrap();
                let want = fields.next().unwrap_or_default();
                if SAMPLES.contains(&name) {
                    counts[3] += mutations(name, &raw, parts, &mut checks[8])
                }
                let (pkg, m, _) = match inspect(&raw, 20) {
                    Ok(d) => d,
                    Err(e) => {
                        checks[0].record(name, e);
                        continue;
                    }
                };
                let issues = problems(&pkg, &m, false);
                if !issues.is_empty() {
                    checks[1].record(name, format!("{issues:?}"))
                }
                let xml = pkg.xml(&pkg.main).unwrap();
                let ordinals = ords(&m).into_iter().collect::<HashSet<_>>();
                let mapped = origins(xml);
                let valid = |ids: &[usize]| ids.iter().all(|id| ordinals.contains(id));
                if m.trace.body_lines != count
                    || !valid(&index)
                    || !mapped.as_ref().is_ok_and(|ids| valid(ids))
                {
                    checks[2].record(
                        name,
                        format!(
                            "count {}/{count}, reference subset {}, reflow subset {}",
                            m.trace.body_lines,
                            valid(&index),
                            mapped.as_ref().is_ok_and(|ids| valid(ids))
                        ),
                    );
                }
                if let Some(error) = check_text(xml, &m, want) {
                    checks[3].record(name, error)
                }
                if let Some(ok) = features(name, &m) {
                    counts[4] += 1;
                    if !ok {
                        checks[4].record(name, "missing feature")
                    }
                }
            }
            "hostile" | "fuzz" => {
                let hostile = folder == "hostile";
                counts[if hostile { 1 } else { 2 }] += 1;
                let (errors, elapsed) = validate(&raw, 10, hostile);
                if let Some(e) = errors {
                    checks[if hostile { 5 } else { 7 }].record(name, e)
                } else if hostile && elapsed > Duration::from_secs(5) {
                    checks[6].record(name, "exceeded 5 seconds")
                }
            }
            _ => panic!("unexpected corpus group {folder}"),
        }
    }
    assert_eq!(counts, [37, 34, 222, 420, 11]);
    for (i, check) in checks.into_iter().enumerate() {
        check.check(t, 10404 + i)
    }
}
