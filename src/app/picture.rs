//! Workers only prepare a neighbouring file. Escape drops the result queue,
//! including a completed temporary file that has not yet been published.
use crate::{
    document::Stamp,
    editor::{Editor, Effect},
    file::{self, Pending, SaveError},
    formats::image::{Encoding, Image},
    jobs::{Cancellation, Worker},
    picture::paint::Canvas,
};
use std::{
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};
type Target = (PathBuf, Option<Stamp>);
pub(super) struct Prepared {
    id: u64,
    state: u64,
    path: PathBuf,
    expected: Option<Stamp>,
    pending: Pending,
    stamp: Stamp,
    kind: &'static str,
}
// A failed file write needs acknowledgement, while clipboard feedback
// must not take the next key away from the picture editor.
pub(super) enum Output {
    File(io::Result<Prepared>),
    Clipboard(io::Result<bool>),
}

fn check(e: &Editor, path: &Path) -> io::Result<()> {
    if e.docs
        .iter()
        .any(|d| d.id != e.doc().id && d.path.as_deref() == Some(path))
    {
        return Err(io::Error::other("Already open in another tab"));
    }
    if e.doc().image_warning.is_some() && e.doc().path.as_deref() == Some(path) {
        return Err(io::Error::other(
            "Cannot replace the source with recovered pixels — choose another file",
        ));
    }
    if e.doc().reduced_source() && e.doc().path.as_deref() == Some(path) {
        return Err(io::Error::other(
            "Cannot replace the source from a reduced preview — choose another file",
        ));
    }
    if e.config.readonly && e.doc().path.as_deref() == Some(path) {
        return Err(io::Error::other("Read-only — choose a different file"));
    }
    Ok(())
}

