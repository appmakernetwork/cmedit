//! ImageEditSpec save, save-as, clipboard effects, write cancellation
//! and quit. Publish actual encoded images only inside a private directory.
//! Inject clipboard outcomes at the result boundary; never run a helper.
use super::{
    Jobs, apply,
    picture::{self as driver, Output},
};
use crate::{
    dialog::{Field, Kind},
    editor::{
        Editor, Effect,
        original_picture_ui::{annotated, drag, edit, editing, field, pic, picture, type_keys},
    },
    formats::image::{self, Encoding},
    input::Key,
    original::{Checks, Scratch},
};
use std::{
    fs, io,
    path::Path,
    sync::{Arc, mpsc},
    time::Duration,
};

fn started(e: &mut Editor, effects: Vec<Effect>, jobs: &mut Jobs) {
    assert!(matches!(effects.as_slice(), [Effect::PictureOut(Some(_))]));
    apply(e, effects, jobs);
}
fn wake(jobs: &mut Jobs) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    jobs.picture.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    rx
}
fn finish(e: &mut Editor, jobs: &mut Jobs, rx: mpsc::Receiver<()>) -> Vec<Effect> {
    rx.recv_timeout(Duration::from_secs(10))
        .expect("picture worker timeout");
    let result = jobs.picture.receive().expect("expected picture result");
    driver::finish(e, result)
}
fn replace(e: &Editor) -> bool {
    matches!(
        e.dialog.as_ref().map(|d| &d.kind),
        Some(Kind::PictureReplace(..))
    )
}
fn out(fx: &[Effect], path: &Path) -> bool {
    matches!(fx,[Effect::PictureOut(Some((p,_)))] if p==path)
}
fn gif() -> Editor {
    let mut e = edit(picture("/tmp/anim.gif", "GIF", 200, 100, true));
    type_keys(&mut e, "r");
    drag(&mut e, (20, 20), (80, 60));
    e
}
fn save_as(e: &mut Editor, path: &Path) -> Vec<Effect> {
    if !field(e, Kind::PictureSaveAs) {
        e.update(Key::CtrlShift('s'));
    }
    if let Some(d) = e.dialog.as_mut() {
        d.fields[0] = Field::new("Path:", path.to_str().unwrap())
    }
    e.update(Key::Enter)
}
fn write(t: &mut Checks) {
    let temp = Scratch::new();
    let mut e = annotated();
    let mut original = vec![];
    Encoding::Png
        .write(e.doc().image.as_ref().unwrap(), &mut original, || false)
        .unwrap();
    let path = temp.file("anno.png", &original);
    e.doc_mut().path = Some(path.clone());
    e.doc_mut().stamp = crate::file::stamp(&path).unwrap();
    e.update(Key::Ctrl('s'));
    t.ok(5693, replace(&e));
    t.eq(5694, e.dialog.as_ref().map(|d| d.focus), Some(1));
    let fx = e.update(Key::Enter);
    t.ok(
        5695,
        !fx.iter().any(|v| matches!(v, Effect::PictureOut(_))) && e.dialog.is_none(),
    );
    e.update(Key::Ctrl('s'));
    let fx = e.submit(0);
    t.ok(
        5696,
        out(&fx, &path) && Encoding::for_name(&path) == Some(Encoding::Png),
    );
    let flat = pic(&e).flattened(e.doc().image.as_ref().unwrap());
    let mut jobs = Jobs::default();
    let signal = wake(&mut jobs);
    started(&mut e, fx, &mut jobs);
    let (tool, id) = (pic(&e).tool, pic(&e).state);
    e.update(Key::Char('r'));
    t.ok(
        5698,
        e.picture_busy && (tool, id) == (pic(&e).tool, pic(&e).state),
    );
    finish(&mut e, &mut jobs, signal);
    let bytes = fs::read(&path).unwrap();
    t.ok(
        5697,
        bytes != original && image::read(&bytes).is_ok_and(|img| img.pixels == flat.pixels),
    );
    t.ok(5699, !e.doc().modified() && !e.picture_busy);
    t.ok(5700, pic(&e).written);
    t.ok(5701, e.status.contains("Saved anno.png"));
    // The original PTY replace scenario distinguishes saving twice from
    // saving a picture which has never been edited (assertion 5706).
    assert!(e.update(Key::Ctrl('s')).is_empty());
    assert_eq!(e.status, "No unsaved changes");
    drag(&mut e, (100, 20), (150, 60));
    let fx = e.update(Key::Ctrl('s'));
    t.ok(5702, out(&fx, &path) && e.dialog.is_none());
    let mut failed = annotated();
    failed.update(Key::Ctrl('s'));
    failed.submit(0);
    driver::finish(
        &mut failed,
        Output::File(Err(io::Error::other("disk full"))),
    );
    t.ok(
        5703,
        failed.doc().modified() && field(&failed, Kind::Message),
    );
    let mut clean = editing();
    clean.update(Key::Ctrl('s'));
    t.ok(5706, clean.status.contains("Nothing to save"));
}
fn export(t: &mut Checks) {
    let mut e = gif();
    e.update(Key::Ctrl('s'));
    t.ok(5707, field(&e, Kind::PictureSaveAs));
    t.eq(
        5708,
        e.dialog.as_ref().map(|d| d.value(0)),
        Some("/tmp/anim-edited.png"),
    );
    t.ok(5709, e.status.contains("GIF"));
    t.ok(
        5710,
        out(&e.update(Key::Enter), Path::new("/tmp/anim-edited.png")),
    );
    let mut e = gif();
    e.update(Key::Ctrl('s'));
    save_as(&mut e, Path::new("/tmp/out.bmp"));
    t.ok(
        5711,
        field(&e, Kind::PictureSaveAs) && e.status.contains("PNG or JPEG"),
    );
    t.ok(5573, field(&e, Kind::PictureSaveAs));
    let mut e = gif();
    e.update(Key::Ctrl('s'));
    t.ok(
        5712,
        out(
            &save_as(&mut e, Path::new("/tmp/out")),
            Path::new("/tmp/out.png"),
        ),
    );
    let mut e = gif();
    t.ok(
        5572,
        out(
            &save_as(&mut e, Path::new("/tmp/shot")),
            Path::new("/tmp/shot.png"),
        ),
    );
    let tmp = Scratch::new();
    let path = tmp.0.join("out.jpg");
    let mut e = gif();
    let fx = save_as(&mut e, &path);
    let mut jobs = Jobs::default();
    let signal = wake(&mut jobs);
    let writes = out(&fx, &path);
    started(&mut e, fx, &mut jobs);
    finish(&mut e, &mut jobs, signal);
    t.ok(
        5713,
        writes && fs::read(&path).is_ok_and(|data| data.starts_with(b"\xff\xd8")),
    );
    t.ok(
        5714,
        e.doc().path.as_ref() == Some(&path) && !e.doc().modified(),
    );
    let mut e = annotated();
    t.eq(5715, e.update(Key::Ctrl('c')), [Effect::PictureOut(None)]);
    driver::finish(&mut e, Output::Clipboard(Ok(false)));
    t.ok(5716, e.status.contains("xclip"));
    driver::finish(&mut e, Output::Clipboard(Ok(true)));
    t.ok(5717, e.status.contains("copied") && !e.picture_busy);
    let mut e = picture("/tmp/cells.png", "PNG", 200, 100, false);
    t.eq(5718, e.update(Key::Ctrl('c')), [Effect::PictureOut(None)]);
}
fn cancel(t: &mut Checks) {
    // Rust gives each write a new receiver, not a numeric token. Delay
    // publication until after cancellation, then start the next request.
    let tmp = Scratch::new();
    let path = tmp.0.join("a.png");
    let next = tmp.0.join("b.png");
    let mut e = annotated();
    let mut jobs = Jobs::default();
    let signal = wake(&mut jobs);
    let fx = save_as(&mut e, &path);
    started(&mut e, fx, &mut jobs);
    signal.recv_timeout(Duration::from_secs(10)).unwrap();
    let stop = e.update(Key::Esc);
    t.ok(5704, stop == [Effect::CancelPicture] && e.picture_busy);
    apply(&mut e, stop, &mut jobs);
    t.ok(5705, !e.picture_busy);
    t.ok(5735, !e.picture_busy && e.status == "Cancelled");
    let signal = wake(&mut jobs);
    let fx = save_as(&mut e, &next);
    started(&mut e, fx, &mut jobs);
    t.ok(5737, e.picture_busy && !path.exists());
    t.ok(
        5738,
        e.doc().path.as_deref() == Some(Path::new("/tmp/anno.png")) && e.doc().modified(),
    );
    finish(&mut e, &mut jobs, signal);
    t.ok(
        5740,
        !e.picture_busy
            && e.doc().path.as_ref() == Some(&next)
            && !e.doc().modified()
            && next.exists()
            && !path.exists(),
    );
}
fn quit(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut e = annotated();
    let path = tmp.0.join("anno.png");
    e.doc_mut().path = Some(path);
    e.update(Key::Ctrl('q'));
    t.ok(5719, field(&e, Kind::Unsaved));
    e.update(Key::Enter);
    t.ok(5720, replace(&e));
    let fx = e.submit(0);
    let mut jobs = Jobs::default();
    let signal = wake(&mut jobs);
    started(&mut e, fx, &mut jobs);
    let fx = finish(&mut e, &mut jobs, signal);
    t.ok(5721, fx.contains(&Effect::Quit));
}
pub(crate) fn run(t: &mut Checks) {
    write(t);
    export(t);
    cancel(t);
    quit(t);
    tokens(t);
}

