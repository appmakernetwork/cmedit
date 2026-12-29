//! CSV reference parsers, persisted bytes, geometry and editing.
use super::Checks;
use crate::{
    buffer::Buffer,
    csv::{Cell, Table},
    document::{Document, Format},
    width,
};

const INPUTS: [&str; 26] = [
    "a,b,c",
    "a,b,c\n1,2,3",
    "",
    "\n",
    "a",
    "a,",
    ",a",
    ",,",
    "\"quoted\",b",
    "\"with,delim\",b",
    "\"with\nnewline\",b",
    "\"doubled\"\"quote\",b",
    "\"unterminated",
    "\"\",x",
    "a\r\nb",
    "a\rb",
    "a\n\nb",
    "x,y\n",
    "x,y\n\n",
    "\"a\"\"\",\"b\"",
    "ragged,row\nshort",
    "one\ntwo,three,four",
    "测,试\n😀,x",
    "  spaced  ,  cells  ",
    "\"multi\nline\ncell\",z",
    "tab\tinside,b",
];
type Grid = Vec<Vec<String>>;
fn grid(b: &Buffer, tab: &Table) -> Grid {
    (0..tab.rows())
        .map(|r| {
            (0..tab.row_len(r))
                .map(|c| tab.value(b, Cell::new(r, c)))
                .collect()
        })
        .collect()
}
fn decoded_rows(b: &Buffer, newline: bool, sep: char) -> Grid {
    let mut rows = Grid::new();
    crate::csv::scan(
        b,
        newline,
        sep,
        || false,
        |cell, value| {
            if cell.col == 0 {
                rows.push(Vec::new());
            }
            rows[cell.row].push(value.to_owned());
            true
        },
    )
    .unwrap();
    rows
}
fn parsed(s: &str, sep: char) -> Grid {
    let (b, newline) = Buffer::from_file(s);
    decoded_rows(&b, newline, sep)
}
fn saved(s: &str) -> String {
    // Spec.csvToText serializes the decoded grid. Ordinary file saving
    // additionally preserves optional quote spelling in the source.
    let (b, _) = Buffer::from_file(s);
    Table::build(&b, ',').unwrap().serialized(&b).to_string()
}
// Independent character scanner from Spec.csvParseRef/csvParsePrev. After
// a closing quote, append stray text in order as in the pre-0026 parser.
fn reference(s: &str, sep: char) -> Grid {
    let mut it = s.chars().peekable();
    let mut rows = Grid::new();
    while it.peek().is_some() {
        let mut row = Vec::new();
        loop {
            let mut value = String::new();
            if it.next_if_eq(&'"').is_some() {
                while let Some(c) = it.next() {
                    if c == '"' && it.next_if_eq(&'"').is_none() {
                        break;
                    }
                    value.push(c);
                }
            }
            while let Some(c) = it.next_if(|&c| c != sep && c != '\n' && c != '\r') {
                value.push(c)
            }
            row.push(value);
            match it.next() {
                Some(c) if c == sep => continue,
                Some('\r') => {
                    it.next_if_eq(&'\n');
                }
                _ => (),
            }
            break;
        }
        rows.push(row)
    }
    rows
}
fn random_inputs() -> Vec<String> {
    const TOKENS: [&str; 16] = [
        "a",
        "bb,cc",
        ",",
        "\"",
        "\n",
        "\r\n",
        "\r",
        "\"q\"",
        "\"a,b\"",
        "\"x\ny\"",
        "\"\"\"\"",
        "z\"stray\"t",
        " ",
        "\t",
        "é",
        "日",
    ];
    let next = |s: u64| (s * 1103515245 + 12345) % 2147483648;
    let mut seed = 991;
    (0..400)
        .map(|_| {
            let mut s = seed;
            seed = next(seed);
            (0..=s % 14)
                .map(|_| {
                    s = next(s);
                    TOKENS[s as usize % 16]
                })
                .collect()
        })
        .collect()
}
fn width_of(s: &str) -> usize {
    s.split('\n').map(width::cells).max().unwrap()
}
fn width_ref(s: &str) -> usize {
    s.split('\n')
        .map(|line| {
            line.chars().fold(0, |n, c| {
                if width::invisible(c) {
                    n
                } else if width::combining(c) {
                    n.max(1)
                } else {
                    n + width::char_width(c).max(1)
                }
            })
        })
        .max()
        .unwrap()
}
fn random(t: &mut Checks) {
    let input = random_inputs();
    let mut line_mismatches = vec![];
    let mut grid_ok = true;
    let mut raw_ok = true;
    for s in &input {
        let b = Buffer::from_file(s).0;
        let tab = Table::build(&b, ',').unwrap();
        let actual = grid(&b, &tab);
        let mut want = reference(&b.text(), ',');
        let lines = decoded_rows(&b, false, ',');
        if lines != want && line_mismatches.is_empty() {
            line_mismatches.push((s.as_str(), lines, want.clone()));
        }
        if want.is_empty() {
            want.push(vec![String::new()])
        }
        let cols = want.iter().map(Vec::len).max().unwrap();
        let widths = (0..cols)
            .map(|c| {
                want.iter()
                    .filter_map(|r| r.get(c))
                    .map(|s| width_ref(s))
                    .max()
                    .unwrap()
                    .clamp(3, 32)
            })
            .collect::<Vec<_>>();
        grid_ok &= actual == want && tab.widths == widths;
        for sep in [',', ';', '\t', '|'] {
            raw_ok &= parsed(s, sep) == reference(s, sep);
        }
    }
    t.eq(2846, line_mismatches, vec![]);
    t.ok(2847, raw_ok);
    t.ok(2848, grid_ok);
    let extra = [
        "",
        "abc",
        "ab\ncdef\ng",
        "\n",
        "ab\n",
        "\nabc",
        "日本",
        "ℹ️",
        "a\u{200b}b",
        "⚠️x",
        "\t",
        "\x01",
        "e\u{301}",
        "\u{301}e",
        "e\u{301}\u{308}x",
        "สวัสดี",
        "a\ne\u{301}\n\u{301}",
    ];
    t.ok(
        2859,
        input
            .iter()
            .map(String::as_str)
            .chain(extra)
            .all(|s| width_of(s) == width_ref(s)),
    );
    t.eq(2860, width_of("ab\ncdef\ng"), 4);
    t.eq(2861, width_of("日本"), 4);
    t.eq(2862, width_of("a\u{200b}b"), 2);
}
pub(super) fn run(t: &mut Checks) {
    for (i, s) in INPUTS.iter().enumerate() {
        t.eq(2785 + i, parsed(s, ','), reference(s, ','));
        let twice = saved(&saved(s));
        t.eq(2820 + i, saved(&twice), twice);
    }
    for (i, (sep, s)) in [
        (';', "a;b\n\"q;q\";c"),
        ('\t', "a\tb\n\"q\tq\"\tc"),
        ('|', "a|b|\"c\""),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(2811 + i, parsed(s, sep), reference(s, sep));
    }
    let parse = |s: &str| parsed(s, ',');
    t.eq(2814, parse("\"stray\"tail,b"), [["straytail", "b"]]);
    t.eq(2815, parse("\"a\"\"\",\"b\""), [["a\"", "b"]]);
    t.eq(2816, saved("\"abc\",a\"b,\"\""), "abc,\"a\"\"b\",");
    t.eq(2817, saved("a,\"b,c\",\"d\"\"e\""), "a,\"b,c\",\"d\"\"e\"");
    t.eq(2818, saved("\"stray\"tail,b"), "straytail,b");
    let heavy = format!("\"{}\"", ",".repeat(100));
    t.eq(2819, saved(&heavy), heavy);
    random(t);
    t.eq(2849, parse(""), Grid::new());
    t.eq(2850, parse("\n"), [[""]]);
    t.eq(2851, parse("a,b\n"), [["a", "b"]]);
    t.eq(2852, parse("a,\"x\ny\nz\",b"), [["a", "x\ny\nz", "b"]]);
    t.eq(2853, parse("a,\"x\ny"), [["a", "x\ny"]]);
    t.eq(2854, parse("\"a\"\"b\nc\""), [["a\"b\nc"]]);
    t.eq(
        2855,
        parse("a,b,c\nd\ne,f"),
        [vec!["a", "b", "c"], vec!["d"], vec!["e", "f"]],
    );
    t.eq(2856, parse("\"stray\"tail,b"), [["straytail", "b"]]);
    t.eq(2857, parse("a\rb,c"), [vec!["a"], vec!["b", "c"]]);
    t.eq(2858, parse("a\r\nb"), [["a"], ["b"]]);
    dirty_cases(t);
    mapping(t);
    sizes(t);
    tall_rows(t);
    wide_rows(t);
    basics(t);
    newline_edit(t);
    find_cells(t);
    fuzz::run(t);
}

