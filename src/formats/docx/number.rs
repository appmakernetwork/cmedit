//! List numbers are resolved in document order, before pagination. Each
//! concrete w:num has its own nine counters and restart overrides.
use super::{model::*, node::Element as E, style::Theme, *};

pub fn format(n: usize, kind: &str) -> String {
    let n = n.min(99_999_999);
    match kind {
        "lowerLetter" | "upperLetter" if n > 0 => {
            let base = if kind == "lowerLetter" { b'a' } else { b'A' };
            let c = (base + ((n - 1) % 26) as u8) as char;
            c.to_string().repeat(n.div_ceil(26).min(64))
        }
        "lowerRoman" | "upperRoman" if n > 0 && n <= 3999 => {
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
        "none" => String::new(),
        _ => n.to_string(),
    }
}
type Override<'a> = (Option<i32>, Option<&'a E<'a>>);
pub struct Numbers<'a> {
    levels: HashMap<(i32, usize), &'a E<'a>>,
    nums: HashMap<i32, i32>,
    overrides: HashMap<(i32, usize), Override<'a>>,
    counters: HashMap<i32, [Option<usize>; 9]>,
}
impl<'a> Numbers<'a> {
    pub fn new(root: Option<&'a E<'a>>) -> Self {
        let mut out = Self {
            levels: HashMap::new(),
            nums: HashMap::new(),
            overrides: HashMap::new(),
            counters: HashMap::new(),
        };
        if let Some(root) = root {
            for n in root.children.iter().take(8192) {
                if n.name == "abstractNum"
                    && let Some(id) = n.int("abstractNumId")
                {
                    for lv in n.all("lvl").take(9) {
                        let i = lv.int("ilvl").unwrap_or(0).clamp(0, 8) as usize;
                        out.levels.insert((id, i), lv);
                    }
                } else if n.name == "num"
                    && let (Some(id), Some(a)) = (n.int("numId"), n.num("abstractNumId"))
                {
                    out.nums.insert(id, a);
                    for lv in n.all("lvlOverride").take(9) {
                        let i = lv.int("ilvl").unwrap_or(0).clamp(0, 8) as usize;
                        out.overrides
                            .insert((id, i), (lv.num("startOverride"), lv.child("lvl")));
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
            .max(0) as usize
    }
    pub fn label(
        &mut self,
        p: &mut ParagraphStyle,
        theme: &Theme,
    ) -> Option<(String, Format, Option<char>)> {
        let id = p.numbering?;
        let level = p.level;
        let n = self.level(id, level)?;
        let mut counters = self.counters.get(&id).copied().unwrap_or_default();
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
        self.counters.insert(id, counters);
        if n.get("numFmt") == "none" {
            return None;
        }
        if let Some(pr) = n.child("pPr") {
            theme.paragraph(p, pr)
        }
        let mut r = p.run.clone();
        if let Some(pr) = n.child("rPr") {
            theme.character(&mut r, pr)
        }
        let pattern = n.get("lvlText");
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
                let kind = self
                    .level(id, j)
                    .map(|v| v.get("numFmt"))
                    .unwrap_or_default();
                s += &format(
                    num,
                    if n.flag("isLgl") == Some(true) {
                        "decimal"
                    } else {
                        &kind
                    },
                );
            } else {
                s.push(match ch {
                    '\u{f0b7}' => '•',
                    '\u{f0a7}' => '▪',
                    _ => ch,
                })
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
