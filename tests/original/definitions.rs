//! Original scanner columns and lengths with real worker/picker dispatch.
use super::{Scan, start, tick};
use crate::{
    buffer::{Buffer, Pos},
    definition::Language::{self, *},
    document::Document,
    editor::{Editor, Effect},
    input::{Key, Mods, Nav},
    jobs::{Cancellation, Worker},
    original::{Checks, Scratch},
    picker::{Choice, Entry},
    search_panel::Version,
};
use std::{
    path::Path,
    sync::mpsc::sync_channel,
    time::{Duration, Instant},
};

type Case = (
    usize,
    Language,
    &'static str,
    &'static str,
    &'static [(usize, usize)],
);
#[rustfmt::skip]
const CASES:&[Case]=&[
    (3049, Python, "helper", "def helper(x):", &[(4,6)]),
    (3050, Python, "helper", "    async def helper(x):", &[(14,6)]),
    (3051, Python, "Helper", "class Helper(Base):", &[(6,6)]),
    (3052, Python, "helper", "y = helper(x)", &[]),
    (3053, Python, "helper", "def my_helper(x):", &[]),
    (3054, Sql, "member_award", "CREATE OR REPLACE FUNCTION member_award(mid INT)", &[(27,12)]),
    (3055, Sql, "member_award", "create function public.member_award(mid int)", &[(23,12)]),
    (3056, Sql, "MEMBER_AWARD", "create or replace function member_award()", &[(27,12)]),
    (3057, Sql, "do_thing", "CREATE PROCEDURE do_thing()", &[(17,8)]),
    (3058, Sql, "member_award", "SELECT member_award(1);", &[]),
    (3059, Sql, "member_award", "DROP FUNCTION member_award;", &[]),
    (3060, Js, "render", "export async function render(props) {", &[(22,6)]),
    (3061, Js, "render", "const render = (props) => {", &[(6,6)]),
    (3062, Js, "render", "  render: async (e) => {", &[(2,6)]),
    (3063, Js, "render", "  render(props) {", &[(2,6)]),
    (3064, Js, "Widget", "class Widget extends Base {", &[(6,6)]),
    (3065, Js, "render", "  render(props);", &[]),
    (3066, Js, "render", "if (render === (a)) {", &[]),
    (3067, Js, "if", "  if (x) {", &[]),
    (3068, Haskell, "update", "update :: Key -> Editor", &[(0,6)]),
    (3069, Haskell, "update", "update key ed = go", &[(0,6)]),
    (3070, Haskell, "Editor", "data Editor = Editor", &[(5,6)]),
    (3071, Haskell, "update", "  let r = update k e", &[]),
    (3072, Shell, "deploy", "deploy() {", &[(0,6)]),
];
fn hits(e: &Editor) -> Vec<(std::path::PathBuf, Pos, usize)> {
    e.picker
        .iter()
        .flat_map(|p| &p.entries)
        .filter_map(|entry| match &entry.choice {
            Choice::Definition(d) => Some((d.path.clone(), d.pos, d.len)),
            _ => None,
        })
        .collect()
}
pub(crate) fn run(t: &mut Checks) {
    for &(id, lang, name, line, want) in CASES {
        let (tx, rx) = sync_channel(2);
        let mut scan = Scan {
            name: name.into(),
            root: "/proj".into(),
            stop: Cancellation::default(),
            tx,
            total: 0,
        };
        assert!(scan.file(
            Path::new("/proj/example"),
            Buffer::new(line),
            Version::Open(1, 0),
            lang
        ));
        let results = rx
            .try_iter()
            .flatten()
            .map(|entry| {
                let Choice::Definition(d) = entry.choice else {
                    panic!("wrong result type")
                };
                (d.pos.col, d.len)
            })
            .collect::<Vec<_>>();
        t.eq(id, results, want)
    }
    let tmp = Scratch::new();
    let py = tmp.0.join("util.py");
    let sql = tmp.file(
        "pl-helper.sql",
        "\n".repeat(12) + "CREATE OR REPLACE FUNCTION helper()",
    );
    let open = || {
        let mut e = Editor::new(24, 80, Default::default());
        e.listed(
            crate::browser::Target::Explorer,
            tmp.0.clone(),
            vec![crate::browser::Entry {
                bytes: 0,
                path: py.clone(),
                dir: false,
            }],
            true,
        );
        let mut d = Document::new(
            Buffer::new("def helper(x):\n    return x\n\nhelper(1)"),
            Default::default(),
        );
        d.path = Some(py.clone());
        e.loaded(d);
        e.explorer.focused = false;
        e.doc_mut().cursor = Pos::new(3, 2);
        e
    };
    let key = Key::Function(12, Mods::default());
    let mut e = open();
    let req = e.update(key.clone());
    t.ok(
        3076,
        matches!(&req[..],[Effect::Definitions(name,root)] if name=="helper"&&root==&tmp.0),
    );
    t.ok(
        3077,
        e.picker
            .as_ref()
            .is_some_and(|p| p.definition.as_deref() == Some("helper")),
    );
    let mut w: Worker<Vec<Entry>> = Worker::default();
    let drain = |e: &mut Editor, w: &mut Worker<Vec<Entry>>| {
        let now = Instant::now();
        while w.running() {
            assert!(now.elapsed() < Duration::from_secs(10));
            tick(e, w);
            std::thread::yield_now()
        }
    };
    start(&e, "helper".into(), tmp.0.clone(), &mut w);
    drain(&mut e, &mut w);
    let all = hits(&e);
    t.eq(
        3078,
        all.iter()
            .filter(|(p, _, _)| p == &py)
            .map(|(_, p, _)| p.line)
            .collect::<Vec<_>>(),
        [0],
    );
    t.eq(
        3079,
        all.iter().map(|v| &v.0).collect::<Vec<_>>(),
        [&py, &sql],
    );
    t.ok(3081, e.picker.as_ref().is_some_and(|p| !p.walking));
    e.update(Key::Nav(Nav::Down, Mods::default()));
    let effs = e.update(Key::Enter);
    t.ok(
        3082,
        effs.iter()
            .any(|eff| matches!(eff,Effect::DefinitionJump(path,_,_,_) if path==&sql)),
    );
    t.ok(3083, e.picker.is_none());
    t.ok(3084,effs.iter().any(|eff|matches!(eff,Effect::DefinitionJump(path,pos,6,_) if path==&sql&&*pos==Pos::new(12,27))));
    // Replace a completed-but-undrained result. Worker disconnects the old
    // channel at start, in lieu of a generation number on each message.
    let mut e = open();
    e.update(key.clone());
    let (tx, rx) = sync_channel(1);
    let stale = crate::picker::Entry {
        choice: Choice::File(sql.clone().into()),
        label: "stale".into(),
    };
    w.start(move |_, out| {
        out.send(vec![stale]).unwrap();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    start(&e, "helper".into(), tmp.0.clone(), &mut w);
    drain(&mut e, &mut w);
    t.ok(
        3080,
        hits(&e) == all && e.picker.as_ref().unwrap().entries.len() == 2,
    );
    e.update(Key::Esc);
    t.ok(3085, e.picker.is_none() && !e.explorer.focused);
    e.doc_mut().cursor = Pos::start(2);
    let effs = e.update(key);
    t.ok(
        3086,
        e.picker.is_none()
            && !effs
                .iter()
                .any(|eff| matches!(eff, Effect::Definitions(..))),
    );
}