use crate::{
    buffer::Pos,
    csv::Structure::{self, *},
    editor::Editor,
    input::Key,
};

const BASE: &str = "a,b,c\nd,e,f\ng,h,i";
const WIDTHS: &str = "a,bb,ccc\ndddd,e,f\ng,hh,i";
const MULTI: &str = "a,b\n\"x\ny\",c\nd,e\n\"p\nq\nr\",s\nt,u";

fn doc(s: &str) -> Document {
    let mut d = Document::new(Buffer::from_file(s).0, Format::default());
    d.path = Some("test.csv".into());
    d.open_table().unwrap();
    d
}
fn editor(s: &str) -> Editor {
    let mut e = Editor::new(24, 80, Default::default());
    let mut d = Document::new(Buffer::from_file(s).0, Format::default());
    d.path = Some("test.csv".into());
    e.loaded(d);
    e
}
fn tab(d: &Document) -> &Table {
    d.table.as_ref().unwrap()
}
fn table(d: &mut Document) -> &mut Table {
    d.table.as_mut().unwrap()
}
fn change(
    d: &mut Document,
    action: impl FnOnce(&mut Table, &mut Buffer) -> Result<(), &'static str>,
) {
    d.commit_table_edit();
    let mut t = d.table.take().unwrap();
    d.change_table(&mut t, None, action).unwrap();
    d.table = Some(t);
}
fn set(d: &mut Document, r: usize, c: usize, s: &str) {
    table(d).current = Cell::new(r, c);
    change(d, |t, b| t.set(b, t.current, s))
}
fn structure(d: &mut Document, r: usize, c: usize, op: Structure) {
    table(d).current = Cell::new(r, c);
    change(d, |t, b| t.structure(b, op))
}
fn sort(d: &mut Document, freeze: bool) {
    change(d, |t, b| t.sort(b, freeze).map(|_| ()))
}
fn paste(d: &mut Document, s: &str) {
    change(d, |t, b| t.paste(b, s))
}

