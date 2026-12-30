//! Spec.hs workbook calculations. Hosted under office::formula in test
//! builds so the same parser, limits and answer insertion are exercised.
use super::super::{Pending, worksheet};
use super::{Grid, Node, functions::FUNCTIONS, parse, resolve, resolve_within, value::show_number};
use crate::original::Checks;
use std::collections::HashMap;

#[rustfmt::skip]
const EXPRESSIONS:&[(usize,&str,&str)]=&[
    (1217, "=SUM(A1:A5)", "105"),
    (1218, "=(2+3)*4^2-10/4", "77.5"),
    (1219, "=2^3^2", "64"),
    (1220, "=-A1+5", "-5"),
    (1221, "=50%*A2", "10"),
    (1222, "=\"a\"&1&TRUE", "a1TRUE"),
    (1223, "=A1<A2", "TRUE"),
    (1224, "=\"AB\"=\"ab\"", "TRUE"),
    (1225, "=J5+1", "1"),
    (1226, "=\"3\"+1", "4"),
    (1227, "=\"three\"+1", "#VALUE!"),
    (1228, "=AVERAGE(A1:A5)", "21"),
    (1229, "=MIN(A1:A5)&\"/\"&MAX(A1:A5)", "5/40"),
    (1230, "=COUNT(A1:B5)", "5"),
    (1231, "=COUNTA(A1:B5)", "10"),
    (1232, "=MEDIAN(A1:A5)", "20"),
    (1233, "=PRODUCT(A1:A3)", "6000"),
    (1234, "=SUM(A1:B5)", "105"),
    (1235, "=SUMPRODUCT(A1:A3,A1:A3)", "1400"),
    (1236, "=IF(A1>5,\"yes\",\"no\")", "yes"),
    (1237, "=IF(A1>50,\"yes\",\"no\")", "no"),
    (1238, "=IF(A1>50,\"yes\")", "FALSE"),
    (1239, "=IF(SUM(A1:A5)>100,ROUND(AVERAGE(A1:A5),1),0)", "21"),
    (1240, "=AND(A1>5,A2>5)&\"|\"&OR(A1>500,A2>500)", "TRUE|FALSE"),
    (1241, "=NOT(A1>5)", "FALSE"),
    (1242, "=IFERROR(A1/0,\"oops\")", "oops"),
    (1243, "=IFERROR(A1+1,\"oops\")", "11"),
    (1244, "=IF(A1=0,A2/A1,\"safe\")", "safe"),
    (1245, "=SUMIF(A1:A5,\">=20\")", "90"),
    (1246, "=COUNTIF(A1:A5,\">15\")", "3"),
    (1247, "=COUNTIF(B1:B5,\"row3\")", "1"),
    (1248, "=COUNTIF(B1:B5,\"row*\")", "5"),
    (1249, "=SUMIF(B1:B5,\"row3\",A1:A5)", "30"),
    (1250, "=AVERAGEIF(A1:A5,\">=20\")", "30"),
    (1251, "=ROUND(10/3,2)", "3.33"),
    (1252, "=ROUND(2.5,0)", "3"),
    (1253, "=ROUND(-2.5,0)", "-3"),
    (1254, "=ROUNDUP(3.01,1)", "3.1"),
    (1255, "=ROUNDDOWN(3.99,1)", "3.9"),
    (1256, "=ROUND(1234,-2)", "1200"),
    (1257, "=MOD(17,5)&\"|\"&ABS(-4.5)", "2|4.5"),
    (1258, "=INT(-1.5)", "-2"),
    (1259, "=POWER(2,10)&\"|\"&SQRT(16)", "1024|4"),
    (1260, "=MOD(1,0)", "#DIV/0!"),
    (1261, "=SQRT(-1)", "#NUM!"),
    (1262, "=UPPER(LEFT(\"hello world\",5))&\"-\"&LEN(\"abc\")", "HELLO-3"),
    (1263, "=RIGHT(\"abcdef\",2)&MID(\"abcdef\",2,3)", "efbcd"),
    (1264, "=TRIM(\"  a   b  \")", "a b"),
    (1265, "=CONCATENATE(\"a\",1,\"b\")", "a1b"),
    (1266, "=SUBSTITUTE(\"a-b-c\",\"-\",\"+\")", "a+b+c"),
    (1267, "=TEXTJOIN(\",\",TRUE,B1:B3)", "row1,row2,row3"),
    (1268, "=VLOOKUP(30,A1:B5,2,FALSE)", "row3"),
    (1269, "=VLOOKUP(31,A1:B5,2,FALSE)", "#N/A"),
    (1270, "=MATCH(30,A1:A5,0)", "3"),
    (1271, "=INDEX(B1:B5,2)", "row2"),
    (1272, "=ISNUMBER(A1)&ISTEXT(B1)&ISBLANK(J5)", "TRUETRUETRUE"),
    (1273, "=SUM(A:A)", "105"),
    (1274, "=SUM(1:1)", "10"),
    (1275, "=Other!A1+1", "100"),
    (1276, "=Nope!A1", "#REF!"),
    (1277, "=$A$1+1", "11"),
    (1278, "=A1/0", "#DIV/0!"),
    (1279, "=A1/0+1", "#DIV/0!"),
    (1280, "=NA()+1", ""),
    (1315, "=LEN(REPT(\"x\",32767))", "32767"),
    (1316, "=REPT(\"x\",32768)", "#VALUE!"),
    (1317, "=REPT(\"abcd\",8192)", "#VALUE!"),
    (1318, "=LEN(REPT(\"\",1000000000))", "0"),
    (1319, "=REPT(REPT(REPT(\"x\",1000),1000),1000)", "#VALUE!"),
    (1320, "=LEN(REPT(REPT(\"x\",1000),1000))", "#VALUE!"),
    (1321, "=REPT(\"x\",1E+300)", "#VALUE!"),
    (1322, "=REPT(\"x\",20000)&REPT(\"y\",20000)", "#VALUE!"),
    (1323, "=LEN(REPT(\"x\",20000)&REPT(\"y\",12767))", "32767"),
    (1324, "=CONCATENATE(REPT(\"x\",20000),REPT(\"y\",20000))", "#VALUE!"),
    (1325, "=CONCAT(B1:B3,\"-\",A1)", "row1row2row3-10"),
    (1326, "=TEXTJOIN(REPT(\"-\",20000),TRUE,B1:B5)", "#VALUE!"),
    (1327, "=TEXTJOIN(\", \",TRUE,B1:B3)", "row1, row2, row3"),
    (1328, "=SUBSTITUTE(REPT(\"a\",1000),\"a\",REPT(\"b\",1000))", "#VALUE!"),
    (1329, "=LEN(SUBSTITUTE(REPT(\"a\",100),\"a\",\"bcd\"))", "300"),
    (1332, "=COUNTIF(B1:B5,\"row?\")", "5"),
    (1333, "=COUNTIF(B1:B5,\"*w3\")", "1"),
    (1334, "=COUNTIF(B1:B5,\"r*o*w*5\")", "1"),
    (1335, "=COUNTIF(B1:B5,\"row1*\")", "1"),
    (1336, "=COUNTIF(B1:B5,\"ow?\")", "0"),
];

