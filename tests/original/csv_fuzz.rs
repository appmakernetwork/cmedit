//! The three 600-operation streams in Spec.hs. Recompute the independent
//! reference after *every* mutation, including during a live cell edit.
//! Record failures per invariant. A one-past-end cursor discrepancy should
//! not hide a later width, dirty-state or embedded-newline regression.
use super::*;
use crate::input::Mods;
fn run_op(e: &mut Editor, r: usize) {
    use crate::original::editor::keys;
    use Key::*;
    let op = r % 21;
    // Rust has a live editor above the table. The next direct table
    // operation closes the prior editor without moving to the next row.
    e.doc_mut().commit_table_edit();
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    let edit = Function(2, Mods::default());
    let d = e.doc_mut();
    let at = tab(d).current;
    match op {
        0 => set(d, at.row, at.col, &"x".repeat(1 + r % 40)),
        1 => set(d, at.row, at.col, "s"),
        2 | 12 => {
            e.update(Nav(
                if op == 2 {
                    crate::input::Nav::Down
                } else {
                    crate::input::Nav::Up
                },
                alt,
            ));
        }
        3 => {
            e.update(Nav(
                crate::input::Nav::Delete,
                Mods {
                    ctrl: true,
                    ..Default::default()
                },
            ));
        }
        4 | 13 => {
            e.update(Nav(
                if op == 4 {
                    crate::input::Nav::Right
                } else {
                    crate::input::Nav::Left
                },
                Mods { shift: true, ..alt },
            ));
        }
        5 => {
            e.update(Alt('\x7f'));
        }
        6 | 7 => {
            d.undo(op == 7);
        }
        8 => {
            keys(e, [Char('w'), ModEnter, Char('q')]);
            e.doc_mut().commit_table_edit();
        }
        9 => {
            e.update(edit);
            keys(e, "widen".chars().map(Char));
        }
        10 => {
            keys(e, [edit, Backspace, Backspace]);
            e.doc_mut().commit_table_edit();
        }
        11 => keys(e, [edit, Char('z'), Esc]),
        14 => change(d, |t, b| {
            for row in 0..t.rows() {
                for col in 0..t.row_len(row) {
                    let cell = Cell::new(row, col);
                    let mut v = t.value(b, cell);
                    if v.pop().is_none() {
                        v.push('f');
                    }
                    t.set(b, cell, &v)?;
                }
            }
            Ok(())
        }),
        15 => change(d, |t, b| {
            let old = t.current.col;
            t.current.col = r % t.cols();
            // The editor toggles an already-sorted column. Choose the
            // requested direction within this single undo transaction.
            let desc = r % 2 == 1;
            if t.sort(b, desc)? != desc {
                t.sort(b, desc)?;
            }
            t.current.col = old;
            t.clamp();
            Ok(())
        }),
        16 => keys(
            e,
            [
                Nav(crate::input::Nav::Right, shift),
                Nav(crate::input::Nav::Down, shift),
                Backspace,
            ],
        ),
        17 => {
            e.update(Paste("P,Q\nR,S".into()));
        }
        18 => keys(
            e,
            [Nav(crate::input::Nav::Right, shift), Paste("one".into())],
        ),
        19 => d.mark_saved(),
        _ => {
            let t = table(d);
            t.current = Cell::new(r % (t.rows() + 1), r / 7 % (t.cols() + 1));
            t.clamp();
        }
    }
}
fn scan(b: &Buffer) -> Grid {
    // A rope has no final record terminator. Supply one for the
    // character-based reference scanner, preserving a final empty row.
    reference(&format!("{}\n", b.text()), ',')
}
fn difference(a: &Grid, b: &Grid) -> Dirty {
    if a.len() != b.len() {
        return Dirty::Shape;
    }
    let mut n = 0;
    for (x, y) in a.iter().zip(b) {
        if x.len() != y.len() {
            return Dirty::Shape;
        }
        for (u, v) in x.iter().zip(y) {
            n += usize::from(u != v);
        }
    }
    Dirty::Cells(n)
}
fn serialized(s: &str) -> String {
    if s.contains(['"', ',', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}
fn check(d: &mut Document, seed: usize) -> ([bool; 4], [bool; 5]) {
    let mut ok = [true; 4];
    // Rebuilt index, serialized count, real cell, one past the final
    // cell, and the reverse text-to-cell map.
    let mut nl = [true; 5];
    let a = scan(&d.buffer);
    let b = scan(d.saved_buffer());
    let saved = Table::build(d.saved_buffer(), ',').unwrap();
    let copy = Table::build(&d.buffer, ',').unwrap();
    let current = grid(&d.buffer, tab(d));
    let baseline = grid(d.saved_buffer(), &saved);
    let delta = difference(&a, &b);
    ok[0] = tab(d).widths == copy.widths;
    ok[1] = d.modified() == (a != b);
    ok[2] = current == a && baseline == b && difference(&current, &baseline) == delta;
    ok[3] = difference(&grid(&d.buffer, &copy), &baseline) == delta;
    let breaks = newlines(tab(d));
    nl[0] = breaks == newlines(&copy);
    let rows = a
        .iter()
        .map(|row| row.iter().map(|s| serialized(s)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let mut starts = Vec::with_capacity(rows.len());
    let mut next = 0;
    let mut map = vec![];
    for (r, row) in rows.iter().enumerate() {
        starts.push(next);
        let n = row.join(",").matches('\n').count();
        if n != 0 {
            map.push((r, n));
        }
        next += 1 + n;
    }
    nl[1] = breaks == map;
    let n = rows.len();
    let t = d.table.as_mut().unwrap();
    if t.rows() != n {
        return (ok, [nl[0], nl[1], false, false, false]);
    }
    let restore = (t.current, t.anchor, t.edit.take());
    for r in [0, n - 1, seed % n] {
        let row = &rows[r];
        let mut pre = String::new();
        for c in 0..=row.len() {
            t.current = Cell::new(r, c);
            let p = Pos::new(
                starts[r] + pre.matches('\n').count(),
                pre.rsplit('\n').next().unwrap().chars().count(),
            );
            nl[2 + usize::from(c == row.len())] &= t.serialized(&d.buffer).position(t.current) == p;
            if let Some(field) = row.get(c) {
                pre.push_str(field);
                pre.push(',');
            }
        }
    }
    // A negative position has already saturated to zero in Rust's Pos.
    for y in [
        -1,
        0,
        n as isize - 1,
        n as isize,
        n as isize + 2,
        (seed % (n + 4)) as isize,
    ] {
        let r = starts
            .partition_point(|&i| i as isize <= y)
            .saturating_sub(1)
            .min(n - 1);
        for x in [-1, 0, 3, 9] {
            let mut col = 0;
            let mut offset = 0;
            for (j, s) in rows[r].iter().enumerate() {
                if offset > x {
                    break;
                }
                col = j;
                offset += s.chars().count() as isize + 1;
            }
            let mapped = t
                .serialized(&d.buffer)
                .cell_at(Pos::new(y.max(0) as usize, x.max(0) as usize));
            nl[4] &= mapped == Cell::new(r, col);
        }
    }
    (t.current, t.anchor, t.edit) = restore;
    (ok, nl)
}
pub(super) fn run(t: &mut Checks) {
    for (i, (source, mut seed)) in [
        (WIDTHS, 7_u64),
        ("k,a,bb,3,x\n1,2,3,4,5\nz,,q,,w\nm,n,o,p,q", 1234567),
        ("a,\"b\nc\"\n\"d\ne\nf\",g\nh,i\n\"j\nk\",\"l\nm\"", 99),
    ]
    .into_iter()
    .enumerate()
    {
        let mut e = editor(source);
        let mut bad = [0u16; 4];
        let mut bad_nl = [0u16; 5];
        for _ in 0..600 {
            seed = (seed * 1103515245 + 12345) % 2147483648;
            run_op(&mut e, seed as usize);
            let (ok, nl) = check(e.doc_mut(), seed as usize);
            for j in 0..4 {
                bad[j] += u16::from(!ok[j]);
            }
            for j in 0..5 {
                bad_nl[j] += u16::from(!nl[j]);
            }
        }
        t.eq(2864 + i, bad, [0; 4]);
        t.eq(2867 + i, bad_nl, [0; 5]);
    }
}