#[derive(Debug, PartialEq)]
enum Dirty {
    Shape,
    Cells(usize),
    FlagMismatch,
}
// The Rust baseline is a saved rope, not a running counter. Compare the
// decoded live and saved grids and independently require the actual flag.
fn dirty(d: &Document) -> Dirty {
    let a = grid(&d.buffer, tab(d));
    let b = reference(&d.saved_buffer().text(), ',');
    if (a != b) != d.modified() {
        return Dirty::FlagMismatch;
    }
    if a.iter().map(Vec::len).ne(b.iter().map(Vec::len)) {
        return Dirty::Shape;
    }
    Dirty::Cells(
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .filter(|(x, y)| x != y)
            .count(),
    )
}
fn dirty_cases(t: &mut Checks) {
    use Dirty::*;
    let a = doc(WIDTHS);
    t.eq(
        2863,
        &tab(&a).widths,
        &Table::build(&Buffer::new(&saved(WIDTHS)), ',')
            .unwrap()
            .widths,
    );
    t.eq(2870, dirty(&a), Cells(0));
    let mut d = doc(BASE);
    t.eq(2871, dirty(&d), Cells(0));
    t.ok(2872, !d.modified());
    set(&mut d, 1, 1, "E");
    t.eq(2873, dirty(&d), Cells(1));
    t.ok(2874, d.modified());
    set(&mut d, 1, 1, "e");
    t.eq(2875, dirty(&d), Cells(0));
    t.ok(2876, !d.modified());
    set(&mut d, 1, 1, "E");
    set(&mut d, 2, 2, "C");
    t.eq(2877, dirty(&d), Cells(2));
    set(&mut d, 2, 2, "i");
    t.eq(2878, dirty(&d), Cells(1));
    t.ok(2879, d.modified());
    let mut e = editor(BASE);
    for k in [Key::Enter, Key::Char('b'), Key::Char('c')] {
        e.update(k);
    }
    t.eq(2880, dirty(e.doc()), Cells(1));
    e.update(Key::Esc);
    t.eq(2881, dirty(e.doc()), Cells(0));
    let mut d = doc(BASE);
    structure(&mut d, 0, 0, Row(true));
    t.eq(2882, dirty(&d), Shape);
    t.ok(2883, d.modified());
    structure(&mut d, 1, 0, DeleteRow);
    t.eq(2884, dirty(&d), Cells(0));
    t.ok(2885, !d.modified());
    structure(&mut d, 0, 0, Col(true));
    t.eq(2886, dirty(&d), Shape);
    structure(&mut d, 0, 1, DeleteCol);
    t.eq(2887, dirty(&d), Cells(0));
    set(&mut d, 1, 1, "E");
    structure(&mut d, 2, 0, Row(true));
    structure(&mut d, 3, 0, DeleteRow);
    t.eq(2888, dirty(&d), Cells(1));
    t.ok(2889, d.modified());
    let mut e = editor(BASE);
    table(e.doc_mut()).current = Cell::new(1, 1);
    for k in [Key::Char('Z'), Key::Enter, Key::Ctrl('z')] {
        e.update(k);
    }
    t.eq(2890, dirty(e.doc()), Cells(0));
    t.ok(2891, !e.doc().modified());
    e.update(Key::Ctrl('y'));
    t.ok(2892, e.doc().modified());
    let mut d = doc(BASE);
    structure(&mut d, 1, 0, DeleteRow);
    d.undo(false);
    t.eq(2893, dirty(&d), Cells(0));
    d.undo(true);
    t.eq(2894, dirty(&d), Shape);
    let mut d = doc(BASE);
    set(&mut d, 1, 1, "E");
    set(&mut d, 2, 2, "C");
    d.mark_saved();
    t.eq(2895, dirty(&d), Cells(0));
    set(&mut d, 0, 0, "q");
    t.eq(2896, dirty(&d), Cells(1));
    d.undo(false);
    d.undo(false);
    t.eq(2897, dirty(&d), Cells(1));
    let mut d = doc(BASE);
    change(&mut d, |t, b| {
        for r in 0..t.rows() {
            for c in 0..t.row_len(r) {
                let cell = Cell::new(r, c);
                t.set(b, cell, &t.value(b, cell).to_uppercase())?;
            }
        }
        Ok(())
    });
    t.eq(2898, dirty(&d), Cells(9));
    d.undo(false);
    t.eq(2899, dirty(&d), Cells(0));
    let mut d = doc(BASE);
    sort(&mut d, false);
    t.eq(2900, dirty(&d), Cells(6));
    sort(&mut d, false);
    t.eq(2901, dirty(&d), Cells(0));
    let mut d = doc(BASE);
    table(&mut d).anchor = Some(Cell::default());
    table(&mut d).current = Cell::new(1, 1);
    paste(&mut d, "X,Y\nZ,W");
    t.eq(2902, dirty(&d), Cells(4));
    let mut d = doc(BASE);
    table(&mut d).current = Cell::new(2, 2);
    paste(&mut d, "X,Y\nZ,W");
    t.eq(2903, dirty(&d), Shape);
    let mut d = doc(BASE);
    set(&mut d, 1, 1, "E");
    d.close_table();
    d.open_table().unwrap();
    t.ok(2904, d.modified());
    t.eq(2905, dirty(&d), Cells(1));
    let mut d = doc(BASE);
    d.close_table();
    d.open_table().unwrap();
    t.ok(2906, !d.modified())
}

