//! RenderCacheSpec A–C. Compare the actual clipped writer and screen with
//! the cells from Haskell's list implementation, including marks, links,
//! colours and diagnostic underlines. See tools/original_rows.py.
use super::{Screen, Style, TextRow, theme::Theme};
use crate::{
    buffer::Pos,
    config::Config,
    editor::Editor,
    link::Span,
    lint::{Diagnostic, Severity, Tool},
    original::{Checks, editor::load},
    syntax::{Run, Token},
    vt::{self, Paint},
};

fn themes(t: &mut Checks) {
    use Token::*;
    let named = 0..=16;
    let sample = [vt::TRUE | 0x0c2238, vt::TRUE | 0xffffff, 43, 232];
    let colours = named.chain(sample).collect::<Vec<_>>();
    let exact = |c| c > 16;
    let mut e = Editor::new(10, 30, Config::default());
    let names = [
        "dark-terminal",
        "light-terminal",
        "cherry-blossom",
        "flashbang",
        "midnight",
        "graphite",
    ];
    for (i, name) in names.iter().enumerate() {
        e.config.theme = name.to_string();
        let th = Theme::resolve(&e);
        if i < 2 {
            t.ok(
                7961 + i,
                th.paint(Style::Text).bg == 0
                    && matches!((i, th), (0, Theme::Dark(_)) | (1, Theme::Light(_))),
            );
            continue;
        }
        let mut pass = true;
        let mut idem = true;
        for &fg in &colours {
            for &bg in &colours {
                for flags in [0, vt::BOLD, vt::ITALIC | vt::CURL] {
                    for ul in [0, vt::TRUE | 0xc83232] {
                        // Rust resolves semantic paints at draw time. Exact
                        // colours are represented by an explicit terminal style
                        // and the underline colour is passed to SGR separately.
                        let p = Paint {
                            underline: 0,
                            fg,
                            bg,
                            flags,
                        };
                        let f = |p| th.paint(Style::Terminal(p));
                        let emit = |p: Paint| {
                            let mut out = String::new();
                            p.sgr_with(&mut out, true, ul);
                            out
                        };
                        if exact(fg) && exact(bg) {
                            pass &= f(p) == p && emit(f(p)) == emit(p);
                        }
                        idem &= f(f(p)) == f(p) && emit(f(f(p))) == emit(f(p));
                    }
                }
            }
        }
        let text = [
            Style::Text,
            Style::Gutter,
            Style::ActiveNumber,
            Style::GutterIssue(Severity::Error),
            Style::Selected,
            Style::Marker,
            Style::Find,
            Style::Bracket,
        ];
        let tokens = [
            Text, Keyword, Type, Str, Comment, Number, Function, Builtin, Decorator, Tag, Attr,
            Heading, Emph, Strong, Code, Link, Punct, Property,
        ];
        let mut resolved = true;
        for style in text.into_iter().chain(tokens.map(|k| th.syntax(k))) {
            let p = th.paint(style);
            resolved &= exact(p.fg) && exact(p.bg);
            idem &= th.paint(Style::Terminal(p)) == p;
        }
        let first = 7963 + 3 * (i - 2);
        t.ok(first, pass);
        t.ok(first + 1, idem);
        t.ok(first + 2, resolved);
    }
}
fn ints(input: &str) -> Vec<usize> {
    if input.is_empty() {
        vec![]
    } else {
        input.split(',').map(|v| v.parse().unwrap()).collect()
    }
}
fn pairs(input: &str) -> Vec<(usize, usize)> {
    let nums = ints(input);
    let (pairs, tail) = nums.as_chunks::<2>();
    assert!(tail.is_empty());
    pairs.iter().map(|&[a, b]| (a, b)).collect()
}
fn chars(values: &[usize]) -> String {
    values
        .iter()
        .map(|&n| char::from_u32(n as u32).unwrap())
        .collect()
}
#[derive(Debug, PartialEq, Eq)]
struct Cell {
    glyph: char,
    style: Paint,
    underline: u32,
    link: Option<String>,
    marks: String,
}
impl Cell {
    fn read(row: &str, urls: &[String]) -> Self {
        let v = if row == "_" {
            vec![32, 0, 0, 0, 0, 0]
        } else {
            ints(row)
        };
        Self {
            glyph: char::from_u32(v[0] as u32).unwrap(),
            style: Paint {
                underline: 0,
                fg: v[1] as u32,
                bg: v[2] as u32,
                flags: v[3] as u16,
            },
            underline: v[4] as u32,
            link: v[5].checked_sub(1).map(|i| urls[i].clone()),
            marks: chars(&v[6..]),
        }
    }
    fn at(s: &Screen, y: usize, x: usize) -> Self {
        let c = &s.cells[y * s.cols + x];
        let underline = if let Style::Issue(level, _) = c.style {
            s.theme.diagnostic(level).fg
        } else {
            0
        };
        Self {
            glyph: c.ch,
            style: s.theme.paint(c.style),
            underline,
            link: s.target(y, x).map(str::to_owned),
            marks: c.marks().into(),
        }
    }
}
pub(super) fn diagnostic(span: (usize, usize)) -> Diagnostic {
    Diagnostic {
        pos: Pos::new(0, span.0),
        tool: Tool::Eslint,
        code: String::new(),
        message: String::new(),
        span,
        severity: Severity::Error,
    }
}
fn runs(data: &str, mode: usize, len: usize) -> Vec<Run> {
    use Token::*;
    let tokens = [Text, Keyword, Str, Comment, Number, Function, Type, Punct];
    match mode {
        0 => vec![],
        1 => {
            let mut end = 0;
            pairs(data)
                .into_iter()
                .map(|(n, k)| {
                    end += n;
                    Run {
                        end,
                        token: tokens[k],
                    }
                })
                .collect()
        }
        2 => (0..len)
            .map(|i| Run {
                end: i + 1,
                token: if i % 2 == 0 { Keyword } else { Text },
            })
            .collect(),
        _ => unreachable!(),
    }
}

