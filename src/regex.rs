//! Small line-oriented Thompson NFA. Ordered threads give capture and
//! greedy/lazy precedence. Every program counter is visited at most once per
//! input position in a search, including nested repetitions of empty groups.
use crate::buffer::is_word;
use std::sync::Arc;
const MAX_INST: usize = 20_000;
const MAX_LINE: usize = 1_000_000;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug)]
enum Atom {
    Any,
    Range(char, char),
    Escape(char),
    Class(bool, Arc<[Atom]>),
}
impl Atom {
    fn literal(c: char) -> Self {
        Self::Range(c, c)
    }
    fn test(&self, c: char, case: bool) -> bool {
        let norm = |ch: char| {
            if case {
                ch
            } else {
                ch.to_lowercase().next().unwrap()
            }
        };
        match self {
            Self::Any => true,
            Self::Range(a, b) => (norm(*a)..=norm(*b)).contains(&norm(c)),
            Self::Escape(k) => match k {
                'd' => c.is_ascii_digit(),
                'D' => !c.is_ascii_digit(),
                's' => c.is_whitespace(),
                'S' => !c.is_whitespace(),
                'w' => is_word(c),
                'W' => !is_word(c),
                _ => false,
            },
            Self::Class(neg, items) => *neg != items.iter().any(|a| a.test(c, case)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Assert {
    Start,
    End,
    Boundary(bool),
}
enum Expr {
    Match(Atom),
    Check(Assert),
    Group(usize, Box<Expr>),
    Seq(Vec<Expr>),
    Alt(Vec<Expr>),
    Repeat(Box<Expr>, usize, Option<usize>, bool),
}
struct Parser {
    s: Vec<char>,
    i: usize,
    groups: usize,
}
impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn pop(&mut self) -> Result<char> {
        let c = self.peek().ok_or("Unexpected end of expression")?;
        self.i += 1;
        Ok(c)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn number(&mut self) -> Result<Option<usize>> {
        let mut n = 0;
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            n = n * 10 + self.pop()?.to_digit(10).unwrap() as usize;
            if n > MAX_INST {
                return Err("Repetition too large");
            }
        }
        Ok((self.i != start).then_some(n))
    }
    fn escape(&mut self) -> Result<Atom> {
        let c = self.pop()?;
        Ok(match c {
            'w' | 'W' | 's' | 'S' | 'd' | 'D' => Atom::Escape(c),
            'n' => Atom::literal('\n'),
            't' => Atom::literal('\t'),
            'r' => Atom::literal('\r'),
            _ => Atom::literal(c),
        })
    }
    fn class_item(&mut self) -> Result<Atom> {
        if self.eat('\\') {
            self.escape()
        } else {
            Ok(Atom::literal(self.pop()?))
        }
    }
    fn class(&mut self) -> Result<Expr> {
        let neg = self.eat('^');
        let mut items = vec![];
        while !self.eat(']') {
            let x = self.class_item()?;
            if self.peek() == Some('-') && self.s.get(self.i + 1) != Some(&']') {
                self.i += 1;
                match (x, self.class_item()?) {
                    (Atom::Range(a, _), Atom::Range(b, _)) if a <= b => {
                        items.push(Atom::Range(a, b))
                    }
                    _ => return Err("Invalid class range"),
                }
            } else {
                items.push(x)
            }
        }
        if items.is_empty() {
            return Err("Empty character class");
        }
        Ok(Expr::Match(Atom::Class(neg, items.into())))
    }
    fn atom(&mut self, depth: usize) -> Result<Expr> {
        Ok(match self.pop()? {
            '(' => {
                let plain = self.eat('?');
                if plain && !self.eat(':') {
                    return Err("Unsupported group");
                }
                if !plain {
                    self.groups += 1
                }
                let id = self.groups;
                let inner = self.alt(depth + 1)?;
                if !self.eat(')') {
                    return Err("Missing )");
                }
                if plain || id > 9 {
                    inner
                } else {
                    Expr::Group(id, Box::new(inner))
                }
            }
            '[' => return self.class(),
            '.' => Expr::Match(Atom::Any),
            '^' => Expr::Check(Assert::Start),
            '$' => Expr::Check(Assert::End),
            '\\' if self.eat('b') => Expr::Check(Assert::Boundary(true)),
            '\\' if self.eat('B') => Expr::Check(Assert::Boundary(false)),
            '\\' => Expr::Match(self.escape()?),
            '*' | '+' | '?' => return Err("Unexpected quantifier"),
            c => Expr::Match(Atom::literal(c)),
        })
    }
    fn quant(&mut self, body: Expr) -> Result<Expr> {
        let (lo, hi) = if self.eat('*') {
            (0, None)
        } else if self.eat('+') {
            (1, None)
        } else if self.eat('?') {
            (0, Some(1))
        } else if self.eat('{') {
            let n = self.number()?;
            let range = if self.eat(',') {
                (n.unwrap_or(0), self.number()?)
            } else {
                (n.ok_or("Missing repetition count")?, n)
            };
            if !self.eat('}') || range.1.is_some_and(|m| m < range.0) {
                return Err("Invalid repetition");
            }
            range
        } else {
            return Ok(body);
        };
        Ok(Expr::Repeat(Box::new(body), lo, hi, !self.eat('?')))
    }
    fn alt(&mut self, depth: usize) -> Result<Expr> {
        if depth > 64 {
            return Err("Groups nested too deeply");
        }
        let mut branches = vec![];
        loop {
            let mut terms = vec![];
            while !matches!(self.peek(), None | Some(')' | '|')) {
                let a = self.atom(depth)?;
                terms.push(self.quant(a)?);
            }
            branches.push(Expr::Seq(terms));
            if !self.eat('|') {
                break;
            }
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap())
        } else {
            Ok(Expr::Alt(branches))
        }
    }
}

#[derive(Debug)]
enum Inst {
    Read(Atom, usize),
    Guard(Assert, usize),
    Save(usize, usize),
    Fork(usize, usize),
    End,
}
struct Compiler {
    code: Vec<Inst>,
    fuel: usize,
}
impl Compiler {
    fn push(&mut self, op: Inst) -> Result<usize> {
        if self.code.len() >= MAX_INST {
            return Err("Pattern too large");
        }
        self.code.push(op);
        Ok(self.code.len() - 1)
    }
    // Compile backwards against an already-emitted continuation.
    fn emit(&mut self, e: &Expr, mut next: usize) -> Result<usize> {
        if self.fuel == 0 {
            return Err("Pattern too large");
        }
        self.fuel -= 1;
        match e {
            Expr::Match(a) => self.push(Inst::Read(a.clone(), next)),
            Expr::Check(g) => self.push(Inst::Guard(*g, next)),
            Expr::Seq(v) => {
                for e in v.iter().rev() {
                    next = self.emit(e, next)?
                }
                Ok(next)
            }
            Expr::Alt(v) => {
                let mut branch = self.emit(v.last().unwrap(), next)?;
                for item in v[..v.len() - 1].iter().rev() {
                    let pc = self.emit(item, next)?;
                    branch = self.push(Inst::Fork(pc, branch))?;
                }
                Ok(branch)
            }
            Expr::Group(n, e) => {
                let end = self.push(Inst::Save(2 * n + 1, next))?;
                let first = self.emit(e, end)?;
                self.push(Inst::Save(2 * n, first))
            }
            Expr::Repeat(e, lo, hi, greedy) => {
                let end = next;
                let fork = |body| {
                    if *greedy {
                        Inst::Fork(body, end)
                    } else {
                        Inst::Fork(end, body)
                    }
                };
                if let Some(hi) = hi {
                    for _ in *lo..*hi {
                        let body = self.emit(e, next)?;
                        next = self.push(fork(body))?;
                    }
                } else {
                    let split = self.push(Inst::End)?;
                    let body = self.emit(e, split)?;
                    self.code[split] = fork(body);
                    next = split;
                }
                for _ in 0..*lo {
                    next = self.emit(e, next)?
                }
                Ok(next)
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Thread {
    pc: usize,
    slots: [u32; 20],
}

#[derive(Debug)]
pub struct Regex {
    case: bool,
    start: usize,
    code: Vec<Inst>,
}

impl Regex {
    pub fn compile(pattern: &str, case: bool) -> Result<Self> {
        if pattern.len() > 8192 {
            return Err("Pattern too large");
        }
        let mut parser = Parser {
            s: pattern.chars().collect(),
            i: 0,
            groups: 0,
        };
        let e = parser.alt(0)?;
        if parser.peek().is_some() {
            return Err("Unexpected )");
        }
        let mut program = Compiler {
            code: vec![Inst::End],
            fuel: MAX_INST * 4,
        };
        let start = program.emit(&e, 0)?;
        Ok(Self {
            case,
            start,
            code: program.code,
        })
    }
    /// A match is provisional until all higher-priority threads die. Lower
    /// priority alternatives, including later start positions, can be dropped.
    fn scan(&self, s: &[char], mut visit: impl FnMut([u32; 20]) -> bool) {
        if s.len() > MAX_LINE {
            return;
        }
        let mut todo = Vec::<Thread>::new();
        let mut next = Vec::<Thread>::new();
        let mut seen = vec![0u64; self.code.len()];
        let mut generation = 0;
        let mut first = 0;
        while first <= s.len() {
            let mut best = None;
            let mut i = first;
            next.clear();
            loop {
                generation += 1;
                todo.clear();
                if best.is_none() {
                    let mut start = Thread {
                        pc: self.start,
                        slots: [u32::MAX; 20],
                    };
                    start.slots[0] = i as u32;
                    todo.push(start)
                }
                todo.extend(next.drain(..).rev());
                while let Some(mut t) = todo.pop() {
                    if seen[t.pc] == generation {
                        continue;
                    }
                    seen[t.pc] = generation;
                    match &self.code[t.pc] {
                        Inst::End => {
                            t.slots[1] = i as u32;
                            best = Some(t.slots);
                            break;
                        }
                        Inst::Read(atom, after) => {
                            if i < s.len() && atom.test(s[i], self.case) {
                                t.pc = *after;
                                next.push(t)
                            }
                        }
                        Inst::Guard(assert, after) => {
                            let ok = match assert {
                                Assert::Start => i == 0,
                                Assert::End => i == s.len(),
                                Assert::Boundary(want) => {
                                    ((i > 0 && is_word(s[i - 1])) != (i < s.len() && is_word(s[i])))
                                        == *want
                                }
                            };
                            if ok {
                                t.pc = *after;
                                todo.push(t)
                            }
                        }
                        Inst::Save(slot, after) => {
                            t.slots[*slot] = i as u32;
                            t.pc = *after;
                            todo.push(t)
                        }
                        Inst::Fork(a, b) => {
                            t.pc = *b;
                            todo.push(t);
                            t.pc = *a;
                            todo.push(t)
                        }
                    }
                }
                if i == s.len() || (next.is_empty() && best.is_some()) {
                    break;
                }
                i += 1;
            }
            let Some(capture) = best else { return };
            if !visit(capture) {
                return;
            }
            first = capture[1] as usize + usize::from(capture[1] == capture[0]);
        }
    }
    pub fn matches(&self, line: &str, limit: usize) -> Vec<(usize, usize)> {
        if line.len() > MAX_LINE && line.chars().count() > MAX_LINE || limit == 0 {
            return vec![];
        }
        let mut hits = Vec::new();
        self.scan(&line.chars().collect::<Vec<_>>(), |groups| {
            hits.push((groups[0] as usize, (groups[1] - groups[0]) as usize));
            hits.len() < limit
        });
        hits
    }

    pub fn replace(&self, line: &str, template: &str) -> Result<(usize, String)> {
        const MAX_OUTPUT: usize = 64 * 1024 * 1024;
        if line.len() > MAX_LINE && line.chars().count() > MAX_LINE {
            return Ok((0, line.into()));
        }
        let chars: Vec<_> = line.chars().collect();
        let mut output = String::new();
        let mut prev = 0;
        let mut count = 0;
        let mut overflow = false;
        self.scan(&chars, |slots| {
            count += 1;
            output.extend(&chars[prev..slots[0] as usize]);
            let mut it = template.chars().peekable();
            while let Some(c) = it.next() {
                if output.len() > MAX_OUTPUT {
                    overflow = true;
                    return false;
                }
                let group = match (c, it.peek().copied()) {
                    ('$' | '\\', Some(n @ '0'..='9')) => n as usize - '0' as usize,
                    ('$', Some('&')) => 0,
                    ('$', Some('$')) | ('\\', Some('\\')) => {
                        it.next();
                        output.push(c);
                        continue;
                    }
                    ('\\', Some('n')) => {
                        it.next();
                        output.push('\n');
                        continue;
                    }
                    ('\\', Some('t')) => {
                        it.next();
                        output.push('\t');
                        continue;
                    }
                    _ => {
                        output.push(c);
                        continue;
                    }
                };
                it.next();
                let (a, b) = (slots[group * 2] as usize, slots[group * 2 + 1] as usize);
                if let Some(s) = chars.get(a..b) {
                    output.extend(s)
                }
            }
            prev = slots[1] as usize;
            true
        });
        if overflow {
            return Err("Replacement output too large");
        }
        output.extend(&chars[prev..]);
        Ok((count, output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_patterns() {
        for (pattern, s, expected) in [
            ("foo", "a foo foo", vec![(2, 3), (6, 3)]),
            ("a.*b", "axxb yb", vec![(0, 7)]),
            (r"\d+", "ab12cd345", vec![(2, 2), (6, 3)]),
            ("[a-c]+", "aXbc", vec![(0, 1), (2, 2)]),
            ("[^0-9 ]+", "ab 12 cd", vec![(0, 2), (6, 2)]),
            ("^foo$", "foo", vec![(0, 3)]),
            ("^foo$", "xfoo", vec![]),
            ("cat|dog", "cat dog", vec![(0, 3), (4, 3)]),
            ("(ab)+", "ababc", vec![(0, 4)]),
            ("colou?r", "color colour", vec![(0, 5), (6, 6)]),
            (r"\bfoo\b", "foo food foo", vec![(0, 3), (9, 3)]),
            ("a{2,3}", "a aa aaaa", vec![(2, 2), (5, 3)]),
            ("<.*?>", "<a><b>", vec![(0, 3), (3, 3)]),
            ("ab|a", "ab", vec![(0, 2)]),
            ("a{2,4}?", "aaaa", vec![(0, 2), (2, 2)]),
        ] {
            assert_eq!(
                Regex::compile(pattern, true).unwrap().matches(s, 100),
                expected,
                "{pattern}"
            );
        }
        let test = Regex::compile("(a+)+b", true).unwrap();
        assert_eq!(test.matches(&("a".repeat(100) + "b"), 5), vec![(0, 101)]);
        assert!(test.matches(&"a".repeat(50000), 1).is_empty());
        assert!(Regex::compile("a(", true).is_err());
        assert!(Regex::compile("(a{9999}){9999}", true).is_err());
        assert_eq!(
            Regex::compile(r"(\w)+", true)
                .unwrap()
                .replace("abc x", "$1")
                .unwrap(),
            (2, "c x".into())
        );
        assert_eq!(
            Regex::compile(r"(\w+)@(\w+)", true)
                .unwrap()
                .replace("user@host x", "$2.$1")
                .unwrap(),
            (1, "host.user x".into())
        );
    }
}
