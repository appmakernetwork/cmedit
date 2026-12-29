//! RenderCacheSpec D and the original frame-by-frame oracles. Keep the
//! same warm cache over the entire sequence. Compare to a new cold draw
//! every time, including the cell and link arrays and scroll metadata.
use super::{Highlight, Screen, draw, draw_cached, draw_text};
use crate::{
    browser::{Entry, Target},
    buffer::Pos,
    config::Config,
    document::Document,
    editor::Editor,
    formats::{self, Reader, Section, Span},
    input::{
        Key::{self, *},
        Nav::{self as Direction, *},
    },
    lint::{Diagnostic, Severity, Tool},
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{keys, load},
        panel::{NONE, SHIFT},
    },
};

fn doc(rows: usize, cols: usize, name: &str, body: &str) -> Editor {
    let mut e = Editor::new(rows, cols, Config::default());
    load(&mut e, name, body);
    e
}
fn nav(key: Direction) -> Key {
    Key::Nav(key, NONE)
}
fn shift(key: Direction) -> Key {
    Key::Nav(key, SHIFT)
}
struct Frames<'a> {
    t: &'a mut Checks,
    e: Editor,
    cache: Highlight,
    screen: Screen,
}
impl<'a> Frames<'a> {
    fn new(t: &'a mut Checks, e: Editor, id: usize) -> Self {
        let mut suite = Self {
            t,
            e,
            cache: Highlight::default(),
            screen: Screen::default(),
        };
        suite.frame(id);
        suite
    }
    fn frame(&mut self, id: usize) {
        draw_cached(&self.e, &mut self.screen, &mut self.cache);
        let mut cold = Screen::default();
        draw(&self.e, &mut cold);
        self.compare(id, cold);
    }
    fn compare(&mut self, id: usize, cold: Screen) {
        let warm = &self.screen;
        let difference = (warm != &cold).then(|| {
            if let Some(i) = warm.cells.iter().zip(&cold.cells).position(|(a, b)| a != b) {
                format!(
                    "row {} col {} warm {:?} cold {:?}",
                    i / cold.cols,
                    i % cold.cols,
                    warm.cells[i],
                    cold.cells[i]
                )
            } else {
                format!(
                    "screen metadata or links differ, cursors {:?} and {:?}",
                    warm.cursor, cold.cursor
                )
            }
        });
        self.t.eq(id, difference, None);
    }
    fn key(&mut self, id: usize, k: Key) {
        self.e.update(k);
        self.frame(id);
    }
    fn keys(&mut self, id: usize, ks: impl IntoIterator<Item = Key>) {
        keys(&mut self.e, ks);
        self.frame(id);
    }
    fn pos(&mut self, id: usize, y: usize, x: usize) {
        self.e.doc_mut().cursor = Pos::new(y, x);
        self.frame(id);
    }
    fn theme(&mut self, id: usize, name: &str) {
        self.e.config.theme = name.into();
        self.frame(id);
    }
    fn top(&mut self, id: usize, line: usize) {
        self.e.doc_mut().top.line = line;
        self.e.doc_mut().top.segment = 0;
        self.frame(id);
    }
    fn resize(&mut self, id: usize, h: usize, w: usize) {
        self.e.resize(h, w);
        self.frame(id);
    }
    fn bare(&mut self, id: usize) {
        // Rust always shows its chrome. Supply the corresponding enlarged
        // viewport at fixed terminal dimensions to the real row renderer.
        let mut l = self.e.layout();
        l.top = 0;
        l.terminal_top = l.rows;
        l.view.height = l.rows;
        let mut cold = Screen::default();
        let render = |s: &mut Screen, cache: &mut Highlight| {
            s.reset(l.rows, l.cols);
            s.theme = super::theme::Theme::resolve(&self.e);
            draw_text(&self.e, l, s, cache);
        };
        render(&mut self.screen, &mut self.cache);
        render(&mut cold, &mut Highlight::default());
        self.compare(id, cold);
    }
}