// A fresh result channel and cancellation flag identify each output in
// Rust. Retain the sender for A across B and the copy, so the test can
// actually attempt to publish old replies. No clipboard helper is run.
fn capture(
    e: &mut Editor,
    jobs: &mut Jobs,
    fx: Vec<Effect>,
) -> (crate::jobs::Cancellation, mpsc::SyncSender<Output>) {
    assert!(matches!(fx.as_slice(), [Effect::PictureOut(_)]));
    let (tx, rx) = mpsc::channel();
    e.picture_busy = true;
    jobs.picture
        .start(move |stop, answer| tx.send((stop, answer)).unwrap());
    rx.recv_timeout(Duration::from_secs(10)).unwrap()
}
fn tokens(t: &mut Checks) {
    let dir = Scratch::new();
    let mut e = annotated();
    let mut jobs = Jobs::default();
    let reader = super::display::Reader::default();
    let first = save_as(&mut e, &dir.0.join("a.png"));
    let (a, old) = capture(&mut e, &mut jobs, first);
    let esc = e.update(Key::Esc);
    let pending = !a.stopped() && e.picture_busy;
    apply(&mut e, esc, &mut jobs);
    t.ok(5732, pending && a.stopped() && !e.picture_busy);
    let second = save_as(&mut e, &dir.0.join("b.png"));
    let (b, current) = capture(&mut e, &mut jobs, second);
    t.ok(5736, a.stopped() && !b.stopped());
    let cancelled = old.send(Output::File(Err(io::ErrorKind::Interrupted.into())));
    t.ok(
        5733,
        cancelled.is_err()
            && reader.cancellable(&mut jobs.picture).is_none()
            && e.picture_busy
            && !b.stopped(),
    );
    let late = old.send(Output::File(Err(io::Error::other("boom"))));
    if let Some(result) = reader.cancellable(&mut jobs.picture) {
        driver::finish(&mut e, result);
    }
    t.ok(
        5739,
        late.is_err() && e.dialog.is_none() && e.picture_busy && !e.status.contains("boom"),
    );
    drop(current);
    apply(&mut e, vec![Effect::CancelPicture], &mut jobs);
    let copy = e.update(Key::Ctrl('c'));
    let (_, own) = capture(&mut e, &mut jobs, copy);
    let stale = old.send(Output::Clipboard(Ok(true)));
    t.ok(
        5741,
        stale.is_err() && reader.cancellable(&mut jobs.picture).is_none() && e.picture_busy,
    );
    own.send(Output::Clipboard(Ok(true))).unwrap();
    driver::finish(&mut e, reader.cancellable(&mut jobs.picture).unwrap());
    t.ok(5742, !e.picture_busy && e.status.contains("copied"));
    // The original explicitly delivers imageOutCancelLate for this
    // request. Claim the worker token at the same boundary. An encoded
    // temp file alone is still cancellable, as checked in cancel().
    let mut e = annotated();
    let fx = save_as(&mut e, &dir.0.join("late.png"));
    let (token, reply) = capture(&mut e, &mut jobs, fx);
    assert!(token.begin_commit());
    let esc = e.update(Key::Esc);
    apply(&mut e, esc, &mut jobs);
    t.ok(
        5734,
        e.picture_busy
            && e.status.contains("too late")
            && !token.stopped()
            && reply
                .send(Output::File(Err(io::Error::other("late write error"))))
                .is_ok(),
    );
    driver::finish(&mut e, jobs.picture.receive().unwrap());
    assert!(!e.picture_busy);
}

