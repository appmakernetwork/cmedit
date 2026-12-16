//! Calculate only cells whose producer supplied a formula without an
//! answer. Unsupported expressions stay blank. Nothing is written back.
mod functions;
#[cfg(test)]
#[path = "../../../../tests/original/formula.rs"]
pub(crate) mod original;
mod parse;
mod value;
use super::Grid;
use crate::csv::{quote, unquote};
use std::{borrow::Cow, collections::HashMap};
use value::{CYCLE, NA, NUM, VALUE, Value};

pub(super) const MAX_CELLS: usize = 50_000;
const MAX_STEPS: usize = 8_000_000;
const MAX_DEPTH: usize = 10_000;
const MAX_BUILT_BYTES: usize = 64 * 1024 * 1024;
type Id = usize;
type Size = (usize, usize);

#[derive(Debug, PartialEq, Eq, Hash, Clone, Copy)]
struct Key {
    sheet: usize,
    row: usize,
    col: usize,
}

#[derive(Clone, Copy, Debug)]
struct Area {
    first: Key,
    h: usize,
    w: usize,
}

impl Area {
    fn len(self) -> usize {
        self.w.saturating_mul(self.h)
    }
    fn key(self, i: usize) -> Key {
        Key {
            sheet: self.first.sheet,
            row: self.first.row + i / self.w,
            col: self.first.col + i % self.w,
        }
    }
}

enum Node {
    Const(Value),
    Cell(Key),
    Area(Area),
    Unary(bool, Id),
    Binary(&'static str, Id, Id),
    Call(&'static str, Box<[Id]>),
}

enum Arg {
    Scalar(Value),
    Range(Area),
}
impl Arg {
    fn scalar(self) -> Value {
        if let Self::Scalar(v) = self {
            v
        } else {
            Value::Error(VALUE)
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Scalar(_) => 1,
            Self::Range(a) => a.len(),
        }
    }
    fn at(&self, e: &Eval<'_>, i: usize) -> Value {
        match self {
            Self::Scalar(v) => v.clone(),
            Self::Range(a) => e.get(a.key(i)),
        }
    }
    fn values<'a>(&'a self, e: &'a Eval<'_>) -> impl Iterator<Item = Value> + 'a {
        (0..self.len())
            .take_while(move |i| !i.is_multiple_of(2048) || !(e.stop)())
            .map(move |i| self.at(e, i))
    }
}

/// The reader's grid consists of CSV emitted by Grid::cell. Doubled
/// quotes toggle twice. Keep only row and field end offsets, borrowing
/// the displayed text in place. No extra index on cached-only books.
struct Index<'a> {
    text: &'a str,
    rows: Vec<u32>,
    ends: Vec<u32>,
    cols: usize,
    formulas: Vec<bool>,
}
impl<'a> Index<'a> {
    fn new(grid: &'a Grid) -> Self {
        let mut out = Self {
            text: &grid.text,
            rows: vec![0],
            ends: vec![],
            cols: 0,
            formulas: vec![false; grid.rows],
        };
        if grid.rows == 0 {
            return out;
        }
        let mut quoted = false;
        for (i, c) in grid.text.bytes().chain(*b"\n").enumerate() {
            match c {
                b'"' => quoted = !quoted,
                b',' | b'\n' if !quoted => {
                    out.ends.push(i as u32);
                    if c == b'\n' {
                        out.cols = out
                            .cols
                            .max(out.ends.len() - *out.rows.last().unwrap() as usize);
                        out.rows.push(out.ends.len() as u32);
                    }
                }
                _ => (),
            }
        }
        out
    }
    fn raw(&self, k: Key) -> &str {
        if k.row + 1 >= self.rows.len() {
            return "";
        }
        let i = self.rows[k.row] as usize + k.col;
        if i >= self.rows[k.row + 1] as usize {
            return "";
        }
        let start = if i == 0 {
            0
        } else {
            self.ends[i - 1] as usize + 1
        };
        &self.text[start..self.ends[i] as usize]
    }
    fn text(&self, k: Key) -> Cow<'_, str> {
        unquote(self.raw(k))
    }
}