fn case(input: &str, full: bool) -> Option<usize> {
    let fields = input.split('\t').collect::<Vec<_>>();
    let [tab, ws, start, display, left, w, mode, eol] = ints(fields[0]).try_into().unwrap();
    let line = chars(&ints(fields[1]));
    let sel = pairs(fields[2]).first().copied();
    let links = fields[6]
        .split_whitespace()
        .map(|entry| {
            let mut parts = entry.splitn(3, ',');
            Span {
                start: parts.next().unwrap().parse().unwrap(),
                end: parts.next().unwrap().parse().unwrap(),
                uri: parts.next().unwrap().into(),
            }
        })
        .collect::<Vec<_>>();
    let urls = links.iter().map(|s| s.uri.clone()).collect::<Vec<_>>();
    let mut screen = Screen::default();
    let (row, origin) = if full {
        let cfg = Config {
            tab_width: tab,
            whitespace: ws != 0,
            numbers: false,
            vertical_bar: false,
            horizontal_bar: false,
            wrap: false,
            ..Default::default()
        };
        let mut e = Editor::new(10, 30, cfg);
        let text = if eol != 0 {
            format!("{line}\nnext")
        } else {
            line
        };
        load(&mut e, "/tmp/ref.txt", &text);
        let d = e.doc_mut();
        d.left = left;
        if let Some((a, b)) = sel {
            d.anchor = Some(Pos::new(0, a));
            d.cursor = if eol != 0 {
                Pos::start(1)
            } else {
                Pos::new(0, b)
            };
        }
        super::draw(&e, &mut screen);
        let layout = e.layout();
        assert_eq!(layout.view.width, w);
        (layout.top, layout.left)
    } else {
        screen.reset(1, w);
        let tokens = runs(fields[3], mode, line.chars().count());
        let issues = pairs(fields[5])
            .into_iter()
            .map(diagnostic)
            .collect::<Vec<_>>();
        let matches = pairs(fields[4]).into_iter().map(|(a, b)| a..b).collect();
        let writer = TextRow {
            start: Pos::new(0, start),
            display,
            window: left..left + w,
            tab,
            markers: ws != 0,
            selection: sel.map(|(a, b)| (Pos::new(0, a), Pos::new(0, b))),
            selected_eol: Some(eol != 0),
            brackets: None,
            tokens: &tokens,
            issues: &issues,
            matches,
            links,
            base: 0,
            spans: &[],
        };
        // Compare the same logical slice as expandLineCellsDirect,
        // before the screen compositor protects its two physical edges.
        writer.expand(&mut screen, 0, 0, line.chars().skip(start));
        (0, 0)
    };
    let expected = fields[7]
        .split_whitespace()
        .filter(|s| *s != "-")
        .map(|s| Cell::read(s, &urls))
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), w);
    let mut first = None;
    for (k, want) in expected.into_iter().enumerate() {
        let got = Cell::at(&screen, row, origin + k);
        if got != want {
            if first.is_none() && std::env::var_os("CMEDIT_ORIGINAL_ROWS").is_some() {
                eprintln!("{} col {k}: {got:?} != {want:?}", fields[0]);
            }
            first.get_or_insert(k);
        }
    }
    first
}