// Request identity here is the channel held by Jobs. Keep a sender from
// the previous raster request, replace that request with a real one, then
// try to publish its late result while the current job is still outstanding.
pub(crate) fn stale_raster(e: &mut Editor, effects: Vec<Effect>) -> bool {
    let mut jobs = Jobs::default();
    let (tx, rx) = mpsc::channel();
    jobs.raster.start(move |_, old| tx.send(old).unwrap());
    let late = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (tx, rx) = mpsc::channel();
    jobs.raster.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    let result = match effects.as_slice() {
        [Effect::Raster(w @ crate::picture::Work::Rotate(_))] => {
            e.raster_plan(*w).unwrap().run(|| false)
        }
        _ => Err("ignored"),
    };
    apply(e, effects, &mut jobs);
    let stale_discarded = late.send(result).is_err() && e.picture_busy;
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let result = jobs.raster.receive().unwrap();
    let correct = result.is_ok();
    e.raster_done(result);
    stale_discarded && correct && !e.picture_busy
}
pub(crate) fn cancel_raster(e: &mut Editor, effects: Vec<Effect>) -> bool {
    let mut jobs = Jobs::default();
    apply(e, effects, &mut jobs);
    let stop = e.update(Key::Esc);
    let cancelled = stop == [Effect::CancelPicture];
    apply(e, stop, &mut jobs);
    cancelled && !e.picture_busy && !jobs.raster.running()
}

pub(crate) fn save_baked(e: &mut Editor) -> Option<image::Image> {
    let scratch = Scratch::new();
    let path = scratch.0.join("pres-after-bake.png");
    let fx = save_as(e, &path);
    if !out(&fx, &path) {
        return None;
    }
    let mut jobs = Jobs::default();
    let signal = wake(&mut jobs);
    started(e, fx, &mut jobs);
    finish(e, &mut jobs, signal);
    image::read(&fs::read(path).ok()?).ok()
}
