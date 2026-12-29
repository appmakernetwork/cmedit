//! Small line-oriented Thompson NFA. Ordered threads give capture and
//! greedy/lazy precedence. Every program counter is visited at most once per
//! input position in a search, including nested repetitions of empty groups.
use crate::{
    buffer::is_word,
    characters::{lower, upper},
};
use std::sync::Arc;
const MAX_INST: usize = 20_000;
const MAX_LINE: usize = 1_000_000;
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug)]
enum Atom {
    Any,
    Literal(char),
    Range(char, char),
    Escape(char),
    Class(bool, Arc<[Atom]>),
}
impl Atom {
    fn test(&self, c: char, case: bool) -> bool {
        let norm = |ch| if case { ch } else { lower(ch) };
        match self {
            Self::Any => true,
            Self::Literal(ch) => norm(*ch) == norm(c),
            // The original endpoints stay in place. Lowering both would
            // accidentally accept '_' in [0-Z] and exclude it from [A-z].
            Self::Range(a, b) => {
                let contains = |x| (*a..=*b).contains(&x);
                contains(c) || !case && (contains(lower(c)) || contains(upper(c)))
            }
            Self::Escape(k) => match k {
                'd' => c.is_ascii_digit(),
                'D' => !c.is_ascii_digit(),
                's' => crate::width::break_space(c),
                'S' => !crate::width::break_space(c),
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
            'n' => Atom::Literal('\n'),
            't' => Atom::Literal('\t'),
            'r' => Atom::Literal('\r'),
            _ => Atom::Literal(c),
        })
    }
    fn class(&mut self) -> Result<Expr> {
        let neg = self.eat('^');
        let mut items = vec![];
        // A leading ']' is literal, including immediately after '^'.
        while items.is_empty() || !self.eat(']') {
            let a = self.pop().map_err(|_| "Unterminated character class")?;
            if a == '\\' {
                items.push(self.escape()?);
            } else if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|&c| c != ']')
            {
                self.i += 1;
                let b = self.pop()?;
                items.push(Atom::Range(a.min(b), a.max(b)));
            } else {
                items.push(Atom::Literal(a));
            }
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
            c => Expr::Match(Atom::Literal(c)),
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
            // A smaller upper bound leaves just the mandatory copies.
            if !self.eat('}') {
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
        // The accepting instruction is separate from the pattern budget.
        if self.code.len() > MAX_INST {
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
struct Thread<const N: usize> {
    pc: usize,
    slots: [u32; N],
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
    /// Search-only threads need just the start and end slots. Only a
    /// replacement needs the nine captured groups. ASCII byte offsets are
    /// already character offsets, so those lines are borrowed directly.
    fn scan<const N: usize, C: Copy + Into<char>>(
        &self,
        s: &[C],
        stop: &dyn Fn() -> bool,
        mut visit: impl FnMut([u32; N]) -> bool,
    ) {
        if s.len() > MAX_LINE {
            return;
        }
        let mut todo = Vec::<Thread<N>>::new();
        let mut next = Vec::<Thread<N>>::new();
        let mut seen = vec![0u64; self.code.len()];
        let mut generation = 0u64;
        // Only skip input when the first consuming instruction is a
        // required literal and no earlier thread is still active.
        let literal = if let Inst::Read(Atom::Literal(c), _) = self.code[self.start] {
            c.is_ascii().then_some(c)
        } else {
            None
        };
        let mut first = 0;
        while first <= s.len() {
            let mut best = None;
            let mut i = first;
            next.clear();
            loop {
                if generation.is_multiple_of(512) && stop() {
                    return;
                }
                if best.is_none()
                    && next.is_empty()
                    && let Some(ch) = literal
                {
                    while i < s.len() {
                        let c = s[i].into();
                        // Non-ASCII letters can fold to ASCII (İ, K). Let
                        // the regular matcher decide in that case.
                        if c == ch || !self.case && (!c.is_ascii() || c.eq_ignore_ascii_case(&ch)) {
                            break;
                        }
                        i += 1;
                        if i.is_multiple_of(8192) && stop() {
                            return;
                        }
                    }
                    if i == s.len() {
                        return;
                    }
                }
                generation += 1;
                todo.clear();
                if best.is_none() {
                    let mut start = Thread {
                        pc: self.start,
                        slots: [u32::MAX; N],
                    };
                    start.slots[0] = i as u32;
                    todo.push(start)
                }
                todo.extend(next.drain(..).rev());
                // Follow zero-width instructions in place. Only the less
                // preferred side of a split needs another stack entry.
                'threads: while let Some(mut t) = todo.pop() {
                    loop {
                        if seen[t.pc] == generation {
                            break;
                        }
                        seen[t.pc] = generation;
                        match &self.code[t.pc] {
                            Inst::End => {
                                t.slots[1] = i as u32;
                                best = Some(t.slots);
                                break 'threads;
                            }
                            Inst::Read(atom, after) => {
                                if i < s.len() && atom.test(s[i].into(), self.case) {
                                    t.pc = *after;
                                    next.push(t)
                                }
                                break;
                            }
                            Inst::Guard(assert, after) => {
                                let ok = match assert {
                                    Assert::Start => i == 0,
                                    Assert::End => i == s.len(),
                                    Assert::Boundary(want) => {
                                        ((i > 0 && is_word(s[i - 1].into()))
                                            != (i < s.len() && is_word(s[i].into())))
                                            == *want
                                    }
                                };
                                if !ok {
                                    break;
                                }
                                t.pc = *after;
                            }
                            Inst::Save(slot, after) => {
                                if *slot < N {
                                    t.slots[*slot] = i as u32;
                                }
                                t.pc = *after;
                            }
                            Inst::Fork(a, b) => {
                                t.pc = *b;
                                todo.push(t);
                                t.pc = *a;
                            }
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
        self.matches_checked(line, limit, true, &|| false)
    }
    pub(crate) fn matches_checked(
        &self,
        line: &str,
        limit: usize,
        include_empty: bool,
        stop: &dyn Fn() -> bool,
    ) -> Vec<(usize, usize)> {
        if limit == 0 || line.len() > MAX_LINE && line.chars().count() > MAX_LINE {
            return vec![];
        }
        let mut hits = vec![];
        let record = |slots: [u32; 2]| {
            if include_empty || slots[0] != slots[1] {
                hits.push((slots[0] as usize, (slots[1] - slots[0]) as usize));
            }
            hits.len() < limit
        };
        if line.is_ascii() {
            self.scan(line.as_bytes(), stop, record)
        } else {
            self.scan(&line.chars().collect::<Vec<_>>(), stop, record)
        }
        hits
    }
    pub fn replace(&self, line: &str, template: &str) -> Result<(usize, String)> {
        self.replace_checked(line, template, &|| false)
    }
    pub(crate) fn replace_checked(
        &self,
        line: &str,
        template: &str,
        stop: &dyn Fn() -> bool,
    ) -> Result<(usize, String)> {
        const MAX_OUTPUT: usize = 64 * 1024 * 1024;
        if line.len() > MAX_LINE && line.chars().count() > MAX_LINE {
            return Ok((0, line.into()));
        }
        let chars: Vec<_> = line.chars().collect();
        let mut output = String::new();
        let mut prev = 0;
        let mut count = 0;
        let mut overflow = false;
        self.scan(&chars, stop, |slots: [u32; 20]| {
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
        if stop() {
            return Err("Cancelled");
        }
        if overflow || output.len() > MAX_OUTPUT {
            return Err("Replacement output too large");
        }
        output.extend(&chars[prev..]);
        if output.len() > MAX_OUTPUT {
            return Err("Replacement output too large");
        }
        Ok((count, output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn character_classes_keep_the_written_endpoints() {
        let hit = |pattern: &str, line: &str, case| {
            Regex::compile(pattern, case).unwrap().matches(line, 100)
        };
        assert_eq!(hit("[0-Z]+", "a_b[C", false), [(0, 1), (2, 1), (4, 1)]);
        assert_eq!(hit("[A-z]+", "a_b[C", false), [(0, 5)]);
        assert_eq!(hit("[z-a]+", "0aBcy!", true), [(1, 1), (3, 2)]);
        assert_eq!(hit("[]a]+", "b]aa]!", false), [(1, 4)]);
        assert_eq!(hit("[^]0-9]+", "one]22two", true), [(0, 3), (6, 3)]);
        assert_eq!(hit(r"[\w-a]+", "文_a-b", false), [(0, 5)]);
        assert_eq!(hit("[A-Z]+", "ß", false), []);
        assert!(Regex::compile("[]", true).is_err());
    }

    #[test]
    fn cancellable_scans_and_nonempty_workspace_results() {
        let re = Regex::compile("a*", true).unwrap();
        assert_eq!(
            re.matches("bbab", 7),
            [(0, 0), (1, 0), (2, 1), (3, 0), (4, 0)]
        );
        assert_eq!(re.matches_checked("bbab", 1, false, &|| false), [(2, 1)]);
        let re = Regex::compile("(a+)+b", true).unwrap();
        let line = "a".repeat(50000) + "b";
        let calls = std::cell::Cell::new(0);
        let stop = || {
            calls.set(calls.get() + 1);
            calls.get() >= 3
        };
        assert!(re.matches_checked(&line, 1, false, &stop).is_empty());
        assert_eq!(calls.get(), 3);
        calls.set(0);
        assert_eq!(re.replace_checked(&line, "$1", &stop), Err("Cancelled"));
        assert_eq!(re.matches(&line, 1), [(0, 50001)]);
        assert_eq!(re.replace(&line, "$1").unwrap().1, "a".repeat(50000));
    }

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
