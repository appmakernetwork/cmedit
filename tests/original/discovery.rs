//! Spec.hs font discovery. Gate the directory walk on a channel to cancel
//! the first caller, and to time out two observers without a scheduling race.
use super::Driver;
use crate::{
    caps::Caps,
    editor::Editor,
    original::{Checks, Scratch},
    platform::fonts::original_font_system::Catalogue,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(5);
struct Walk {
    _dir: Scratch,
    index: Arc<Catalogue>,
    driver: Driver,
    editor: Editor,
    count: Arc<AtomicUsize>,
    done: Receiver<()>,
    on_start: Sender<()>,
    started: Receiver<()>,
}
impl Walk {
    fn new(name: &str) -> Self {
        let dir = Scratch::new();
        dir.file(
            &format!("{name}.ttf"),
            include_bytes!("../data/font/simple.ttf"),
        );
        let (finish, done) = mpsc::channel();
        let (on_start, started) = mpsc::channel();
        let mut driver = Driver::default();
        driver.notify_on_finish(Arc::new(move || {
            let _ = finish.send(());
        }));
        let mut editor = Editor::new(24, 80, Default::default());
        editor.caps = Caps::window((10, 20));
        editor.config.text_font = name.into();
        Self {
            _dir: dir,
            index: Arc::default(),
            driver,
            editor,
            count: Arc::default(),
            done,
            on_start,
            started,
        }
    }
    fn tick(&mut self, gate: Option<Receiver<()>>) {
        let (index, count, roots, on_start) = (
            self.index.clone(),
            self.count.clone(),
            vec![self._dir.0.clone()],
            self.on_start.clone(),
        );
        self.driver
            .tick_with(&mut self.editor, false, move |family, b, i| {
                index.resolve(
                    || {
                        count.fetch_add(1, SeqCst);
                        let _ = on_start.send(());
                        if let Some(gate) = gate {
                            let _ = gate.recv_timeout(LIMIT);
                        }
                        roots
                    },
                    family,
                    b,
                    i,
                )
            });
    }
    fn claim(&mut self) -> Sender<()> {
        let (release, gate) = mpsc::channel();
        self.tick(Some(gate));
        self.started
            .recv_timeout(LIMIT)
            .expect("walk did not start");
        release
    }
    fn result(&mut self, timeout: Duration) -> Option<Vec<String>> {
        self.done.recv_timeout(timeout).ok()?;
        self.tick(None);
        self.editor
            .faces
            .primary
            .as_ref()
            .map(|_| self.index.names())
    }
}
pub(crate) fn run(t: &mut Checks) {
    let mut a = Walk::new("a");
    a.tick(None);
    t.eq(491, a.result(LIMIT), Some(vec!["a.ttf".to_string()]));

    let mut b = Walk::new("b");
    let release = b.claim();
    // Drop the receiver and cancel the claimant while it is in scan().
    b.editor.config.text_font = "builtin".into();
    b.tick(None);
    release.send(()).unwrap();
    b.done.recv_timeout(LIMIT).unwrap();
    b.editor.config.text_font = "b".into();
    b.tick(None);
    t.eq(
        492,
        (b.result(LIMIT), b.count.load(SeqCst)),
        (Some(vec!["b.ttf".to_string()]), 1),
    );

    // The idle test deliberately makes no request for a system font.
    let mut c = Walk::new("c");
    c.editor.config.text_font = "builtin".into();
    c.tick(None);
    t.ok(
        493,
        c.done.recv_timeout(Duration::from_millis(50)).is_ok() && c.index.names() == ["c.ttf"],
    );

    let mut d = Walk::new("d");
    let release = d.claim();
    let a = d.result(Duration::from_millis(50));
    let b = d.result(Duration::from_millis(50));
    release.send(()).unwrap();
    let c = d.result(LIMIT);
    drop(d.driver);
    let callbacks = usize::from(c.is_some()) + d.done.try_iter().count();
    t.eq(
        494,
        (a, b, c, d.count.load(SeqCst), callbacks),
        (None, None, Some(vec!["d.ttf".to_string()]), 1, 1),
    );
}

// Deliver a real completed text-face job with a deterministic font, for
// checking the interaction between face arrival and vector generations.
pub(crate) fn arrive(e: &mut Editor) {
    let mut driver = Driver::default();
    let (wake, rx) = mpsc::channel();
    driver.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    e.caps = Caps::window((8, 16));
    e.config.text_font = "Fixture".into();
    // An immediately ready resolver can be consumed by tick_with itself,
    // especially on one CPU. The vector tests need a *later* face arrival.
    let (release, gate) = mpsc::channel();
    let version = e.faces.version;
    let immediate = driver.tick_with(e, false, move |_, _, _| {
        gate.recv_timeout(LIMIT)
            .expect("font resolver was not released");
        crate::vector::font::Face::parse(
            include_bytes!("../data/font/simple.ttf").as_slice().into(),
            0,
        )
        .map(Arc::new)
    });
    assert!(!immediate);
    assert_eq!(e.faces.version, version);
    release.send(()).unwrap();
    rx.recv_timeout(LIMIT).unwrap();
    assert!(driver.tick(e, false) && e.faces.primary.is_some());
    assert!(!driver.tick(e, false));
    assert_eq!(e.faces.version, version.wrapping_add(1));
}