pub(super) fn start(
    e: &mut Editor,
    target: Option<Target>,
    worker: &mut Worker<Output>,
) -> io::Result<()> {
    let target = if let Some((path, expected)) = target {
        let path = file::canonical(&super::expand(&path))?;
        check(e, &path)?;
        let actual = file::stamp(&path)?;
        if actual != expected {
            e.confirm_picture(path, actual, false);
            return Ok(());
        }
        Some((path, expected))
    } else {
        None
    };
    let doc = e.doc();
    let Some(img) = doc.image.clone() else {
        return Err(io::Error::other("No picture open"));
    };
    let id = doc.id;
    let (state, layers) = doc
        .picture
        .as_ref()
        .map_or_else(Default::default, |p| (p.state, p.layers.clone()));
    e.picture_busy = true;
    e.status = if target.is_some() {
        "Saving picture…   Esc cancels"
    } else {
        "Copying picture to clipboard…   Esc cancels"
    }
    .into();
    worker.start(move |stop, tx| {
        let mut rendered;
        let img = if layers.is_empty() {
            &*img
        } else {
            rendered = (*img).clone();
            let mut canvas = Canvas::new(&mut rendered);
            for s in layers {
                if stop.stopped() {
                    return;
                }
                canvas.shape(&s, None)
            }
            &rendered
        };
        let result = match target {
            Some(target) => Output::File(prepare(id, state, img, target, &stop)),
            None => {
                let mut bytes = vec![];
                let result = Encoding::Png
                    .write(img, &mut bytes, || stop.stopped())
                    // Unlike a neighbouring file, a clipboard write can't
                    // be discarded once handed to the OS helper.
                    .map(|_| stop.begin_commit() && crate::platform::copy_png(&bytes));
                Output::Clipboard(result)
            }
        };
        let _ = tx.send(result);
    });
    Ok(())
}
fn prepare(
    id: u64,
    state: u64,
    img: &Image,
    (path, expected): Target,
    stop: &Cancellation,
) -> io::Result<Prepared> {
    let enc = Encoding::for_name(&path).ok_or_else(|| io::Error::other("Choose .png or .jpg"))?;
    let (pending, file) = file::temporary(&path)?;
    let mut out = BufWriter::with_capacity(65536, &file);
    enc.write(img, &mut out, || stop.stopped())?;
    out.flush()?;
    drop(out);
    if expected.is_some() {
        file::copy_mode(&file, &fs::metadata(&path)?)?
    }
    file.sync_all()?;
    let m = file.metadata()?;
    let stamp = Stamp {
        len: m.len(),
        modified: m.modified()?,
    };
    Ok(Prepared {
        id,
        state,
        path,
        expected,
        pending,
        stamp,
        kind: enc.name(),
    })
}
pub(super) fn finish(e: &mut Editor, result: Output) -> Vec<Effect> {
    e.picture_busy = false;
    match result {
        Output::Clipboard(Ok(true)) => e.status = "Picture copied to the clipboard (PNG)".into(),
        Output::Clipboard(Ok(false)) => e.error(
            if cfg!(windows) {
                "Could not copy picture to the clipboard"
            } else {
                "Picture clipboard unavailable — check wl-copy (Wayland) or xclip (X11)"
            }
            .into(),
        ),
        Output::Clipboard(Err(err)) => e.error(format!("Could not copy picture: {err}")),
        Output::File(Err(err)) => {
            e.report_error("Save failed", format!("Could not save picture: {err}"))
        }
        Output::File(Ok(p)) => {
            if e.doc().id != p.id || e.doc().picture.as_ref().is_some_and(|s| s.state != p.state) {
                e.error("Picture changed — save again".into());
                return vec![];
            }
            if let Err(err) = check(e, &p.path) {
                e.error(err.to_string());
                return vec![];
            }
            match file::publish(p.pending, &p.path, p.expected) {
                Ok(()) => return e.picture_saved(p.path, p.stamp, p.kind),
                Err(SaveError::Conflict(actual)) => e.confirm_picture(p.path, actual, false),
                Err(SaveError::Io(err)) => {
                    e.report_error("Save failed", format!("Could not save picture: {err}"))
                }
            }
        }
    }
    vec![]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        dialog::Kind,
        formats::image::Mode,
        picture::{Point, Shape, Style, Tool},
    };

    #[test]
    fn clipboard_errors_leave_escape_to_the_editor() {
        let mut e = Editor::new(24, 80, Config::default());
        for result in [Ok(false), Err(io::Error::other("encoding failed"))] {
            e.picture_busy = true;
            assert!(finish(&mut e, Output::Clipboard(result)).is_empty());
            assert!(!e.status.is_empty() && e.dialog.is_none() && !e.picture_busy);
        }
    }

    #[test]
    fn missing_png_checksums_are_visible_and_force_a_different_destination() {
        use crate::input::Key;
        let temp = crate::original::Scratch::new();
        let data = include_bytes!("../../tests/fixtures/images/rgb.png");
        let path = temp.file("image.png", data).canonicalize().unwrap();
        assert!(crate::formats::image::read(data).is_err());
        let doc = file::open_checked(&path, false, true, None).unwrap();
        assert!(doc.image_warning.is_some());
        let mut e = Editor::new(24, 80, Config::default());
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;16;8t");
        e.loaded(doc);
        assert!(e.status.contains("Unverified PNG"));
        assert!(check(&e, &path).is_err());
        assert!(check(&e, &path.with_file_name("another.png")).is_ok());
        e.update(Key::Char('e'));
        assert!(e.editing_picture(), "{}", e.status);
        e.update(Key::Ctrl('s'));
        let dlg = e.dialog.as_ref().unwrap();
        assert_eq!(dlg.kind, Kind::PictureSaveAs);
        assert!(dlg.message.contains("preserve"));
        assert_eq!(fs::read(path).unwrap(), data);
    }

    #[test]
    fn publication_rechecks_stamps_tabs_version_and_permissions() {
        let temp = std::env::temp_dir().join(format!("cmedit-rs-picture-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let path = temp.join("out.png");
        let mut e = Editor::new(24, 80, Config::default());
        let img = Image {
            width: 12,
            height: 13,
            mode: Mode::Auto,
            kind: "PNG",
            x: 0,
            y: 0,
            zoom: 0,
            pixels: vec![[18, 57, 214, 150]; 156],
        };
        let doc = e.doc_mut();
        doc.image = Some(img.clone().into());
        doc.readonly = true;
        doc.picture = Some(Default::default());
        let id = doc.id;
        let stage = |expected| {
            Output::File(prepare(
                id,
                0,
                &img,
                (path.clone(), expected),
                &Cancellation::default(),
            ))
        };
        // The encoder finishing does not imply permission to publish.
        let result = stage(None);
        assert!(!path.exists());
        fs::write(&path, b"new file").unwrap();
        finish(&mut e, result);
        assert!(matches!(
            e.dialog.take().unwrap().kind,
            Kind::PictureReplace(..)
        ));
        assert_eq!(fs::read(&path).unwrap(), b"new file");
        let old = file::stamp(&path).unwrap();
        let result = stage(old);
        fs::write(&path, b"third-party edits").unwrap();
        finish(&mut e, result);
        assert!(matches!(
            e.dialog.take().unwrap().kind,
            Kind::PictureReplace(..)
        ));
        let expected = file::stamp(&path).unwrap();
        let result = stage(expected);
        e.docs.push(crate::document::Document::default());
        e.docs[1].id = 99;
        e.docs[1].path = Some(path.clone());
        finish(&mut e, result);
        assert!(e.status.contains("another tab"));
        assert_eq!(fs::read(&path).unwrap(), b"third-party edits");
        e.docs.pop();
        e.config.readonly = true;
        e.doc_mut().path = Some(path.clone());
        assert!(check(&e, &path).is_err());
        e.config.readonly = false;
        let result = stage(expected);
        let d = e.doc_mut();
        d.picture.as_mut().unwrap().place(Shape::new(
            Tool::Pen,
            Style::default(),
            Point::new(4., 4.),
        ));
        finish(&mut e, result);
        assert!(e.status.contains("changed"));
        assert!(e.doc().modified());
        assert_eq!(fs::read(&path).unwrap(), b"third-party edits");
        assert_eq!(fs::read_dir(&temp).unwrap().count(), 1);
        let doc = e.doc_mut();
        doc.picture
            .as_mut()
            .unwrap()
            .undo(std::sync::Arc::make_mut(doc.image.as_mut().unwrap()), false);
        finish(&mut e, stage(expected));
        assert_eq!(e.doc().stamp, file::stamp(&path).unwrap());
        assert_eq!(
            crate::formats::image::read(&fs::read(&path).unwrap())
                .unwrap()
                .pixels,
            img.pixels
        );
        assert!(e.doc().readonly);
        assert!(!e.doc().modified());
        fs::remove_dir_all(temp).unwrap();
    }
}