fn newlines(t: &Table) -> Vec<(usize, usize)> {
    (0..t.rows())
        .filter_map(|r| {
            let n = t.first_line(r + 1) - t.first_line(r) - 1;
            (n > 0).then_some((r, n))
        })
        .collect()
}
fn counted(d: &Document) -> Vec<(usize, usize)> {
    grid(&d.buffer, tab(d))
        .iter()
        .enumerate()
        .filter_map(|(r, row)| {
            let n = row.iter().map(|s| s.matches('\n').count()).sum::<usize>();
            (n > 0).then_some((r, n))
        })
        .collect()
}
fn position(d: &mut Document, r: usize, c: usize) -> Pos {
    table(d).current = Cell::new(r, c);
    tab(d).serialized(&d.buffer).position(Cell::new(r, c))
}
// Positions are measured in the serialized fields, including quotes.
fn cell_positions(d: &mut Document, rows: &[usize]) -> bool {
    let data = grid(&d.buffer, tab(d));
    let old = tab(d).current;
    let mut ok = true;
    let mut base = 0;
    for (r, row) in data.iter().enumerate() {
        let mut prefix = String::new();
        for c in 0..=row.len() {
            if c > 0 {
                prefix.push_str(&crate::csv::quote(&row[c - 1], tab(d).sep));
                prefix.push(tab(d).sep);
            }
            if rows.contains(&r) {
                let p = Pos::new(
                    base + prefix.matches('\n').count(),
                    prefix.rsplit('\n').next().unwrap().chars().count(),
                );
                ok &= position(d, r, c) == p;
            }
        }
        base += prefix.matches('\n').count() + 1
    }
    table(d).current = old;
    ok
}
fn text_positions(d: &Document, lines: &[usize], cols: &[usize]) -> bool {
    let data = grid(&d.buffer, tab(d));
    let t = Table::build(&d.buffer, tab(d).sep).unwrap();
    let mut end = 0;
    let ends = data
        .iter()
        .map(|row| {
            end += 1 + row.iter().map(|s| s.matches('\n').count()).sum::<usize>();
            end
        })
        .collect::<Vec<_>>();
    lines.iter().all(|&line| {
        let r = ends.partition_point(|&e| e <= line).min(data.len() - 1);
        cols.iter().all(|&col| {
            let mut start = 0;
            let mut field = 0;
            for (i, val) in data[r].iter().enumerate() {
                if start > col {
                    break;
                }
                field = i;
                start += crate::csv::quote(val, t.sep).chars().count() + 1;
            }
            t.serialized(&d.buffer).cell_at(Pos::new(line, col)) == Cell::new(r, field)
        })
    })
}
fn mapping(t: &mut Checks) {
    let mut m = doc(MULTI);
    let simple = "a,b\nc,d\ne,f";
    t.eq(2907, newlines(tab(&doc(simple))), vec![]);
    t.eq(2908, newlines(tab(&m)), [(1, 1), (3, 2)]);
    t.eq(2909, newlines(tab(&m)), counted(&m));
    t.eq(
        2910,
        [0, 1, 2, 3, 4].map(|i| tab(&m).first_line(i + 1) - tab(&m).first_line(i) - 1),
        [0, 1, 0, 2, 0],
    );
    t.eq(
        2911,
        [0, 1, 2, 3, 4, 5].map(|i| tab(&m).first_line(i) - i),
        [0, 0, 1, 1, 3, 3],
    );
    t.eq(
        2912,
        [0, 1, 2, 3, 4].map(|r| position(&mut m, r, 0).line),
        [0, 1, 3, 4, 7],
    );
    t.eq(2913, position(&mut m, 0, 1), Pos::new(0, 2));
    t.eq(2914, position(&mut m, 1, 1), Pos::new(2, 3));
    t.ok(2915, cell_positions(&mut m, &[0, 1, 2, 3, 4]));
    // Negative coordinates in the Haskell scan clamp to the first row/cell.
    t.ok(
        2916,
        text_positions(&m, &(0..=9).collect::<Vec<_>>(), &[0, 1, 2, 3, 7, 40]),
    );
    let mut e = editor(simple);
    table(e.doc_mut()).current = Cell::new(2, 0);
    for k in [Key::Char('w'), Key::ModEnter, Key::Char('z')] {
        e.update(k);
    }
    e.doc_mut().commit_table_edit();
    t.eq(2917, newlines(tab(e.doc())), [(2, 1)]);
    t.eq(2918, position(e.doc_mut(), 2, 0).line, 2);
    set(e.doc_mut(), 2, 0, "plain");
    t.eq(2919, newlines(tab(e.doc())), vec![]);
    let mut d = doc(simple);
    set(&mut d, 0, 1, "a\nb\nc");
    t.eq(2920, newlines(tab(&d)), [(0, 2)]);
    let mut d = doc(MULTI);
    structure(&mut d, 0, 0, Row(false));
    t.eq(2921, newlines(tab(&d)), [(2, 1), (4, 2)]);
    let mut d = doc(MULTI);
    structure(&mut d, 0, 0, DeleteRow);
    t.eq(2922, newlines(tab(&d)), [(0, 1), (2, 2)]);
    let mut d = doc(MULTI);
    structure(&mut d, 1, 0, DeleteRow);
    t.eq(2923, newlines(tab(&d)), [(2, 2)]);
    let mut col = doc(MULTI);
    structure(&mut col, 0, 0, DeleteCol);
    t.eq(2924, newlines(tab(&col)), vec![]);
    d.undo(false);
    t.eq(2925, newlines(tab(&d)), newlines(tab(&m)));
    d.undo(true);
    t.eq(2926, newlines(tab(&d)), [(2, 2)]);
    let mut d = doc(MULTI);
    sort(&mut d, false);
    t.eq(2927, newlines(tab(&d)), counted(&d));
    let mut d = doc(MULTI);
    table(&mut d).current = Cell::new(4, 1);
    paste(&mut d, "X,Y\nZ,W");
    t.eq(2928, newlines(tab(&d)), counted(&d));
    let mut d = doc("a,b\nd,e");
    set(&mut d, 0, 1, "b\nc");
    t.eq(2929, newlines(tab(&d)), [(0, 1)]);
    t.eq(
        2930,
        newlines(&Table::build(&Buffer::new("a\tb\n\"x\ny\"\tc"), '\t').unwrap()),
        [(1, 1)],
    );
}

