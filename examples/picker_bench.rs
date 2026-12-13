//! End-to-end in-memory ranking over the file cap. Excludes discovery.
use cmedit_rs::picker::Picker;
use std::{hint::black_box, path::PathBuf, time::Instant};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--trace") {
        return trace();
    }
    let mut p = Picker::new(PathBuf::from("/w"), false, vec![]);
    let start = Instant::now();
    for batch in 0..200 {
        p.add_files(
            (0..250)
                .map(|i| {
                    let n = batch * 250 + i;
                    let module = match n % 60 {
                        0 => "EditorCore",
                        1 => "EditorFind",
                        2 => "editor_picker",
                        3 => "Éditeur",
                        _ => "SceneRendering",
                    };
                    PathBuf::from(format!("/w/src/feature_{:03}/{module}_{n:05}.rs", n % 367))
                })
                .collect(),
        );
    }
    let walk = start.elapsed();
    let mut times = [Vec::new(), Vec::new()];
    let mut checksum = 0u64;
    for _ in 0..15 {
        for (i, q) in [
            "e",
            "ed",
            "edi",
            "edit",
            "edito",
            "editor",
            "editorc",
            "editorco",
            "editorcor",
            "editorcore",
            "edi",
            "ed",
            "",
            "xyz",
        ]
        .iter()
        .enumerate()
        {
            p.field.text = (*q).into();
            let now = Instant::now();
            p.rerank();
            times[usize::from((3..10).contains(&i))].push(now.elapsed().as_nanos());
            black_box(&p.ranked);
            checksum = checksum.wrapping_mul(31).wrapping_add(p.total as u64);
        }
    }
    let [general, narrow] = times.map(|mut v| {
        v.sort_unstable();
        v[v.len() / 2] as f64 / 1e6
    });
    println!(
        "{} files, indexing {:.3} ms, other queries {general:.4} ms, extending a selective query {narrow:.4} ms, totals {checksum:016x}",
        p.entries.len(),
        walk.as_secs_f64() * 1000.
    );
}

fn trace() {
    use std::{
        fmt::Write,
        io::{self, BufRead},
    };
    let new = || Picker::new("/w".into(), false, vec![]);
    let mut picker = new();
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.is_empty() {
            picker = new();
            continue;
        }
        let body = &line[1..];
        match line.as_bytes()[0] {
            b'+' => picker.add_files(
                body.split('|')
                    .map(|s| PathBuf::from("/w").join(s))
                    .collect(),
            ),
            b'?' => {
                picker.field.text = body.to_string();
                picker.rerank()
            }
            b'>' => picker.select(body.parse().unwrap(), 10),
            _ => unreachable!(),
        }
        let mut row = format!("{} {}|", picker.total, picker.selected);
        for (j, &(score, i)) in picker.ranked.iter().enumerate() {
            if j != 0 {
                row.push('|')
            }
            write!(row, "{score}:{}:", picker.choices()[i].label).unwrap();
            for (k, m) in picker.positions(i).into_iter().enumerate() {
                if k != 0 {
                    row.push(',')
                }
                write!(row, "{m}").unwrap();
            }
        }
        println!("{row}");
    }
}
