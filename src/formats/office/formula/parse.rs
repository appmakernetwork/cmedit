//! Precedence parser for the bounded expression language of the reader.
//! Use indices in an arena so even a long chain of additions drops without
//! recursion. Reject the entire formula if any call is unknown, including
//! one hidden in an unchosen IF branch.
use super::{
    Area, Id, Key, Node, Size,
    functions::FUNCTIONS,
    value::{REF, Value, number},
};
use std::collections::HashMap;

const MAX_NESTING: usize = 64;
const MAX_NODES: usize = 1_000_000;
const MAX_TOKENS: usize = 8192;
const OPS: [(&str, u8); 12] = [
    ("<>", 1),
    ("<=", 1),
    (">=", 1),
    ("=", 1),
    ("<", 1),
    (">", 1),
    ("&", 2),
    ("+", 3),
    ("-", 3),
    ("*", 4),
    ("/", 4),
    ("^", 5),
];

struct Parser<'a> {
    rest: &'a str,
    nodes: &'a mut Vec<Node>,
    sheets: &'a HashMap<String, usize>,
    dims: &'a [Size],
    here: usize,
    start: usize,
}

pub(super) fn parse(
    source: &str,
    here: usize,
    sheets: &HashMap<String, usize>,
    dims: &[Size],
    nodes: &mut Vec<Node>,
) -> Option<Id> {
    let start = nodes.len();
    let mut p = Parser {
        rest: source.trim().trim_start_matches('='),
        nodes,
        sheets,
        dims,
        here,
        start,
    };
    let root = p.expr(1, 0);
    if root.is_some() && p.rest.trim().is_empty() {
        root
    } else {
        p.nodes.truncate(start);
        None
    }
}

