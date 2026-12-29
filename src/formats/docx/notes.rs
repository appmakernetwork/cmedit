//! A section's note properties follow its text in the XML. Resolve the
//! raised references only after reading the section and note definitions.
use super::{model::*, node::Element, *};
use std::collections::HashSet;
#[derive(Clone)]
pub(super) struct Style {
    format: Arc<str>,
    start: usize,
    restart: Restart,
}
#[derive(Clone, Copy, PartialEq)]
enum Restart {
    Continuous,
    Page,
    Section,
}
impl Style {
    pub fn defaults(s: Option<&Element<'_>>) -> [Self; 2] {
        let base = ["decimal", "lowerRoman"].map(|kind| Self {
            format: kind.into(),
            start: 1,
            restart: Restart::Continuous,
        });
        Self::section(&base, s)
    }
    pub fn section(base: &[Self; 2], s: Option<&Element<'_>>) -> [Self; 2] {
        std::array::from_fn(|i| {
            let mut style = base[i].clone();
            if let Some(n) =
                s.and_then(|s| s.child(if i == 0 { "footnotePr" } else { "endnotePr" }))
            {
                let fmt = n.get("numFmt");
                if !fmt.is_empty() && fmt.len() <= 64 {
                    style.format = fmt.as_ref().into();
                }
                if let Some(k) = n.num("numStart") {
                    style.start = k.max(0) as usize;
                }
                style.restart = match n.get("numRestart").as_ref() {
                    "eachSect" => Restart::Section,
                    "eachPage" => Restart::Page,
                    "continuous" => Restart::Continuous,
                    _ => style.restart,
                };
            }
            style
        })
    }
}
fn walk(blocks: &mut [Block], f: &mut impl FnMut(&mut Paragraph) -> Result<()>) -> Result<()> {
    for block in blocks {
        match block {
            Block::Para(p) => f(p)?,
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                    walk(&mut cell.content, f)?;
                }
            }
        }
    }
    Ok(())
}
pub(super) fn number_stories(
    m: &mut Model,
    defaults: &[Style; 2],
    styles: &[[Style; 2]],
    stop: &dyn Fn() -> bool,
    spent: &mut usize,
) -> Result<Vec<i32>> {
    let known = m.notes.keys().copied().collect::<HashSet<_>>();
    let mut labels = HashMap::<i32, Arc<str>>::new();
    let mut endings = vec![];
    let mut next = [defaults[0].start, defaults[1].start];
    let mut seen: [HashMap<i32, usize>; 2];
    let mut from = 0;
    let mut dangling = false;
    for (index, section) in m.sections.iter().enumerate() {
        let properties = styles.get(index).unwrap_or(defaults);
        for i in 0..2 {
            if properties[i].restart != Restart::Continuous {
                next[i] = properties[i].start;
            }
        }
        // Repeated endnotes share a number within a section. Footnotes
        // can also restart at an explicit page break inside a paragraph.
        seen = Default::default();
        let to = section.end;
        walk(&mut m.blocks[from..to], &mut |p| {
            if stop() {
                return Err("Cancelled");
            }
            if !p
                .runs
                .iter()
                .any(|r| matches!(r.content, Inline::NoteMark(..) | Inline::Break(Break::Page)))
                && !p.style.new_page
            {
                return Ok(());
            }
            let reset = |next: &mut [usize; 2], seen: &mut [HashMap<i32, usize>; 2]| {
                for i in 0..2 {
                    if properties[i].restart == Restart::Page {
                        next[i] = properties[i].start;
                        seen[i] = HashMap::new();
                    }
                }
            };
            if p.style.new_page {
                reset(&mut next, &mut seen);
            }
            let old = std::mem::take(&mut p.runs);
            p.runs.reserve(old.len());
            for run in old {
                let Inline::NoteMark(id, custom) = run.content else {
                    if matches!(run.content, Inline::Break(Break::Page)) {
                        reset(&mut next, &mut seen);
                    }
                    p.runs.push(run);
                    continue;
                };
                let which = usize::from(id < 0);
                let linked = known.contains(&id);
                if !linked {
                    dangling = true;
                    if !known.is_empty() {
                        continue;
                    }
                }
                let n = *seen[which].entry(id).or_insert_with(|| {
                    if custom {
                        return 0;
                    }
                    let n = next[which];
                    next[which] += 1;
                    n
                });
                #[cfg(test)]
                if id < 0 && linked {
                    m.trace.end_refs.push((index, id, n));
                }
                let label: Arc<str> = if custom {
                    "".into()
                } else {
                    number::format(n, &properties[which].format).into()
                };
                if linked && let std::collections::hash_map::Entry::Vacant(v) = labels.entry(id) {
                    v.insert(label.clone());
                    if id < 0 {
                        endings.push(id);
                    }
                }
                if !label.is_empty() && which == 0 && properties[which].restart == Restart::Page {
                    m.page_notes.insert(
                        id,
                        (properties[which].start, properties[which].format.clone()),
                    );
                }
                if !label.is_empty() {
                    p.runs.push(Run {
                        font: run.font.clone(),
                        content: Inline::Text(label),
                    });
                }
                if linked {
                    *spent = spent.saturating_add(64);
                    if *spent > 128 * 1024 * 1024 {
                        return Err("DOCX model limit");
                    }
                    p.runs.push(Run {
                        font: run.font,
                        content: Inline::Note(id),
                    });
                }
            }
            Ok(())
        })?;
        from = to;
    }
    for (&id, blocks) in &mut m.notes {
        walk(blocks, &mut |p| {
            if stop() {
                return Err("Cancelled");
            }
            p.runs.retain_mut(|r| {
                if matches!(r.content, Inline::NoteMark(..)) {
                    let Some(label) = labels.get(&id).filter(|s| !s.is_empty()) else {
                        return false;
                    };
                    r.content = Inline::Text(label.clone());
                }
                true
            });
            Ok(())
        })?;
    }
    if dangling {
        m.warn("Some note references had no corresponding note");
    }
    // Unreferenced endnotes must not appear as extra document content.
    m.notes.retain(|id, _| *id >= 0 || labels.contains_key(id));
    Ok(endings)
}