use crate::{
    csv::Resize,
    input::{Button, Mods, Mouse, Nav},
    render::{self, Screen},
};

fn width_list(d: &Document) -> Vec<usize> {
    let t = tab(d);
    (0..t.cols()).map(|i| t.width(i)).collect()
}
fn mouse(e: &mut Editor, x: usize, y: usize, pressed: bool, drag: bool, clicks: u8) {
    e.update(Key::Mouse(Mouse {
        x,
        y,
        button: Button::Left,
        pressed,
        drag,
        mods: Mods::default(),
        clicks,
    }));
}
fn draw(e: &Editor) -> Screen {
    let mut s = Screen::default();
    render::draw(e, &mut s);
    s
}
fn sizes(t: &mut Checks) {
    let wide = (0..4)
        .map(|r| {
            (0..60)
                .map(|c| "y".repeat(1 + (r * 31 + c * 7) % 12))
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut d = doc(&wide);
    let v = table(&mut d);
    t.ok(
        2931,
        (1..=120u64).all(|seed| {
            let s = ((seed * 1103515245 + 12345) % 2147483648) as usize;
            let c = s % 60;
            v.current = Cell::new(s % 4, c);
            v.left = s / 5 % 60;
            let room = 10 + (s / 11) % 70;
            let mut left = c.min(v.left);
            while left < c && (left..=c).map(|i| v.width(i) + 1).sum::<usize>() > room {
                left += 1
            }
            v.ensure_visible(room + v.gutter(), 5, false);
            left == v.left
        }),
    );
    let src = "a,bb,ccc\ndddd,e,f";
    let sized = || {
        let mut d = doc(src);
        table(&mut d).user_widths.insert(1, 20);
        d
    };
    let mut d = sized();
    t.eq(2932, width_list(&d), [4, 20, 3]);
    set(&mut d, 0, 1, &"z".repeat(30));
    t.eq(2933, width_list(&d), [4, 20, 3]);
    // Width clamping lives in the drag handler, before the override map.
    let mut e = editor(src);
    for (col, width) in [(2, 999), (0, 1)] {
        let l = e.layout();
        let c = tab(e.doc()).columns(l.view.width)[col];
        mouse(&mut e, l.left + c.x + c.width, l.top, true, false, 1);
        mouse(&mut e, l.left + c.x + width, l.top, true, true, 1);
        mouse(&mut e, l.left + c.x + width, l.top, false, false, 1);
    }
    t.eq(2934, width_list(e.doc()), [2, 3, 200]);
    let mut d = doc(src);
    table(&mut d).user_widths.insert(7, 20);
    t.eq(2935, width_list(&d), [4, 3, 3]);
    let mut d = sized();
    table(&mut d).user_widths.remove(&1);
    t.eq(2936, width_list(&d), [4, 3, 3]);
    let mut d = sized();
    structure(&mut d, 0, 0, Col(false));
    t.eq(2937, width_list(&d), [3, 4, 20, 3]);
    let mut d = sized();
    structure(&mut d, 0, 0, DeleteCol);
    t.eq(2938, width_list(&d), [20, 3]);
    let mut d = sized();
    structure(&mut d, 0, 1, DeleteCol);
    t.eq(2939, width_list(&d), [4, 3]);
    let mut d = sized();
    let v = table(&mut d);
    let hit = |x| v.resize_at(x, 0, 80, 24, true);
    t.eq(
        2940,
        [7, 28, 32].map(hit),
        [0, 1, 2].map(|i| Some(Resize::Column(i))),
    );
    t.eq(2941, [2, 6, 8, 33].map(hit), [None; 4]);
    v.left = 1;
    let cols = v.columns(80);
    t.eq(
        2942,
        [0, 1, 2].map(|i| cols.iter().find(|c| c.col == i).map(|c| c.x)),
        [None, Some(3), Some(24)],
    );
}

fn tall_rows(t: &mut Checks) {
    let s = "h,k\n\"1\n2\n3\n4\n5\n6\n7\n8\n9\n10\",b\nshort,\"1\n2\"\n";
    let sized = || {
        let mut d = doc(s);
        table(&mut d).user_heights.insert(1, 6);
        d
    };
    let heights = |d: &Document| [0, 1, 2].map(|r| tab(d).height(r));
    t.eq(2943, heights(&doc(s)), [1, 3, 2]);
    let mut d = sized();
    t.eq(2944, heights(&d), [1, 6, 2]);
    for (id, row, n, want) in [(2945, 1, 99, 10), (2946, 1, 1, 3), (2947, 2, 9, 2)] {
        table(&mut d).user_heights.insert(row, n);
        t.eq(id, tab(&d).height(row), want)
    }
    table(&mut d).user_heights.remove(&1);
    t.eq(2948, tab(&d).height(1), 3);
    let mut d = sized();
    structure(&mut d, 1, 0, Row(false));
    t.eq(2949, [1, 2].map(|r| tab(&d).height(r)), [1, 6]);
    let mut d = sized();
    structure(&mut d, 0, 0, DeleteRow);
    t.eq(2950, tab(&d).height(0), 6);
    let mut d = sized();
    structure(&mut d, 1, 0, DeleteRow);
    t.ok(2951, tab(&d).user_heights.is_empty());
    let mut d = sized();
    sort(&mut d, true);
    t.ok(
        2952,
        tab(&d).value(&d.buffer, Cell::new(2, 1)) == "b" && tab(&d).height(2) == 6,
    );
    let mut d = doc(s);
    structure(&mut d, 2, 0, Row(true));
    table(&mut d).user_heights.insert(3, 9);
    d.undo(false);
    t.ok(2953, tab(&d).user_heights.is_empty());

    let mut e = editor(s);
    let l = e.layout();
    let v = tab(e.doc());
    let handle = (0..l.view.height).find_map(|y| {
        (0..l.view.width).find_map(|x| {
            match v.resize_at(x, y, l.view.width, l.view.height, e.config.freeze) {
                Some(Resize::Row(row)) => Some((l.left + x, l.top + y, row)),
                _ => None,
            }
        })
    });
    let (x, y, row) = handle.unwrap_or((l.left + 1, l.top + 4, usize::MAX));
    let marker = |e: &Editor, y: usize| {
        let s = draw(e);
        s.cells[y * s.cols + l.left + 1].ch
    };
    t.eq(2954, marker(&e, y), '+');
    let r = v
        .visible(l.view.height, e.config.freeze)
        .into_iter()
        .find(|r| r.row == row);
    t.ok(
        2955,
        row == 1 && r.is_some_and(|r| l.top + r.y + r.height == y + 1),
    );
    e.terminal.pointer = Some((x, y));
    t.eq(2956, e.table_pointer(), Some("row-resize"));
    mouse(&mut e, x, y, true, false, 1);
    mouse(&mut e, x, y + 2, true, true, 1);
    t.eq(2957, tab(e.doc()).dragging, Some(Resize::Row(1)));
    t.eq(2958, tab(e.doc()).height(1), 5);
    mouse(&mut e, x, y + 2, false, false, 1);
    t.ok(2959, tab(e.doc()).dragging.is_none());
    t.eq(2960, tab(e.doc()).height(1), 5);
    let mut e = editor(s);
    mouse(&mut e, x, y, true, false, 2);
    t.eq(2961, (tab(e.doc()).height(1), marker(&e, y + 7)), (10, '−'));
    mouse(&mut e, x, y + 7, true, false, 2);
    t.eq(2962, tab(e.doc()).height(1), 3);
    let mut e = editor(s);
    mouse(&mut e, x, y, true, false, 1);
    mouse(&mut e, x, y + 3, true, true, 1);
    mouse(&mut e, x, y - 1, true, true, 1);
    mouse(&mut e, x, y - 1, false, false, 1);
    t.ok(2963, tab(e.doc()).user_heights.is_empty());
}
fn wide_rows(t: &mut Checks) {
    {
        let mut d = doc(&"aa,bb,cc,dd\n".repeat(200000));
        let v = table(&mut d);
        for _ in 0..25 {
            v.navigate(Nav::Down, false, false, 20);
            v.ensure_visible(78 + v.gutter(), 20, false)
        }
        t.eq(2964, v.current.row, 25)
    }
    let mut e = editor(&"aa,bb,cc\n".repeat(60000));
    e.update(Key::Nav(
        Nav::End,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    e.update(Key::Char('x'));
    t.ok(2965, e.doc().modified());
    e.update(Key::Esc);
    e.update(Key::Ctrl('z'));
    t.ok(2966, !e.doc().modified());
    let s = draw(&editor("hdr,x\n✨ab,1\ncdxx,2\n"));
    let at = |s: &Screen, y: usize, c: char| {
        s.cells[y * s.cols..(y + 1) * s.cols]
            .iter()
            .position(|g| g.ch == c)
    };
    let sep = |s: &Screen, y| at(s, y, '│');
    t.ok(2970, sep(&s, 3).is_some());
    t.ok(2971, sep(&s, 3).is_some() && sep(&s, 3) == sep(&s, 4));
    t.ok(
        2972,
        at(&s, 3, '✨').is_some_and(|x| x + 1 < s.cols && s.cells[3 * s.cols + x + 1].ch == '\0'),
    );
    t.eq(2973, width_of("\u{200b}Power Plant Fitness"), 19);
    t.eq(2974, width_of("\u{feff}hello"), 5);
    t.eq(2975, width_of("ℹ️"), 2);
    let s = draw(&editor("hdr,x\n\u{200b}Power,1\ncdxxx,2\n"));
    t.ok(2976, sep(&s, 3).is_some() && sep(&s, 3) == sep(&s, 4));
}

fn basics(t: &mut Checks) {
    let source = "a,b,c\n1,2,3\n";
    let mut d = doc(source);
    let value = |d: &Document, r, c| tab(d).value(&d.buffer, Cell::new(r, c));
    t.eq(178, tab(&d).rows(), 2);
    t.eq(179, tab(&d).cols(), 3);
    t.eq(180, value(&d, 1, 1), "2");
    t.eq(181, saved(source), "a,b,c\n1,2,3");
    let quoted = "\"x,y\",\"line\nbreak\",z\n";
    let q = doc(quoted);
    t.eq(182, value(&q, 0, 0), "x,y");
    t.eq(183, value(&q, 0, 1), "line\nbreak");
    t.eq(184, saved(quoted), "\"x,y\",\"line\nbreak\",z");
    let mut e = editor(source);
    for k in [Key::Char('Q'), Key::Char('Z'), Key::Enter] {
        e.update(k);
    }
    t.eq(185, value(e.doc(), 0, 0), "QZ");
    structure(&mut d, 0, 0, Row(true));
    t.eq(186, tab(&d).rows(), 3);
    let mut d = doc(source);
    structure(&mut d, 0, 1, DeleteCol);
    t.eq(187, value(&d, 0, 1), "c");
    e.update(Key::Ctrl('z'));
    e.update(Key::Ctrl('y'));
    t.eq(188, value(e.doc(), 0, 0), "QZ");
    let d = doc("a,\"x\ny\nz\"\n");
    t.eq(190, tab(&d).line_count(0), 3);
    t.eq(191, tab(&d).height(0), 3);
    t.eq(192, tab(&doc("\"1\n2\n3\n4\n5\"\n")).height(0), 3);
    let mut f = crate::dialog::Field::new("", "ab\ncde");
    f.cursor = 5;
    t.eq(193, f.line_col(), (1, 2));
    let mut e = editor("a,b\n1,2\n");
    t.ok(194, !e.doc().modified());
    e.update(Key::Char('Z'));
    e.doc_mut().commit_table_edit();
    t.ok(195, e.doc().modified());
    e.update(Key::Ctrl('z'));
    t.ok(196, !e.doc().modified());
    e.update(Key::Ctrl('y'));
    t.ok(197, e.doc().modified());
    let mut d = doc(BASE);
    let tb = table(&mut d);
    tb.navigate(Nav::Right, true, false, 20);
    tb.navigate(Nav::Down, true, false, 20);
    t.ok(198, tb.anchor.is_some());
    t.eq(199, tb.rect(), (Cell::default(), Cell::new(1, 1)));
    t.eq(200, tab(&d).copy(&d.buffer).unwrap(), "a,b\nd,e");
    let mut tb = d.table.take().unwrap();
    let _ = tb.paste(&mut d.buffer, "1,2,3");
    t.eq(204, tb.value(&d.buffer, Cell::default()), "a");
    d.table = Some(tb);
    paste(&mut d, "X");
    t.eq(201, value(&d, 0, 0), "X");
    t.eq(202, value(&d, 1, 1), "X");
    let mut d = doc(BASE);
    paste(&mut d, "P,Q\nR,S");
    t.eq(203, value(&d, 1, 1), "S");
    let mut d = doc(BASE);
    table(&mut d).anchor = Some(Cell::default());
    table(&mut d).current = Cell::new(1, 1);
    paste(&mut d, "");
    t.eq(205, value(&d, 1, 1), "");
}

fn newline_edit(t: &mut Checks) {
    let mut e = editor("a,b\nc,d\ne,f");
    for k in [Key::Enter, Key::Char('x'), Key::ModEnter, Key::Char('y')] {
        e.update(k);
    }
    e.doc_mut().commit_table_edit();
    t.eq(3182, tab(e.doc()).height(0), 2);
    structure(e.doc_mut(), 0, 0, Row(true));
    t.eq(3183, newlines(tab(e.doc())), [(0, 1)]);
    t.eq(3184, position(e.doc_mut(), 2, 0).line, 3)
}

fn find_cells(t: &mut Checks) {
    const TEXT: &str = "name,city,note\nAlice,Paris,red\nBob,Rome,green\nCarol,Paris,blue\n";
    let find = |term: &str, case| {
        let mut e = editor(TEXT);
        e.search.term = term.into();
        e.search.case = case;
        e.find(false, true);
        e
    };
    let cell = |e: &Editor| tab(e.doc()).current;
    let open = |e: &mut Editor, term: &str| {
        e.search.term = term.into();
        e.open_find(false);
        e.dialog.as_ref().unwrap().note.clone()
    };
    let lit = |e: &Editor| {
        draw(e)
            .cells
            .iter()
            .filter(|c| c.style == render::Style::Find)
            .count()
    };
    t.ok(1461, editor(TEXT).doc().table.is_some());
    let mut e = find("Paris", false);
    t.eq(1462, cell(&e), Cell::new(1, 1));
    t.eq(1463, e.status.as_str(), "Match 1 of 2 in B2");
    e.find(false, false);
    t.eq(1464, cell(&e), Cell::new(3, 1));
    t.eq(1465, e.status.as_str(), "Match 2 of 2 in B4");
    e.find(false, false);
    t.eq(1466, cell(&e), Cell::new(1, 1));
    e.find(false, false);
    e.find(true, false);
    t.eq(1467, cell(&e), Cell::new(1, 1));
    e.find(true, false);
    t.eq(1468, cell(&e), Cell::new(3, 1));
    t.eq(1469, cell(&find("rol", false)), Cell::new(3, 0));
    let miss = find("zzz", false);
    t.eq(
        1470,
        (cell(&miss), miss.status.starts_with("Not found")),
        (Cell::new(0, 0), true),
    );
    t.eq(1471, cell(&find("paris", false)), Cell::new(1, 1));
    t.ok(1472, find("paris", true).status.starts_with("Not found"));
    let mut e = editor(TEXT);
    t.eq(1478, lit(&e), 0);
    t.eq(1473, open(&mut e, "Paris"), "2 matching cells");
    t.ok(1476, lit(&e) >= 10);
    t.eq(1474, open(&mut e, "Rome"), "1 matching cell");
    t.eq(1475, open(&mut e, "zzz"), "No matches");
    t.eq(1477, lit(&e), 0);
    let grid = (0..=2000)
        .map(|r| {
            (0..20)
                .map(|c| (r * c).to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut e = editor(&grid);
    t.eq(1479, open(&mut e, "1"), "");
    e.update(Key::Esc);
    e.search.term = "3999".into();
    e.find(false, true);
    t.ok(1480, e.status.starts_with("Found in "));
}

#[path = "csv_fuzz.rs"]
mod fuzz;