enum State {
    Unseen(Id),
    Active,
    Ready(Value),
}
struct Eval<'a> {
    sheets: Vec<Index<'a>>,
    cells: HashMap<Key, State>,
    steps: usize,
    limit: usize,
    depth: usize,
    built: usize,
    stop: &'a dyn Fn() -> bool,
}

enum Task {
    Read(Key),
    Cache(Key),
    Eval(Id),
    Unary(bool),
    Binary(&'static str),
    Call(&'static str, usize),
    Choose(Id),
    Recover(Id, bool),
    Charge,
    Scan(Area, usize),
    Drop,
}

impl Eval<'_> {
    fn state(&self, k: Key) -> Option<&State> {
        if self.sheets[k.sheet]
            .formulas
            .get(k.row)
            .copied()
            .unwrap_or(false)
        {
            self.cells.get(&k)
        } else {
            None
        }
    }

    fn get(&self, k: Key) -> Value {
        match self.state(k) {
            Some(State::Ready(v)) => v.clone(),
            Some(State::Active) => Value::Error(CYCLE),
            Some(State::Unseen(_)) => Value::Error(NUM),
            None => Value::literal(&self.sheets[k.sheet].text(k)),
        }
    }

    /// Resolve an outstanding dependency on the heap, with no call-stack
    /// growth. A cycle is different from a very long but acyclic chain.
    fn enter(&mut self, k: Key, tasks: &mut Vec<Task>) -> bool {
        self.steps += 1;
        if let Some(State::Unseen(root)) = self.state(k)
            && self.depth < MAX_DEPTH
        {
            let id = *root;
            self.cells.insert(k, State::Active);
            self.depth += 1;
            tasks.push(Task::Cache(k));
            tasks.push(Task::Eval(id));
            true
        } else {
            false
        }
    }

    fn calculate(&mut self, program: &[Node], key: Key) -> Option<Value> {
        let mut tasks = vec![Task::Read(key)];
        let mut values: Vec<Arg> = vec![];
        let pop = |stack: &mut Vec<Arg>| stack.pop().unwrap().scalar();
        'run: while let Some(task) = tasks.pop() {
            if self.steps >= self.limit || (self.stop)() {
                return None;
            }
            match task {
                Task::Read(k) => {
                    if !self.enter(k, &mut tasks) {
                        let v = self.get(k);
                        self.steps += v.text_len() / 64;
                        // A direct reference can duplicate a very large literal
                        // in each argument, even before calling the function.
                        if matches!(v, Value::Text(_)) && self.state(k).is_none() {
                            self.built += self.sheets[k.sheet].raw(k).len();
                            if self.built > MAX_BUILT_BYTES {
                                return None;
                            }
                        }
                        values.push(Arg::Scalar(v));
                    }
                }
                Task::Cache(k) => {
                    let v = pop(&mut values);
                    self.cells.insert(k, State::Ready(v.clone()));
                    self.depth -= 1;
                    values.push(Arg::Scalar(v));
                }
                Task::Eval(id) => match &program[id] {
                    Node::Const(v) => values.push(Arg::Scalar(v.clone())),
                    Node::Cell(k) => tasks.push(Task::Read(*k)),
                    Node::Area(_) => values.push(Arg::Scalar(Value::Error(VALUE))),
                    Node::Unary(percent, child) => {
                        tasks.push(Task::Unary(*percent));
                        tasks.push(Task::Eval(*child));
                    }
                    Node::Binary(op, left, right) => {
                        tasks.push(Task::Charge);
                        tasks.push(Task::Binary(op));
                        tasks.push(Task::Eval(*right));
                        tasks.push(Task::Eval(*left));
                    }
                    Node::Call(name, args) => {
                        tasks.push(Task::Charge);
                        match *name {
                            "IF" if args.len() >= 2 => {
                                tasks.push(Task::Choose(id));
                                tasks.push(Task::Eval(args[0]));
                            }
                            "IFERROR" | "IFNA" if args.len() == 2 => {
                                tasks.push(Task::Recover(args[1], *name == "IFNA"));
                                tasks.push(Task::Eval(args[0]));
                            }
                            "IF" | "IFERROR" | "IFNA" => {
                                values.push(Arg::Scalar(Value::Error(VALUE)))
                            }
                            _ => {
                                tasks.push(Task::Call(name, args.len()));
                                for &a in args.iter().rev() {
                                    tasks.push(if let Node::Area(area) = program[a] {
                                        Task::Scan(area, 0)
                                    } else {
                                        Task::Eval(a)
                                    });
                                }
                            }
                        }
                    }
                },
                Task::Choose(id) => {
                    let Node::Call(_, args) = &program[id] else {
                        unreachable!()
                    };
                    match pop(&mut values).boolean() {
                        Ok(true) => tasks.push(Task::Eval(args[1])),
                        Ok(false) if args.len() > 2 => tasks.push(Task::Eval(args[2])),
                        Ok(false) => values.push(Arg::Scalar(Value::Bool(false))),
                        Err(e) => values.push(Arg::Scalar(Value::Error(e))),
                    }
                }
                Task::Recover(other, only_na) => {
                    let v = pop(&mut values);
                    if matches!(v,Value::Error(e) if !only_na || e==NA) {
                        tasks.push(Task::Eval(other))
                    } else {
                        values.push(Arg::Scalar(v))
                    }
                }
                Task::Unary(percent) => {
                    let v = pop(&mut values)
                        .num()
                        .and_then(|d| Value::numeric(if percent { d / 100. } else { -d }));
                    values.push(Arg::Scalar(v.unwrap_or_else(Value::Error)));
                }
                Task::Binary(op) => {
                    let b = pop(&mut values);
                    let v = pop(&mut values).binary(op, &b);
                    values.push(Arg::Scalar(v.unwrap_or_else(Value::Error)));
                }
                // Walk and charge the range first. Leave only its coordinates
                // on the argument stack. Range functions iterate it in place.
                Task::Scan(area, mut i) => {
                    while i < area.len() {
                        if self.steps >= self.limit || i.is_multiple_of(1024) && (self.stop)() {
                            return None;
                        }
                        let k = area.key(i);
                        i += 1;
                        let n = tasks.len();
                        if self.enter(k, &mut tasks) {
                            tasks.insert(n, Task::Scan(area, i));
                            tasks.insert(n + 1, Task::Drop);
                            continue 'run;
                        }
                        if let Some(State::Ready(v)) = self.state(k) {
                            self.steps += v.text_len() / 64;
                        } else if self.sheets[k.sheet].raw(k).len() >= 64 {
                            self.steps += self.get(k).text_len() / 64;
                        }
                    }
                    values.push(Arg::Range(area));
                }
                Task::Drop => {
                    values.pop();
                }
                Task::Call(name, n) => {
                    let first = values.len() - n;
                    let args = &values[first..];
                    let (mut text, mut range) = (0, 0usize);
                    for arg in args {
                        match arg {
                            Arg::Scalar(v) => text += v.text_len(),
                            Arg::Range(a) => range = range.saturating_add(a.len()),
                        }
                    }
                    self.steps = self
                        .steps
                        .saturating_add((text / 16).saturating_mul(1 + range));
                    if self.steps >= self.limit {
                        return None;
                    }
                    let v = match functions::apply(self, name, args) {
                        Ok(Value::Text(t)) if t.chars().count() > value::TEXT_LIMIT => {
                            Value::Error(VALUE)
                        }
                        Ok(v) => v,
                        Err(e) => Value::Error(e),
                    };
                    values.truncate(first);
                    values.push(Arg::Scalar(v));
                }
                Task::Charge => {
                    let Some(Arg::Scalar(v)) = values.last() else {
                        unreachable!()
                    };
                    self.steps += 1 + v.text_len() / 64;
                    if let Value::Text(t) = v {
                        self.built += t.len();
                        if self.built > MAX_BUILT_BYTES {
                            return None;
                        }
                    }
                }
            }
        }
        let result = pop(&mut values);
        (self.steps < self.limit).then_some(result)
    }
}

