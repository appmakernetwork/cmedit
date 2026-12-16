//! Numbering continues across instances of the same abstract list. Each
//! instance can restart specific levels on first use, before pagination.
use super::{
    model::*,
    node::Element as E,
    style::{Sheet, Theme},
    *,
};
use std::collections::HashSet;

pub fn format(n: usize, kind: &str) -> String {
    signed(n.min(99_999_999) as i64, kind)
}
pub fn signed(n: i64, kind: &str) -> String {
    if n < 0 && !matches!(kind, "none" | "bullet") {
        return n.to_string();
    }
    let n = n.max(0) as usize;
    match kind {
        "lowerLetter" | "upperLetter" if (1..=780).contains(&n) => {
            let base = if kind == "lowerLetter" { b'a' } else { b'A' };
            let c = (base + ((n - 1) % 26) as u8) as char;
            c.to_string().repeat(n.div_ceil(26))
        }
        "lowerRoman" | "upperRoman" if (1..=32767).contains(&n) => {
            let mut x = n;
            let mut text = String::new();
            for (value, s) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while x >= value {
                    text += s;
                    x -= value
                }
            }
            if kind == "lowerRoman" {
                text.make_ascii_lowercase()
            }
            text
        }
        "decimalZero" => format!("{n:02}"),
        "chicago" if (1..=16).contains(&n) => {
            ["*", "†", "‡", "\u{a7}"][(n - 1) % 4].repeat(n.div_ceil(4))
        }
        "none" | "bullet" => String::new(),
        _ => n.to_string(),
    }
}
type Override<'a> = (Option<i32>, Option<&'a E<'a>>);
pub struct Numbers<'a> {
    levels: HashMap<(i32, usize), &'a E<'a>>,
    nums: HashMap<i32, i32>,
    overrides: HashMap<(i32, usize), Override<'a>>,
    counters: HashMap<i32, [Option<usize>; 9]>,
    used: HashSet<i32>,
}
impl<'a> Numbers<'a> {
    pub fn new(root: Option<&'a E<'a>>, sheet: &Sheet<'_>) -> Self {
        let mut out = Self {
            levels: HashMap::new(),
            nums: HashMap::new(),
            overrides: HashMap::new(),
            counters: HashMap::new(),
            used: HashSet::new(),
        };
        if let Some(root) = root {
            let mut definitions = HashSet::new();
            let mut linked = HashMap::new();
            for n in root.children.iter().take(8192) {
                if n.name == "abstractNum"
                    && let Some(id) = n.int("abstractNumId")
                    && definitions.insert(id)
                {
                    let style = n.get("numStyleLink");
                    if !style.is_empty()
                        && style.len() <= 512
                        && let Some(num) = sheet
                            .chain(style.trim())
                            .into_iter()
                            .rev()
                            .find_map(|s| s.child("pPr")?.child("numPr")?.num("numId"))
                    {
                        linked.insert(id, num);
                    }
                    for lv in n.all("lvl").take(9) {
                        if let Some(i @ 0..=8) = lv.int("ilvl") {
                            out.levels.entry((id, i as usize)).or_insert(lv);
                        }
                    }
                } else if n.name == "num"
                    && let (Some(id), Some(a)) = (n.int("numId"), n.num("abstractNumId"))
                    && !out.nums.contains_key(&id)
                {
                    out.nums.insert(id, a);
                    for lv in n.all("lvlOverride").take(9) {
                        let Some(i @ 0..=8) = lv.int("ilvl") else {
                            continue;
                        };
                        out.overrides
                            .insert((id, i as usize), (lv.num("startOverride"), lv.child("lvl")));
                    }
                }
            }
            // Follow numbering styles once, never once per paragraph. Resolve
            // all the links against the original map so cycles are deterministic.
            out.nums.retain(|_, id| definitions.contains(id));
            if !linked.is_empty() {
                let targets = linked
                    .into_iter()
                    .filter_map(|(id, num)| Some((id, *out.nums.get(&num)?)))
                    .collect::<HashMap<_, _>>();
                for id in out.nums.values_mut() {
                    let mut seen = [0; 32];
                    for i in 0..seen.len() {
                        let Some(&next) = targets.get(id) else { break };
                        if seen[..i].contains(id) {
                            break;
                        }
                        seen[i] = *id;
                        *id = next;
                    }
                }
            }
        }
        out
    }
    fn level(&self, id: i32, i: usize) -> Option<&'a E<'a>> {
        self.overrides
            .get(&(id, i))
            .and_then(|v| v.1)
            .or_else(|| self.levels.get(&(*self.nums.get(&id)?, i)).copied())
    }
    fn first(&self, id: i32, i: usize) -> usize {
        self.overrides
            .get(&(id, i))
            .and_then(|v| v.0)
            .or_else(|| self.level(id, i)?.num("start"))
            .unwrap_or(1)
            .clamp(0, 32767) as usize
    }
    pub fn label(
        &mut self,
        p: &mut ParagraphStyle,
        theme: &Theme,
    ) -> Option<(String, Format, Option<char>)> {
        let id = p.numbering?;
        let source = *self.nums.get(&id)?;
        let level = p.level.unwrap_or_else(|| {
            if p.key.is_empty() {
                return 0;
            }
            (0..9)
                .find(|&i| {
                    self.level(id, i)
                        .is_some_and(|e| e.get("pStyle") == p.key.as_ref())
                })
                .unwrap_or(0)
        });
        let n = self.level(id, level)?;
        let mut counters = self.counters.get(&source).copied().unwrap_or_default();
        if self.used.insert(id) {
            for (i, c) in counters.iter_mut().enumerate() {
                if self.overrides.get(&(id, i)).is_some_and(|o| o.0.is_some()) {
                    *c = None;
                }
            }
        }
        let count = counters[level].map_or_else(|| self.first(id, level), |x| x + 1);
        counters[level] = Some(count);
        for (j, x) in counters.iter_mut().enumerate().skip(level + 1) {
            let restart = self
                .level(id, j)
                .and_then(|v| v.num("lvlRestart"))
                .unwrap_or(j as i32);
            if restart > level as i32 {
                *x = None
            }
        }
        self.counters.insert(source, counters);
        // A missing or hidden number still owns its indentation, tab stop
        // and suffix. Only the placeholder's text is empty for numFmt=none.
        if let Some(pr) = n.child("pPr") {
            theme.paragraph(p, pr)
        }
        let mut r = p.run.clone();
        if let Some(pr) = n.child("rPr") {
            theme.character(&mut r, pr)
        }
        let pattern = if n
            .child("lvlText")
            .is_some_and(|t| matches!(t.attr("null").as_ref(), "true" | "1" | "on"))
        {
            "".into()
        } else {
            n.get("lvlText")
        };
        if pattern.len() > 1024 {
            return None;
        }
        let mut s = String::new();
        let mut chars = pattern.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '%'
                && let Some(i) = chars.peek().and_then(|x| x.to_digit(10)).filter(|&i| i > 0)
            {
                chars.next();
                let j = i as usize - 1;
                let num = counters[j].unwrap_or_else(|| self.first(id, j));
                let def = self.level(id, j);
                let kind = def.map(|v| v.get("numFmt")).unwrap_or_default();
                s += &format(
                    num,
                    if n.flag("isLgl") == Some(true) {
                        "decimal"
                    } else if kind == "custom"
                        && def
                            .and_then(|v| v.child("numFmt"))
                            .is_some_and(|f| f.attr("format").trim().starts_with('0'))
                    {
                        "decimalZero"
                    } else {
                        &kind
                    },
                );
            } else {
                s.push(ch)
            }
            if s.len() > 1024 {
                return None;
            }
        }
        let suffix = match n.get("suff").as_ref() {
            "space" => Some(' '),
            "nothing" => None,
            _ => Some('\t'),
        };
        Some((s, r, suffix))
    }
}