fn hits(t: &mut Checks) {
    let text = "const a = 1;\nconst b = \"untouched cached row with enough text to wrap nicely\";\nconst c = 3;\n";
    for i in 0..4 {
        let mut e = doc(14, 30, "/tmp/hit.js", text);
        e.config.wrap = i >= 2;
        if i % 2 != 0 {
            e.config.theme = "graphite".into();
        }
        let mut cache = Highlight::default();
        let mut old = Screen::default();
        let mut new = Screen::default();
        draw_cached(&e, &mut old, &mut cache);
        let runs = cache.cached_runs(1);
        let first = cache.painted(1).unwrap().cells.clone();
        e.update(Char('x'));
        draw_cached(&e, &mut new, &mut cache);
        // Compare the actual rendered cells in the row cache. The final
        // mutable screens also have to match those cells after compositing.
        assert!(runs.is_some() && runs == cache.cached_runs(1));
        let l = e.layout();
        let start = (l.top + 1) * old.cols + l.left;
        t.ok(
            8001 + i,
            cache
                .painted(1)
                .is_some_and(|next| std::sync::Arc::ptr_eq(&first, &next.cells))
                && old.cells[start..start + 11] == first[..11]
                && new.cells[start..start + 11] == first[..11],
        );
    }
}
fn plain(t: &mut Checks) {
    let source = (1..=80)
        .map(|i| {
            format!(
                "const line{i} = {}; // {}\n",
                7 * i,
                "x".repeat(if i == 15 { 140 } else { 20 })
            )
        })
        .collect::<String>();
    let mut f = Frames::new(t, doc(20, 60, "/tmp/test.js", &source), 8005);
    f.key(8006, Char('a'));
    f.key(8007, Char('b'));
    f.key(8008, Enter);
    f.key(8009, Backspace);
    f.key(8010, nav(Down));
    f.keys(8011, std::iter::repeat_n(nav(Down), 5));
    f.key(8012, nav(PageDown));
    let top = f.e.doc().top.line;
    f.top(8013, top + 1);
    f.top(8014, top);
    f.e.doc_mut().top.line = 10;
    f.e.doc_mut().cursor = Pos::start(14);
    f.key(8015, nav(End));
    f.keys(8016, "!!!".chars().map(Char));
    f.keys(8017, [Backspace, Backspace, Backspace]);
    f.key(8018, nav(Home));
    f.key(8019, Ctrl('z'));
    f.key(8020, Ctrl('y'));
    for (id, state) in [(8021, false), (8022, true)] {
        f.e.config.numbers = state;
        f.frame(id);
    }
    for (id, state) in [(8023, true), (8024, false)] {
        f.e.config.whitespace = state;
        f.frame(id);
    }
    for (id, state) in [(8025, false), (8026, true)] {
        f.e.config.horizontal_bar = state;
        f.frame(id);
    }
    for (id, state) in [(8027, false), (8028, true)] {
        f.e.config.vertical_bar = state;
        f.frame(id);
    }
    f.e.config.tab_width = 2;
    f.frame(8029);
    f.e.config.tab_width = 8;
    f.frame(8030);
}
fn syntax(t: &mut Checks) {
    let s = "function demo(x) {\n  const a = 42;\n  const s = \"hello\";\n  return a + x;\n}\n";
    let mut f = Frames::new(t, doc(15, 60, "/tmp/comment.js", s), 8031);
    f.key(8032, Char('/'));
    f.key(8033, Char('*'));
    f.keys(8034, [nav(Down), nav(Down)]);
    f.keys(8035, [Char('*'), Char('/')]);
    f.key(8036, Ctrl('z'));
    f.e.doc_mut().cursor = Pos::new(0, 2);
    f.keys(8037, [Backspace, Backspace]);
}
fn selection(t: &mut Checks) {
    let s = "function foo(alpha, beta) {\n  if (alpha > 0) {\n    return foo(alpha - 1, beta);\n  }\n  return beta;\n}\n";
    let mut f = Frames::new(t, doc(18, 60, "/tmp/sel.js", s), 8038);
    f.keys(8039, std::iter::repeat_n(shift(Right), 5));
    f.keys(8040, [shift(Down), shift(Down)]);
    f.key(8041, shift(Up));
    f.key(8042, nav(Right));
    f.key(8043, Ctrl('a'));
    f.key(8044, nav(Home));
    f.pos(8045, 0, 12);
    f.pos(8046, 0, 26);
    f.pos(8047, 1, 17);
    f.pos(8048, 2, 4);
    f.key(8049, Ctrl('f'));
    f.keys(8050, "alpha".chars().map(Char));
    f.keys(
        8051,
        std::iter::repeat_n(Backspace, 5).chain("beta".chars().map(Char)),
    );
    f.key(8052, Esc);
    f.key(8053, Ctrl('r'));
    f.keys(8054, "return".chars().map(Char));
    f.key(8055, Esc);
}
fn themes(t: &mut Checks) {
    let s = "// comment with https://example.com/docs\nconst greeting = \"hello\";\nfunction add(a, b) {\n  return a + b;\n}\n";
    let mut f = Frames::new(t, doc(18, 70, "/tmp/themes.js", s), 8056);
    f.theme(8057, "graphite");
    f.key(8058, Char(' '));
    f.pos(8059, 2, 19);
    f.keys(8060, [shift(Down), shift(Right)]);
    f.keys(8061, [Ctrl('f'), Char('a')]);
    f.key(8062, Esc);
    f.theme(8063, "midnight");
    f.key(8064, Char('x'));
    f.theme(8065, "cherry-blossom");
    f.key(8066, nav(Down));
    f.theme(8067, "flashbang");
    f.key(8068, Char('y'));
    f.theme(8069, "light-terminal");
    f.key(8070, Char('z'));
    f.theme(8071, "dark-terminal");
    f.e.action(Action::Theme);
    f.frame(8072);
    f.keys(8073, std::iter::repeat_n(nav(Right), 3));
    f.keys(8074, [nav(Right), nav(Right)]);
    f.key(8075, Esc);
    f.e.config.theme = "graphite".into();
    f.key(8076, Function(10, NONE));
    f.key(8077, Esc);
}
pub(crate) fn run(t: &mut Checks) {
    hits(t);
    plain(t);
    syntax(t);
    selection(t);
    themes(t);
    overlays(t);
    unicode(t);
    wrapped(t);
    views(t);
    retention(t);
}