impl<'a> Parser<'a> {
    fn push(&mut self, n: Node) -> Option<Id> {
        let id = self.nodes.len();
        if id >= MAX_NODES || id - self.start >= MAX_TOKENS {
            return None;
        }
        self.nodes.push(n);
        Some(id)
    }
    fn space(&mut self) {
        self.rest = self.rest.trim_start()
    }
    fn eat(&mut self, c: char) -> bool {
        if let Some(s) = self.rest.strip_prefix(c) {
            self.rest = s;
            true
        } else {
            false
        }
    }
    fn take(&mut self, pred: impl Fn(char) -> bool) -> &'a str {
        let start = self.rest;
        self.rest = start.trim_start_matches(pred);
        &start[..start.len() - self.rest.len()]
    }
    fn expr(&mut self, minimum: u8, depth: usize) -> Option<Id> {
        if depth >= MAX_NESTING {
            return None;
        }
        self.space();
        let mut minus = false;
        while self.eat('+') || self.rest.starts_with('-') {
            if self.eat('-') {
                minus = !minus
            }
            self.space();
        }
        let mut left = self.primary(depth)?;
        self.space();
        while self.eat('%') {
            left = self.push(Node::Unary(true, left))?;
            self.space()
        }
        if minus {
            left = self.push(Node::Unary(false, left))?
        }
        // All binary operators, including ^, associate to the left.
        loop {
            self.space();
            let Some((op, prec)) = OPS.into_iter().find(|(op, _)| self.rest.starts_with(op)) else {
                break;
            };
            if prec < minimum {
                break;
            }
            self.rest = &self.rest[op.len()..];
            let right = self.expr(prec + 1, depth + 1)?;
            left = self.push(Node::Binary(op, left, right))?;
        }
        Some(left)
    }
    fn quoted(&mut self, quote: char) -> Option<String> {
        let mut result = String::new();
        loop {
            result.push_str(self.take(|c| c != quote));
            if !self.eat(quote) {
                return None;
            }
            if !self.eat(quote) {
                return Some(result);
            }
            result.push(quote)
        }
    }
    fn name(&mut self) -> &'a str {
        self.take(|c| c.is_alphabetic() || c.is_ascii_digit() || matches!(c, '_' | '.' | '$'))
    }
    fn reference(&mut self) -> Option<(usize, &'a str)> {
        let sheet = if self.eat('\'') {
            let name = self.quoted('\'')?;
            if !self.eat('!') {
                return None;
            }
            name.to_lowercase()
        } else {
            let n = self.name();
            if !self.eat('!') {
                return Some((self.here, n));
            }
            n.to_lowercase()
        };
        Some((
            self.sheets.get(&sheet).copied().unwrap_or(usize::MAX),
            self.name(),
        ))
    }
    fn decimal(&mut self) -> Option<f64> {
        let initial = self.rest;
        self.take(|c| c.is_ascii_digit() || c == '.');
        if self.eat('e') || self.eat('E') {
            if !self.eat('-') {
                self.eat('+');
            }
            if self.take(|c| c.is_ascii_digit()).is_empty() {
                return None;
            }
        }
        number(&initial[..initial.len() - self.rest.len()])
    }
    fn primary(&mut self, depth: usize) -> Option<Id> {
        if self.eat('(') {
            let child = self.expr(1, depth + 1)?;
            self.space();
            return self.eat(')').then_some(child);
        }
        if self.eat('"') {
            let text = self.quoted('"')?;
            return self.push(Node::Const(Value::text(text).ok()?));
        }
        let (sheet, a) = if self
            .rest
            .starts_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            let n = self.decimal()?;
            self.space();
            if !self.rest.starts_with(':') {
                return self.push(Node::Const(Value::Num(n)));
            }
            if n.fract() != 0. || !(1.0..1e9).contains(&n) {
                return None;
            }
            (self.here, (Some(n as usize - 1), None))
        } else {
            let initial = self.rest;
            let (sheet, n) = self.reference()?;
            let bare = initial.starts_with(n) && initial.len() - self.rest.len() == n.len();
            self.space();
            if bare && self.eat('(') {
                let name = *FUNCTIONS.iter().find(|name| name.eq_ignore_ascii_case(n))?;
                let mut args = vec![];
                self.space();
                if !self.eat(')') {
                    loop {
                        args.push(self.expr(1, depth + 1)?);
                        self.space();
                        if self.eat(')') {
                            break;
                        }
                        if !self.eat(',') && !self.eat(';') {
                            return None;
                        }
                    }
                }
                return self.push(Node::Call(name, args.into_boxed_slice()));
            }
            if bare && (n.eq_ignore_ascii_case("true") || n.eq_ignore_ascii_case("false")) {
                return self.push(Node::Const(Value::Bool(n.eq_ignore_ascii_case("true"))));
            }
            (sheet, address(n)?)
        };
        if self.eat(':') {
            self.space();
            let (_, end) = self.reference()?;
            let b = address(end)?;
            let Some(&(rows, cols)) = self.dims.get(sheet) else {
                return self.push(Node::Const(Value::Error(REF)));
            };
            let span = |start: Option<usize>, end: Option<usize>, bound: usize| match (start, end) {
                (Some(lo), Some(hi)) => {
                    let first = lo.min(hi);
                    (first, bound.min(lo.max(hi) + 1).saturating_sub(first))
                }
                _ => (0, bound),
            };
            let (row, h) = span(a.0, b.0, rows);
            let (col, w) = span(a.1, b.1, cols);
            self.push(Node::Area(Area {
                first: Key { sheet, row, col },
                h,
                w,
            }))
        } else {
            let (row, col) = (a.0?, a.1?);
            if sheet >= self.dims.len() {
                return self.push(Node::Const(Value::Error(REF)));
            }
            self.push(Node::Cell(Key { sheet, row, col }))
        }
    }
}

// A missing axis is allowed only for a range (A:A or 1:3).
fn address(raw: &str) -> Option<(Option<usize>, Option<usize>)> {
    let (mut row, mut col) = (0usize, 0usize);
    let (mut letters, mut digits) = (0, 0);
    for c in raw.bytes() {
        match c {
            b'$' => (),
            b'0'..=b'9' if digits < 8 => {
                row = row * 10 + (c - b'0') as usize;
                digits += 1;
            }
            _ if c.is_ascii_alphabetic() && digits == 0 && letters < 3 => {
                col = col * 26 + (c.to_ascii_uppercase() - b'A' + 1) as usize;
                letters += 1;
            }
            _ => return None,
        }
    }
    if letters + digits == 0 || digits > 0 && row == 0 {
        return None;
    }
    Some((row.checked_sub(1), col.checked_sub(1)))
}
