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
    formulas: Vec<Formula>,
}

// Sheet text is capped at 32 MiB. Use the high bit of a field end to
// point at its formula instead of maintaining a second coordinate map.
// Save the real end for reads of this field and the following field.
const FORMULA: u32 = 1 << 31;
struct Formula {
    end: u32,
    state: State,
}
impl<'a> Index<'a> {
    fn new(grid: &'a Grid) -> Self {
        let mut out = Self {
            text: &grid.text,
            rows: Vec::with_capacity(grid.rows + 1),
            ends: Vec::with_capacity(grid.fields),
            cols: 0,
            formulas: Vec::new(),
        };
        out.rows.push(0);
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
    fn field(&self, k: Key) -> Option<usize> {
        let &end = self.rows.get(k.row + 1)?;
        let i = self.rows[k.row] as usize + k.col;
        (i < end as usize).then_some(i)
    }
    fn add(&mut self, k: Key, root: Id) -> Option<()> {
        let i = self.field(k)?;
        let end = self.ends[i];
        if end & FORMULA != 0 {
            return None;
        }
        self.ends[i] = FORMULA | self.formulas.len() as u32;
        self.formulas.push(Formula {
            end,
            state: State::Unseen(root),
        });
        Some(())
    }
    fn slot(&self, k: Key) -> Option<usize> {
        if self.formulas.is_empty() {
            return None;
        }
        let end = self.ends[self.field(k)?];
        (end & FORMULA != 0).then_some((end & !FORMULA) as usize)
    }
    fn end(&self, i: usize) -> usize {
        let end = self.ends[i];
        if end & FORMULA == 0 {
            end as usize
        } else {
            self.formulas[(end & !FORMULA) as usize].end as usize
        }
    }
    fn raw(&self, k: Key) -> &str {
        let Some(i) = self.field(k) else {
            return "";
        };
        let start = if i == 0 { 0 } else { self.end(i - 1) + 1 };
        &self.text[start..self.end(i)]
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
    steps: usize,
    limit: usize,
    depth: usize,
    built: usize,
    stop: &'a dyn Fn() -> bool,
}

enum Task {
    Read(Key),
    Cache(usize, usize),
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
        let sheet = &self.sheets[k.sheet];
        Some(&sheet.formulas[sheet.slot(k)?].state)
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
        let sheet = &mut self.sheets[k.sheet];
        if let Some(slot) = sheet.slot(k)
            && let State::Unseen(id) = sheet.formulas[slot].state
            && self.depth < MAX_DEPTH
        {
            sheet.formulas[slot].state = State::Active;
            self.depth += 1;
            tasks.push(Task::Cache(k.sheet, slot));
            tasks.push(Task::Eval(id));
            true
        } else {
            false
        }
    }

    fn calculate(
        &mut self,
        program: &[Node],
        key: Key,
        tasks: &mut Vec<Task>,
        values: &mut Vec<Arg>,
    ) -> Option<Value> {
        debug_assert!(tasks.is_empty() && values.is_empty());
        tasks.push(Task::Read(key));
        let pop = |stack: &mut Vec<Arg>| stack.pop().unwrap().scalar();
        'run: while let Some(task) = tasks.pop() {
            if self.steps >= self.limit || (self.stop)() {
                return None;
            }
            match task {
                Task::Read(k) => {
                    if !self.enter(k, tasks) {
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
                Task::Cache(sheet, slot) => {
                    let v = pop(values);
                    self.sheets[sheet].formulas[slot].state = State::Ready(v.clone());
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
                    match pop(values).boolean() {
                        Ok(true) => tasks.push(Task::Eval(args[1])),
                        Ok(false) if args.len() > 2 => tasks.push(Task::Eval(args[2])),
                        Ok(false) => values.push(Arg::Scalar(Value::Bool(false))),
                        Err(e) => values.push(Arg::Scalar(Value::Error(e))),
                    }
                }
                Task::Recover(other, only_na) => {
                    let v = pop(values);
                    if matches!(v,Value::Error(e) if !only_na || e==NA) {
                        tasks.push(Task::Eval(other))
                    } else {
                        values.push(Arg::Scalar(v))
                    }
                }
                Task::Unary(percent) => {
                    let v = pop(values)
                        .num()
                        .and_then(|d| Value::numeric(if percent { d / 100. } else { -d }));
                    values.push(Arg::Scalar(v.unwrap_or_else(Value::Error)));
                }
                Task::Binary(op) => {
                    let b = pop(values);
                    let v = pop(values).binary(op, &b);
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
                        if self.enter(k, tasks) {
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
        let result = pop(values);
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
    let pending = || {
        book.iter()
            .enumerate()
            .flat_map(|(sheet, (_, grid))| {
                grid.pending.iter().map(move |f| {
                    (
                        Key {
                            sheet,
                            row: f.row as usize,
                            col: f.col as usize,
                        },
                        f,
                    )
                })
            })
            .take(MAX_CELLS)
    };
    for (k, f) in pending() {
        if stop() {
            return Err("Calculation cancelled");
        }
        let source = f.source(&book[k.sheet].1);
        if let Some(root) = parse::parse(source, k.sheet, &names, &dims, &mut program) {
            sheets[k.sheet].add(k, root).ok_or("Invalid formula cell")?;
        }
    }
    let mut eval = Eval {
        sheets,
        steps: 0,
        limit,
        depth: 0,
        built: 0,
        stop,
    };
    // Stage just the replacement bytes. A sparse formula at the end of a
    // large sheet must not copy the entire sheet while the program is live.
    let mut inserts = vec![(Vec::new(), String::new()); book.len()];
    let mut computed = 0;
    let mut bytes = 0;
    // Both stacks empty after a successful evaluation. Reuse their
    // allocations across roots and release them with this calculation.
    let (mut tasks, mut values) = (Vec::new(), Vec::new());
    for (key, f) in pending() {
        if eval.state(key).is_none() {
            continue;
        }
        // A pending value replaces the complete encoded field.
        let sheet = &eval.sheets[key.sheet];
        let Some(start) = f.at.checked_sub(sheet.raw(key).len() as u32) else {
            continue;
        };
        let Some(value) = eval.calculate(&program, key, &mut tasks, &mut values) else {
            break;
        };
        let text = value.display();
        let cell = quote(&text, ',');
        bytes += cell.len();
        let (changes, answers) = &mut inserts[key.sheet];
        if bytes > MAX_BUILT_BYTES
            || book[key.sheet].1.text.len() + answers.len() + cell.len() > 32 * 1024 * 1024
        {
            break;
        }
        answers.push_str(&cell);
        changes.push((start..f.at, answers.len() as u32));
        computed += 1;
    }
    if stop() {
        return Err("Calculation cancelled");
    }
    drop(eval);
    drop(program);
    for ((_, grid), (changes, answers)) in book.iter_mut().zip(inserts) {
        grid.pending = Vec::new();
        grid.sources = String::new();
        if changes.is_empty() {
            continue;
        }
        let mut out = String::with_capacity(grid.text.len() + answers.len());
        let (mut prev, mut answer) = (0, 0);
        for (at, end) in changes {
            if !grid.text.is_char_boundary(at.end as usize) {
                return Err("Invalid formula cell range");
            }
            out.push_str(
                grid.text
                    .get(prev..at.start as usize)
                    .ok_or("Invalid formula cell range")?,
            );
            out.push_str(&answers[answer..end as usize]);
            prev = at.end as usize;
            answer = end as usize;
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
    fn formula_slots_keep_neighbor_offsets_and_skip_unsupported_cells() {
        let mut g = Grid::default();
        g.new_row(0).unwrap();
        g.missing(0, "B1").unwrap();
        g.cell(1, "α,\n\"β\"").unwrap();
        g.missing(2, "UNKNOWN()").unwrap();
        g.missing(3, "LEN(A1)").unwrap();
        g.new_row(2).unwrap();
        g.missing(1, "D1+1").unwrap();
        g.cell(2, "12").unwrap();
        g.missing(3, "SUM(B3:C3)").unwrap();
        let mut book = [("Test".into(), g)];
        assert_eq!(resolve(&mut book, &|| false), Ok((4, 1)));
        assert_eq!(
            book[0].1.text,
            "\"α,\n\"\"β\"\"\",\"α,\n\"\"β\"\"\",,6\n\n,7,12,19"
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