fn overlays(t: &mut Checks) {
    use Severity::*;
    let src = "x = 1\ny = undefined_var + 2\nz = x + y\nprint(z)\n";
    let mut e = doc(18, 70, "/tmp/diag.py", src);
    e.config.theme = "graphite".into();
    let mut f = Frames::new(t, e, 8078);
    let issue = |line, col, severity, code: &str, message: &str| Diagnostic {
        pos: Pos::new(line, col),
        tool: Tool::Ruff,
        code: code.into(),
        message: message.into(),
        span: (col, col + 1),
        severity,
    };
    let undefined = |severity| issue(1, 4, severity, "F821", "undefined name");
    f.e.attach_issues(vec![
        undefined(Error),
        issue(2, 0, Warning, "F841", "unused variable"),
        issue(3, 0, Info, "I001", "info note"),
    ]);
    f.frame(8079);
    f.pos(8080, 1, 5);
    f.e.doc_mut().cursor = Pos::ZERO;
    f.key(8081, Char('#'));
    f.e.attach_issues(vec![undefined(Warning)]);
    f.frame(8082);
    f.e.attach_issues(vec![]);
    f.frame(8083);
    f.e.listed(
        Target::Explorer,
        "/w".into(),
        vec![
            Entry {
                bytes: 0,
                path: "/w/a.py".into(),
                dir: false,
            },
            Entry {
                bytes: 0,
                path: "/w/sub".into(),
                dir: true,
            },
        ],
        true,
    );
    f.e.explorer.focused = false;
    f.frame(8084);
    f.e.explorer.width = 80;
    f.resize(8085, 16, 30);
    f.e.explorer.width = 24;
    f.resize(8086, 18, 70);
    f.e.explorer.collapsed = true;
    f.frame(8087);
    f.e.explorer.collapsed = false;
    f.frame(8088);
    f.key(8089, Function(10, NONE));
    f.key(8090, Esc);
    f.key(8091, Ctrl('p'));
    f.key(8092, Esc);
}
fn unicode(t: &mut Checks) {
    let stacked = format!("e{} end", "\u{301}".repeat(12));
    let s = [
        "\tindented\twith\ttabs and spaces",
        "日本語とASCII混在 https://example.com/path?a=1&b=2 末尾",
        "\u{301}leading combining mark and e\u{301} acute",
        &stacked,
        "ctrl:\x01\x07\x1b invis:\u{200b}\u{feff} emoji:✨ℹ\u{fe0f} ok",
        "plain tail line",
        "",
    ]
    .join("\n");
    let mut f = Frames::new(t, doc(16, 40, "/tmp/uni.txt", &s), 8093);
    f.e.config.whitespace = true;
    f.frame(8094);
    for (i, left) in [1, 2, 3, 10, 20].into_iter().enumerate() {
        f.e.doc_mut().left = left;
        f.frame(8095 + i);
    }
    f.e.doc_mut().left = 0;
    f.e.config.whitespace = false;
    f.frame(8100);
    f.e.doc_mut().select(Pos::new(1, 2), Pos::new(3, 4));
    f.frame(8101);
    f.theme(8102, "cherry-blossom");
    f.e.doc_mut().anchor = None;
    f.e.doc_mut().cursor = Pos::start(1);
    f.key(8103, Char('漢'));
}
fn wrapped(t: &mut Checks) {
    let s = format!(
        "short 0\nshort 1\nshort 2\nshort 3\nshort 4\n{}\n\t日本語 {}\ntail 7\ntail 8\n",
        "alpha beta gamma delta ".repeat(8),
        "https://example.org/x foo(bar) ".repeat(7)
    );
    let mut e = doc(12, 32, "/tmp/wrap.js", &s);
    e.config.wrap = true;
    let mut f = Frames::new(t, e, 8104);
    f.key(8105, Char('!'));
    f.top(8106, 2);
    f.bare(8107);
    f.frame(8108);
    for (id, line) in (8109..=8112).zip(3..=6) {
        f.top(id, line);
    }
    f.e.doc_mut().select(Pos::new(5, 10), Pos::new(6, 15));
    f.top(8113, 5);
    f.e.config.vertical_bar = false;
    f.frame(8114);
    f.e.config.vertical_bar = true;
    f.frame(8115);
    f.e.doc_mut().anchor = None;
    f.e.doc_mut().cursor = Pos::new(5, 5);
    f.key(8116, Char('Z'));
    f.e.config.whitespace = true;
    f.frame(8117);
    f.theme(8118, "graphite");
    f.key(8119, Char('W'));
    f.keys(
        8120,
        [Ctrl('f'), Char('b'), Char('e'), Char('t'), Char('a')],
    );
    f.key(8121, Esc);
    f.resize(8122, 12, 20);
    f.e.config.wrap = false;
    f.frame(8123);
    f.e.config.wrap = true;
    f.frame(8124);
}
fn views(t: &mut Checks) {
    let mut f = Frames::new(
        t,
        doc(18, 60, "/tmp/data.csv", "a,b,c\n1,2,3\n4,5,6\n"),
        8125,
    );
    assert!(f.e.doc().table.is_some());
    f.key(8126, Alt('t'));
    f.key(8127, Char('9'));
    f.key(8128, Alt('t'));
    assert!(f.e.doc().table.is_some());
    f.key(8129, Alt('t'));
    load(
        &mut f.e,
        "/tmp/second.hs",
        "main :: IO ()\nmain = putStrLn \"hi\"\n",
    );
    f.frame(8130);
    f.key(8131, Char(' '));
    f.resize(8132, 5, 10);
    f.resize(8133, 1, 1);
    f.resize(8134, 24, 80);
    let tmp = Scratch::new();
    let mut f = Frames::new(
        t,
        doc(16, 60, "/tmp/start.txt", "plain text\nline 2\n"),
        8135,
    );
    let path = tmp.file("big.js", "const a = 1;\nconst b = \"hi\";\n\ttabbed\tline");
    let mut pg = crate::pager::Pager::open(&path).unwrap();
    let pager = pg.pager.as_mut().unwrap();
    pager.fill(&path, 0, 12).unwrap();
    pager.bytes = 1024;
    let plain = std::mem::replace(f.e.doc_mut(), pg);
    f.frame(8136);
    f.e.doc_mut().left = 3;
    f.pos(8137, 1, 0);
    let rtf = formats::rtf::read(
        r"{\rtf1\ansi {\b Bold} and {\i italic} https://example.com\par Second line}",
    )
    .unwrap();
    *f.e.doc_mut() = Document::reader(Reader::new(formats::Kind::Rtf, vec![rtf]));
    f.e.ensure_visible();
    f.frame(8138);
    let mut pdf = Section::text(
        "Test",
        "  PDF Heading\n\nBody text with https://example.org/p",
    );
    pdf.spans.push(Span {
        start: 2,
        end: 13,
        style: formats::Emphasis {
            bold: true,
            ..Default::default()
        },
        color: None,
    });
    *f.e.doc_mut() = Document::reader(Reader::new(formats::Kind::Pdf, vec![pdf]));
    f.e.doc_mut().anchor = Some(Pos::new(0, 4));
    f.frame(8139);
    *f.e.doc_mut() = plain;
    f.frame(8140);
}
fn retention(t: &mut Checks) {
    use crate::original::allocation::measure;
    use std::{fmt::Write, hint::black_box};
    let big = |name: &str, ch: char| {
        let mut s = String::new();
        let tail = ch.to_string().repeat(250);
        for i in 1..=30000 {
            writeln!(s, "{i}{tail}").unwrap();
        }
        doc(40, 120, name, &s)
    };
    let (mut kept, after) = measure(|| {
        let mut c = Highlight::default();
        let mut s = Screen::default();
        draw_cached(&big("/tmp/big.txt", 'x'), &mut s, &mut c);
        let small = doc(40, 120, "/tmp/small.txt", "hello\n");
        draw_cached(&small, &mut s, &mut c);
        (small, s, c)
    });
    t.ok(8141, after.net < 3 * 1024 * 1024);
    draw_cached(&kept.0, &mut kept.1, &mut kept.2);
    black_box(&kept);
    let render = |twice: bool, name: &str| {
        let mut s = Screen::default();
        let mut c = Highlight::default();
        let mut e = big(name, 'y');
        draw_cached(&e, &mut s, &mut c);
        if twice {
            let old = e.doc().id;
            e = big(name, 'y');
            e.doc_mut().id = old;
            draw_cached(&e, &mut s, &mut c);
        }
        (e, s, c)
    };
    // Also exercise a format whose cache holds the previous rope. The
    // original .txt fixture only visits the plain-text fast path here.
    for path in ["/tmp/revert.txt", "/tmp/revert.js"] {
        let (one, first) = measure(|| render(false, path));
        black_box(one);
        let (mut two, second) = measure(|| render(true, path));
        let within = second.net * 100 < first.net.max(1024 * 1024) * 145;
        if path.ends_with(".txt") {
            t.ok(8142, within);
        } else {
            assert!(within);
        }
        draw_cached(&two.0, &mut two.1, &mut two.2);
        black_box(two);
    }
}