fn cell(g: &Grid, row: usize, col: usize) -> String {
    super::Index::new(g)
        .text(super::Key { sheet: 0, row, col })
        .into_owned()
}
fn calc(formulas: &[(usize, &str)]) -> (Grid, (usize, usize)) {
    let mut g = Grid::default();
    for (r, n) in ["10", "20", "30", "40", "5", ""].into_iter().enumerate() {
        g.new_row(r).unwrap();
        if r < 5 {
            g.cell(0, n).unwrap();
            g.cell(1, &format!("row{}", r + 1)).unwrap();
        }
        if let Some((_, src)) = formulas.iter().find(|(i, _)| *i == r) {
            g.missing(9, src).unwrap()
        } else {
            g.cell(9, "").unwrap()
        }
    }
    let mut other = Grid::default();
    other.new_row(0).unwrap();
    other.cell(0, "99").unwrap();
    other.cell(9, "").unwrap();
    let mut book = [("Calc".into(), g), ("Other".into(), other)];
    let counts = resolve(&mut book, &|| false).unwrap();
    let [(_, out), _] = book;
    (out, counts)
}
fn evaluate(s: &str) -> (String, (usize, usize)) {
    let (g, counts) = calc(&[(5, s)]);
    (cell(&g, 5, 9), counts)
}
fn single(g: Grid, name: &str) -> (Grid, (usize, usize)) {
    let mut book = [(name.into(), g)];
    let counts = resolve(&mut book, &|| false).unwrap();
    let [(_, g)] = book;
    (g, counts)
}
pub(crate) fn run(t: &mut Checks) {
    for &(id, s, want) in EXPRESSIONS {
        t.eq(id, evaluate(s).0, want)
    }
    let (result, (c, u)) = evaluate("=XIRR(A1:A5,A1:A5)");
    t.eq(1281, result, "");
    t.eq(1282, c, 0);
    t.eq(1283, u, 1);
    let (result, counts) = evaluate("=SUM(A1:A5");
    t.eq(1284, result, "");
    t.eq(1285, counts, (0, 1));
    t.eq(1286, evaluate("=SUM(A1:A5)").1, (1, 0));
    t.ok(
        1287,
        [
            "SUM",
            "AVERAGE",
            "IF",
            "COUNT",
            "MIN",
            "MAX",
            "ROUND",
            "SUMIF",
            "COUNTIF",
            "VLOOKUP",
            "CONCATENATE",
            "IFERROR",
        ]
        .iter()
        .all(|s| FUNCTIONS.contains(s)),
    );
    t.ok(
        1288,
        ["TODAY", "NOW", "RAND"]
            .iter()
            .all(|s| !FUNCTIONS.contains(s)),
    );
    t.eq(
        1289,
        cell(&calc(&[(0, "=SUM(A1:A5)"), (1, "=J1*2")]).0, 1, 9),
        "210",
    );
    t.eq(
        1290,
        cell(&calc(&[(0, "=J2"), (1, "=J1")]).0, 0, 9),
        "#CYCLE!",
    );
    let mut g = Grid::default();
    for i in 0..500 {
        g.new_row(i).unwrap();
        g.cell(0, "1").unwrap();
        let src = if i == 499 {
            "A500".into()
        } else {
            format!("B{}+A{}", i + 2, i + 1)
        };
        g.missing(1, &src).unwrap()
    }
    let (g, (n, _)) = single(g, "Up");
    t.eq(1291, cell(&g, 0, 1), "500");
    t.eq(1292, n, 500);
    for (i, (src, want)) in [
        ("=J6", "#CYCLE!"),
        ("=SUM(J1:J6)", "#CYCLE!"),
        ("=INDEX(A1:B5,2,2)", "row2"),
        ("=INDEX(A1:B5,MATCH(30,A1:A5,0),2)", "row3"),
        ("=INDEX(B1:B5,4)", "row4"),
        ("=INDEX(A1:B5,2,3)", "#REF!"),
        ("=VLOOKUP(20,A1:B5,2,FALSE)", "row2"),
        ("=VLOOKUP(25,A1:B4,2)", "row2"),
        ("=VLOOKUP(25,A1:B4,2,FALSE)", "#N/A"),
        ("=HLOOKUP(10,A1:B5,2,FALSE)", "20"),
        ("=CEILING(-2.1,1)", "-2"),
        ("=FLOOR(-2.1,1)", "-3"),
        ("=CEILING(2.1,1)+FLOOR(2.9,1)", "5"),
        ("=SUBSTITUTE(\"aXbXc\",\"X\",\"-\",2)", "aXb-c"),
        ("=SUBSTITUTE(\"aXbXc\",\"X\",\"-\")", "a-b-c"),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1293 + i, evaluate(src).0, want)
    }
    for (i, (n, want)) in [
        (30., "30"),
        (3.25, "3.25"),
        (0.1 + 0.2, "0.3"),
        (0., "0"),
        (-1.5, "-1.5"),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1308 + i, show_number(n), want)
    }
    let parse = |s: &str| {
        let mut nodes = vec![];
        let root = parse::parse(s, 0, &HashMap::new(), &[(6, 10)], &mut nodes)?;
        nodes.into_iter().nth(root)
    };
    t.ok(
        1313,
        ["SUM(A1)", "=SUM(A1)"]
            .iter()
            .all(|s| matches!(parse(s),Some(Node::Call("SUM",args)) if args.as_ref()==[0]))
            && evaluate("SUM(A1)") == evaluate("=SUM(A1)"),
    );
    t.ok(3866,[(0,0),(0,25),(0,26),(11,27),(999,701),(5,702)].into_iter().all(|(row,col)|{
        let address=crate::csv::Cell::new(row,col).name();
        let mut nodes=vec![];
        let root=parse::parse(&format!("={address}"),0,&HashMap::new(),&[(1000,703)],&mut nodes);
        matches!(root.and_then(|i|nodes.get(i)),Some(Node::Cell(k)) if (k.col,k.row)==(col,row))
    }));
    t.ok(1314, parse("=1+XIRR(A1)").is_none());
    t.ok(1346, parse("=VAT*2").is_none());
    t.ok(1347, matches!(parse("=A1:B2"), Some(Node::Area(_))));
    let mut g = Grid::default();
    g.new_row(0).unwrap();
    g.cell(0, "abcdefgh").unwrap();
    for i in 1..=30 {
        g.new_row(i).unwrap();
        g.missing(0, &format!("=A{i}&A{i}")).unwrap()
    }
    let (g, (n, _)) = single(g, "D");
    t.ok(
        1330,
        cell(&g, 1, 0).len() == 16
            && cell(&g, 11, 0).len() == 16384
            && cell(&g, 12, 0) == "#VALUE!"
            && cell(&g, 30, 0) == "#VALUE!",
    );
    t.eq(1331, n, 30);
    let check = |name: &str, text: &str, s: &str| {
        let mut g = Grid::default();
        g.new_row(0).unwrap();
        g.cell(0, text).unwrap();
        g.missing(1, s).unwrap();
        cell(&single(g, name).0, 0, 1)
    };
    t.eq(
        1337,
        check(
            "W",
            &"a".repeat(3000),
            r#"=COUNTIF(A1,"*a*a*a*a*a*a*a*a*b")&"/"&COUNTIF(A1,"*a*a*a*a*a*a*a*a")"#,
        ),
        "0/1",
    );
    let mut g = Grid::default();
    for (i, s) in [
        "007",
        "1.50",
        "-3",
        "+3",
        ".5",
        "5.",
        "1e3",
        " 12 ",
        "0.1",
        "-0.25",
        "123456789012345678",
        "x1",
        "1,5",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        let n = i + 1;
        g.new_row(i).unwrap();
        g.cell(0, s).unwrap();
        g.missing(1, &format!(r#"=IF(ISNUMBER(A{n}),A{n}*2,"text")"#))
            .unwrap();
    }
    let g = single(g, "N").0;
    t.eq(
        1338,
        (0..14).map(|i| cell(&g, i, 1)).collect::<Vec<_>>(),
        [
            "14",
            "3",
            "-6",
            "6",
            "1",
            "10",
            "2000",
            "24",
            "0.2",
            "-0.5",
            "2.469136e17",
            "text",
            "text",
            "text",
        ],
    );
    t.eq(
        1339,
        check("L", &"9".repeat(5000), "=ISNUMBER(A1)"),
        "FALSE",
    );
    budgets(t);
    workbook(t);
    references(t);
}
fn sums(rows: usize, values: &[&str], count: usize, expr: &str) -> [(String, Grid); 2] {
    let mut data = Grid::default();
    for i in 0..rows {
        data.new_row(i).unwrap();
        for (c, x) in values.iter().enumerate() {
            data.cell(c, x).unwrap()
        }
    }
    let mut f = Grid::default();
    for i in 0..count {
        f.new_row(i).unwrap();
        f.missing(0, expr).unwrap()
    }
    [("Data".into(), data), ("F".into(), f)]
}
fn budgets(t: &mut Checks) {
    let small = || sums(100, &["1", "2", ""], 40, "=SUM(Data!A:XFD)");
    let mut full = small();
    let counts = resolve(&mut full, &|| false).unwrap();
    t.ok(
        1340,
        counts == (40, 0) && (0..40).all(|i| cell(&full[1].1, i, 0) == "300"),
    );
    let mut cut = small();
    let (n, u) = resolve_within(&mut cut, 2000, &|| false).unwrap();
    t.ok(1341, (1..10).contains(&n));
    t.eq(1342, n + u, 40);
    t.ok(
        1343,
        (0..40).all(|i| cell(&cut[1].1, i, 0) == if i < n { "300" } else { "" }),
    );
    let mut big = sums(2000, &["1"; 100], 2000, "=SUM(Data!A1:XFD1048576)");
    let now = std::time::Instant::now();
    let counts = resolve_within(&mut big, 1_000_000, &|| false).unwrap();
    let elapsed = now.elapsed();
    t.eq(1344, counts, (4, 1996));
    t.ok(1345, elapsed.as_secs() < 10);
}
fn workbook(t: &mut Checks) {
    let read = |body: &str| {
        worksheet(&format!(r#"<worksheet><sheetData><row r="1"><c r="A1">{body}</c></row></sheetData></worksheet>"#),&[],&||false).unwrap()
    };
    let g = read("<f>SUM(B1:C1)</f><v>999</v>");
    t.ok(1348, g.text == "999" && g.pending.is_empty());
    for (id, s, want) in [
        (1349, "<f>SUM(B1:C1)</f>", "SUM(B1:C1)"),
        (1350, r#"<f t="shared" si="0"/>"#, ""),
    ] {
        let g = read(s);
        t.ok(
            id,
            g.text.is_empty()
                && matches!(&g.pending[..],[p] if p.row==0&&p.col==0&&p.source(&g)==want),
        )
    }
    t.eq(1351, read("<f>SUM(B1:C1)</f><v>7</v>").text, "7");
    // Deliberately inconsistent workbook in Spec.hs: the resolver is given
    // a pending formula even for C1 where the producer already supplied 999.
    let mut g = Grid::default();
    g.new_row(0).unwrap();
    g.cell(0, "10").unwrap();
    g.cell(1, "20").unwrap();
    g.cell(2, "999").unwrap();
    g.pending.push(Pending {
        row: 0,
        col: 2,
        at: g.text.len() as u32,
        source: Pending::store(&mut g.sources, "SUM(A1:B1)"),
    });
    g.unanswered += 1;
    g.missing(3, "SUM(A1:B1)").unwrap();
    let (g, counts) = single(g, "S");
    t.eq(1352, g.text, "10,20,30,30");
    t.eq(1353, counts, (2, 0));
    let mut g = Grid::default();
    g.new_row(0).unwrap();
    g.cell(0, "a").unwrap();
    let (g, counts) = single(g, "S");
    t.ok(1354, g.text == "a" && counts == (0, 0));
}

fn references(t: &mut Checks) {
    for (id, addr, expected) in [
        (1068, "A1", Some((0, 0))),
        (1069, "AB12", Some((27, 11))),
        (1070, "hello", None),
    ] {
        let mut nodes = vec![];
        let root = parse::parse(
            &format!("={addr}"),
            0,
            &HashMap::new(),
            &[(1000, 703)],
            &mut nodes,
        );
        let cell = match root.and_then(|i| nodes.get(i)) {
            Some(Node::Cell(k)) => Some((k.col, k.row)),
            _ => None,
        };
        t.eq(id, cell, expected);
    }
}