/// Evaluate in sheet/row/column order, applying answers only when the
/// current formula finishes inside the budget. Earlier results remain valid.
pub(super) fn resolve(
    book: &mut [(String, Grid)],
    stop: &dyn Fn() -> bool,
) -> Result<(usize, usize), &'static str> {
    resolve_within(book, MAX_STEPS, stop)
}
fn resolve_within(
    book: &mut [(String, Grid)],
    limit: usize,
    stop: &dyn Fn() -> bool,
) -> Result<(usize, usize), &'static str> {
    let total: usize = book.iter().map(|(_, g)| g.unanswered).sum();
    if total == 0 {
        return Ok((0, 0));
    }
    let mut program = vec![];
    let mut sheets = Vec::with_capacity(book.len());
    let mut names = HashMap::new();
    for (i, (name, grid)) in book.iter().enumerate() {
        if stop() {
            return Err("Calculation cancelled");
        }
        names.insert(name.to_lowercase(), i);
        sheets.push(Index::new(grid));
    }
    let dims: Vec<_> = sheets.iter().map(|s| (s.rows.len() - 1, s.cols)).collect();
    let mut cells = HashMap::new();
    let mut keys = vec![];
    let mut tried = 0;
    for (sheet, (_, grid)) in book.iter().enumerate() {
        for f in &grid.pending {
            if tried >= MAX_CELLS {
                break;
            }
            if stop() {
                return Err("Calculation cancelled");
            }
            tried += 1;
            if let Some(root) = parse::parse(&f.source, sheet, &names, &dims, &mut program) {
                let k = Key {
                    sheet,
                    row: f.row,
                    col: f.col,
                };
                cells.insert(k, State::Unseen(root));
                sheets[sheet].formulas[k.row] = true;
                // A pending value replaces its complete encoded field.
                // Normal cached answers are never added to this list.
                let width = sheets[sheet].raw(k).len();
                let Some(start) = f.at.checked_sub(width) else {
                    continue;
                };
                keys.push((k, start..f.at));
            }
        }
    }
    let mut eval = Eval {
        sheets,
        cells,
        steps: 0,
        limit,
        depth: 0,
        built: 0,
        stop,
    };
    let mut inserts = vec![Vec::new(); book.len()];
    let mut computed = 0;
    let mut bytes = 0;
    let mut sizes: Vec<_> = book.iter().map(|(_, g)| g.text.len()).collect();
    for (key, at) in keys {
        let Some(value) = eval.calculate(&program, key) else {
            break;
        };
        let text = value.display();
        let cell = quote(&text, ',');
        bytes += cell.len();
        sizes[key.sheet] += cell.len();
        if bytes > MAX_BUILT_BYTES || sizes[key.sheet] > 32 * 1024 * 1024 {
            break;
        }
        inserts[key.sheet].push((at, cell.into_owned()));
        computed += 1;
    }
    if stop() {
        return Err("Calculation cancelled");
    }
    drop(eval);
    drop(program);
    for ((_, grid), (changes, size)) in book.iter_mut().zip(inserts.into_iter().zip(sizes)) {
        grid.pending.clear();
        if changes.is_empty() {
            continue;
        }
        let mut out = String::with_capacity(size);
        let mut prev = 0;
        for (at, text) in changes {
            if at.start < prev || !grid.text.is_char_boundary(at.end) {
                return Err("Invalid formula cell range");
            }
            out.push_str(
                grid.text
                    .get(prev..at.start)
                    .ok_or("Invalid formula cell range")?,
            );
            out.push_str(&text);
            prev = at.end;
        }
        out.push_str(&grid.text[prev..]);
        grid.text = out;
    }
    Ok((computed, total - computed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn row(formulas: &[&str]) -> Grid {
        let mut g = Grid::default();
        g.new_row(0).unwrap();
        for (col, f) in formulas.iter().enumerate() {
            g.missing(col, f).unwrap()
        }
        g
    }
    fn check(expr: &[&str], expected: &str, counts: (usize, usize)) {
        let mut book = [("Calc".into(), row(expr))];
        assert_eq!(resolve(&mut book, &|| false), Ok(counts));
        assert_eq!(book[0].1.text, expected);
    }

    #[test]
    fn cyclic_and_lazy_branches() {
        check(
            &[
                "B1",
                "A1",
                "SUM(B1:C1)",
                "IF(FALSE,D1,33)",
                "IFERROR(1,E1)",
                "IFNA(1/0,2)",
                "IFNA(MATCH(7,D1:D1,0),42)",
            ],
            "#CYCLE!,#CYCLE!,#CYCLE!,33,1,#DIV/0!,42",
            (7, 0),
        );
        check(
            &[
                "IF(1,2,XIRR(3))",
                "TODAY()",
                "VAT",
                "SUM(1",
                "",
                "ISBLANK(B1)",
            ],
            ",,,,,TRUE",
            (1, 5),
        );
    }
    #[test]
    fn explicit_stack_for_deep_forward_and_backward_dependencies() {
        let mut sheet = Grid::default();
        for i in 0..5000 {
            sheet.new_row(i).unwrap();
            sheet.missing(0, &format!("A{}+1", i + 2)).unwrap();
            sheet
                .missing(1, &format!("SUM(A{}:A{})+1", i + 1, i + 1))
                .unwrap();
        }
        let mut book = [("Calc".into(), sheet)];
        assert_eq!(resolve(&mut book, &|| false), Ok((10000, 0)));
        assert!(book[0].1.text.starts_with("5000,5001\n4999,5000\n"));
        assert!(book[0].1.text.ends_with("\n1,2"));
    }
    #[test]
    fn stops_before_publishing_partial_answers_or_later_results() {
        let mut data = Grid::default();
        for i in 0..200 {
            data.new_row(i).unwrap();
            data.cell(9, "99").unwrap()
        }
        let mut book = [
            ("Calc".into(), row(&["6*7", "SUM(Data!A:XFD)", "1+1"])),
            ("Data".into(), data),
        ];
        assert_eq!(resolve_within(&mut book, 30, &|| false), Ok((1, 2)));
        assert_eq!(book[0].1.text, "42,,");
    }
    #[test]
    fn stops_cancelled_work_before_grid_changes() {
        let ticks = Cell::new(0usize);
        let mut book = [("A".into(), row(&vec!["3+4"; 600]))];
        let original = book[0].1.text.clone();
        let cancel = || {
            ticks.set(ticks.get() + 1);
            ticks.get() > 850
        };
        assert!(resolve(&mut book, &cancel).is_err());
        assert_eq!(book[0].1.text, original);
    }
    #[test]
    fn caps_text_expansion_and_parser_depth() {
        let huge = "9".repeat(5000);
        let nested = "(".repeat(8000) + "1" + &")".repeat(8000);
        let flat = "1+".repeat(5000) + "1";
        check(
            &[
                "REPT(\"x\",1E+300)",
                "LEN(REPT(\"x\",32767))",
                "REPT(\"x\",32768)",
                "SUBSTITUTE(REPT(\"x\",10000),\"x\",REPT(\"a\",10000))",
                &huge,
                &nested,
                &flat,
                "LEN(REPT(\"😃\",10000)&REPT(\"y\",22767))",
            ],
            "#VALUE!,32767,#VALUE!,#VALUE!,,,,32767",
            (5, 3),
        );
    }
    #[test]
    fn wildcard_retries_are_bounded() {
        check(
            &[
                r#"COUNTIF(REPT("a",32000),"*a*a*a*a*a*a*a*a*b")"#,
                r#"COUNTIF(REPT("a",32000),"*a*a*a*a*a*a*a*a")"#,
                r#"COUNTIF("àB3","?b*")"#,
            ],
            "0,1,1",
            (3, 0),
        );
        let mut book = [(
            "Calc".into(),
            row(&[r#"COUNTIF(REPT("a",32000),"*aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab")"#]),
        )];
        assert_eq!(resolve_within(&mut book, 4000, &|| false), Ok((0, 1)));
        assert_eq!(book[0].1.text, "");
    }
    #[test]
    fn ranges_see_real_cells_including_quotes_and_newlines() {
        let mut data = Grid::default();
        data.new_row(0).unwrap();
        data.cell(0, "foo,\n\"a\"").unwrap();
        data.cell(1, "22").unwrap();
        data.new_row(2).unwrap();
        data.cell(1, "33").unwrap();
        let mut book = [
            (
                "Calc".into(),
                row(&[
                    "SUM('Data Sheet'!$B:$B)",
                    "'Data Sheet'!$A$1",
                    "COUNTBLANK('data sheet'!A1:B3)",
                    "LEN(B1)",
                ]),
            ),
            ("Data Sheet".into(), data),
        ];
        assert_eq!(resolve(&mut book, &|| false), Ok((4, 0)));
        assert_eq!(book[0].1.text, "55,\"foo,\n\"\"a\"\"\",3,8");
    }
}