pub(crate) fn run(t: &mut Checks) {
    themes(t);
    let data = include_str!("rows.tsv").lines().collect::<Vec<_>>();
    assert_eq!(data.len(), 275);
    let failures = data[..250]
        .iter()
        .enumerate()
        .filter_map(|(i, line)| case(line, false).map(|col| (i, col)))
        .collect::<Vec<_>>();
    t.eq(7975, (failures.len(), failures.first().copied()), (0, None));
    for (i, input) in data[250..].iter().enumerate() {
        t.eq(7976 + i, case(input, true), None);
    }
}

#[test]
fn clipped_wide_glyph_keeps_metadata_and_cannot_leak_a_mark() {
    let issues = [diagnostic((0, 1))];
    for window in [0..1, 1..2, 0..2] {
        let mut s = Screen::default();
        s.reset(1, 4);
        let visible = window.len();
        let writer = TextRow {
            start: Pos::ZERO,
            display: 0,
            window,
            tab: 4,
            markers: false,
            selection: Some((Pos::ZERO, Pos::new(0, 1))),
            selected_eol: None,
            brackets: None,
            tokens: &[],
            spans: &[],
            base: 0,
            issues: &issues,
            matches: vec![],
            links: vec![Span {
                start: 0,
                end: 1,
                uri: "https://example.org".into(),
            }],
        };
        writer.draw(&mut s, 0, 1, "中\u{301}".chars());
        for i in 1..=visible {
            let c = Cell::at(&s, 0, i);
            assert_eq!(c.link.as_deref(), Some("https://example.org"));
            assert_eq!(c.style.bg, s.theme.paint(Style::Selected).bg);
            assert_eq!(c.underline, s.theme.diagnostic(Severity::Error).fg);
        }
        assert_eq!(s.cells[1].ch, if visible == 1 { ' ' } else { '中' });
        assert_eq!(
            s.cells[1].marks(),
            if visible == 1 { "" } else { "\u{301}" }
        );
        assert_eq!(s.cells[0], super::Cell::default());
        assert_eq!(s.cells[visible + 1], super::Cell::default());
    }
}

#[test]
fn direct_and_complete_rows_match_reference_cells() {
    let mut count = 0;
    for (index, line) in include_str!("rows.tsv").lines().enumerate() {
        if case(line, index >= 250).is_some() {
            count += 1;
        }
    }
    assert_eq!(count, 0);
}
