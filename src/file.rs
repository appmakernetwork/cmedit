//! UTF-8 file IO, with explicit disk-change checks and atomic replacement.
mod png;
mod stream;
use crate::{
    buffer::Buffer,
    document::{Document, Eol, Format, Stamp},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
};
pub(crate) use stream::journal_body;

pub const MAX_OPEN: u64 = 100 * 1024 * 1024;
const BOM: &[u8] = b"\xef\xbb\xbf";

pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let name = path
                .file_name()
                .ok_or_else(|| io::Error::other("Missing file name"))?;
            Ok(parent.canonicalize()?.join(name))
        }
        Err(e) => Err(e),
    }
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match path.metadata() {
        Ok(m) if m.is_file() => Ok(Some(m)),
        Ok(m) if m.is_dir() => Err(io::Error::other("Expected a regular file, got a directory")),
        Ok(_) => Err(io::Error::other("Expected a regular file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn stamp_of(m: &fs::Metadata) -> io::Result<Stamp> {
    Ok(Stamp {
        modified: m.modified()?,
        len: m.len(),
    })
}

pub fn stamp(path: &Path) -> io::Result<Option<Stamp>> {
    metadata(path)?.as_ref().map(stamp_of).transpose()
}

pub fn decode(bytes: &[u8]) -> io::Result<Document> {
    if bytes.iter().take(8192).any(|&b| b == 0) {
        return Err(io::Error::other("Binary file, unable to edit as text"));
    }
    let bom = bytes.starts_with(BOM);
    let text = std::str::from_utf8(bytes.strip_prefix(BOM).unwrap_or(bytes))
        .map_err(|_| io::Error::other("Invalid UTF-8, refusing a lossy edit"))?;
    let eol = Eol::detect(text);
    let (buffer, final_newline) = Buffer::from_file(text);
    Ok(Document::new(
        buffer,
        Format {
            eol,
            bom,
            final_newline,
        },
    ))
}

pub fn open(path: &Path, readonly: bool) -> io::Result<Document> {
    open_text(path, readonly, None)
}
pub(crate) struct Checked<'a, R>(pub R, pub Option<&'a crate::jobs::Cancellation>);
impl<R: io::Seek> io::Seek for Checked<'_, R> {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        if self.1.is_some_and(crate::jobs::Cancellation::stopped) {
            return Err(io::Error::other("Opening cancelled"));
        }
        self.0.seek(pos)
    }
}
impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        if self.1.is_some_and(crate::jobs::Cancellation::stopped) {
            return Err(io::Error::other("Opening cancelled"));
        }
        self.0.read(data)
    }
}
fn input_buffer(size: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| io::Error::other("Not enough memory to read the file"))?;
    Ok(bytes)
}

fn open_text(
    path: &Path,
    readonly: bool,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<Document> {
    let path = canonical(path)?;
    let mut doc = if let Some(m) = metadata(&path)? {
        if m.len() > MAX_OPEN {
            return Err(io::Error::other("File exceeds 100 MiB editing limit"));
        }
        let file = Checked(File::open(&path)?, stop);
        let mut doc = if crate::formats::svg::is_path(&path)
            && m.len() <= crate::formats::svg::LIMIT as u64
        {
            use crate::formats::svg;
            let mut bytes = input_buffer(m.len() as usize)?;
            file.take(svg::LIMIT as u64 + 1).read_to_end(&mut bytes)?;
            let encoded = svg::encoded(&bytes);
            let source = svg::decode_checked(&bytes, &|| {
                stop.is_some_and(crate::jobs::Cancellation::stopped)
            })
            .map_err(io::Error::other)?;
            let mut d = decode(source.as_bytes())?;
            if svg::sniff(&source) {
                d.vector = Some(crate::vector::view::View::svg(encoded))
            }
            d.readonly = encoded;
            d
        } else if m.len() < 128 * 1024 {
            let mut bytes = input_buffer(m.len() as usize)?;
            file.take(MAX_OPEN + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_OPEN {
                return Err(io::Error::other("File grew past editing limit"));
            }
            decode(&bytes)?
        } else {
            stream::read(file.0, m.len(), stop)?
        };
        doc.readonly |= m.permissions().readonly();
        doc.stamp = Some(stamp_of(&m)?);
        if stamp(&path)? != doc.stamp {
            return Err(io::Error::other("File changed while opening"));
        }
        doc
    } else {
        Document::default()
    };
    doc.readonly |= readonly;
    doc.path = Some(path);
    Ok(doc)
}

pub fn encode(d: &Document, mut w: impl Write) -> io::Result<()> {
    let d = d.source_document();
    let buffer = d
        .source_buffer()
        .ok_or_else(|| io::Error::other("This view has no text source"))?;
    if d.format.bom {
        w.write_all(BOM)?
    }
    let sep = d.format.eol.as_str().as_bytes();
    for chunk in buffer.chunks() {
        if d.format.eol == Eol::Lf {
            w.write_all(chunk.as_bytes())?;
            continue;
        }
        for line in chunk.split_inclusive('\n') {
            if let Some(s) = line.strip_suffix('\n') {
                w.write_all(s.as_bytes())?;
                w.write_all(sep)?;
            } else {
                w.write_all(line.as_bytes())?;
            }
        }
    }
    if d.format.final_newline {
        w.write_all(sep)?
    }
    w.flush()
}

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    Conflict(Option<Stamp>),
}
impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub(crate) struct Pending(pub PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

pub(crate) fn temporary(path: &Path) -> io::Result<(Pending, File)> {
    temporary_named(path, "cmedit")
}
/// Copies and received files have their own visible-on-disk staging
/// convention, distinct from saves, sessions and configuration writes.
pub(crate) fn part(path: &Path) -> io::Result<(Pending, File)> {
    create_temp((0..100).map(|i| working_name(path, "part", i)))
}
pub(crate) fn working_name(path: &Path, kind: &str, index: usize) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".cmedit-{kind}"));
    if index > 0 {
        name.push(index.to_string());
    }
    if name.len() > 255 {
        name = format!(".cmedit-{kind}-{index}").into();
    }
    path.with_file_name(name)
}
pub fn is_working_name(path: &Path) -> bool {
    path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
        let core = s
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end_matches('-');
        s.starts_with('.') && (core.ends_with(".cmedit-part") || core.ends_with(".cmedit-old"))
    })
}
fn temporary_named(path: &Path, prefix: &str) -> io::Result<(Pending, File)> {
    // Distinct names across workers also prevent the Drop after a successful
    // rename from unlinking a simultaneous writer's new temporary file.
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    create_temp((0..100).map(|_| {
        let i = NEXT.fetch_add(1, Ordering::Relaxed);
        path.with_file_name(format!(".{prefix}-{}-{i}.tmp", std::process::id()))
    }))
}
fn create_temp(names: impl Iterator<Item = PathBuf>) -> io::Result<(Pending, File)> {
    for temp in names {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp) {
            Ok(file) => return Ok((Pending(temp), file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("Cannot create a unique temporary file"))
}

pub(crate) fn copy_mode(file: &File, source: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(
            source.permissions().mode() & 0o777,
        ))
    }
    #[cfg(not(unix))]
    file.set_permissions(source.permissions())
}
/// Write in the destination directory. Recheck the disk stamp after flushing
/// so a concurrent save does not silently overwrite a changed document.
pub fn save(d: &Document, path: &Path, expected: Option<Stamp>) -> Result<Stamp, SaveError> {
    let m = metadata(path)?;
    let actual = m.as_ref().map(stamp_of).transpose()?;
    if actual != expected {
        return Err(SaveError::Conflict(actual));
    }
    if m.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(io::Error::other("File is read-only — use Save As to write a copy").into());
    }
    let (pending, file) = temporary(path)?;
    encode(d, BufWriter::with_capacity(64 * 1024, &file))?;
    if let Some(m) = m {
        copy_mode(&file, &m)?
    }
    file.sync_all()?;
    let result = stamp_of(&file.metadata()?)?;
    drop(file);
    publish(pending, path, expected)?;
    Ok(result)
}
/// The final check and publication are shared by text and picture workers.
pub(crate) fn publish(
    pending: Pending,
    path: &Path,
    expected: Option<Stamp>,
) -> Result<(), SaveError> {
    let m = metadata(path)?;
    let actual = m.as_ref().map(stamp_of).transpose()?;
    if actual != expected {
        return Err(SaveError::Conflict(actual));
    }
    if m.is_some_and(|m| m.permissions().readonly()) {
        return Err(io::Error::other("File is read-only").into());
    }
    if expected.is_none() {
        // Do not clobber a new file created between the stamp check and commit.
        fs::hard_link(&pending.0, path)?;
    } else {
        fs::rename(&pending.0, path)?;
    }
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        File::open(parent)?.sync_all()?;
    }
    Ok(())
}

/// Rich formats must be classified by signature before the generic binary
/// refusal or large-file path. ZIP central directory reads are size-independent.
pub fn open_view(path: &Path, readonly: bool, paged: bool) -> io::Result<Document> {
    open_checked(path, readonly, paged, None)
}
pub(crate) fn open_checked(
    path: &Path,
    readonly: bool,
    paged: bool,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<Document> {
    open_for(path, OpenFor::Editor { readonly, paged }, stop)
}

enum OpenFor {
    Editor { readonly: bool, paged: bool },
    Conversion,
}

pub struct Conversion {
    pub text: Buffer,
    pub final_newline: bool,
    pub description: Option<String>,
}

/// Reuse editor detection, but avoid constructing a screen index for the
/// first worksheet when only an exported stream is requested.
fn prepare_conversion(path: &Path, sheet: usize) -> io::Result<(Document, Option<String>)> {
    let mut d = open_for(path, OpenFor::Conversion, None)?;
    if d.stamp.is_none() {
        return Err(io::Error::other("no such file"));
    }
    if d.image.is_some() {
        return Err(io::Error::other("images have no text to export"));
    }
    let description = if let Some(reader) = &mut d.reader {
        let mut info = if reader.sheet() {
            reader.current = sheet.saturating_sub(1).min(reader.parts.len() - 1);
            // Export As uses the editor's final LF. A command-line CSV
            // consists of the records themselves, separated by LF.
            d.format.final_newline = false;
            let more = if reader.parts.len() > 1 {
                " · --sheet N selects another sheet"
            } else {
                ""
            };
            format!(
                "{} sheet {} of {} as CSV{more}",
                reader.kind.name(),
                reader.current + 1,
                reader.parts.len()
            )
        } else {
            if reader.export_terminated() {
                d.format.final_newline = false;
            } else if let Some(layout) = &reader.parts[reader.current].formatted {
                // The source's final newline describes the markup only.
                // A plain-text conversion ends each emitted paragraph in LF.
                d.format.final_newline = layout.count != 0;
            }
            match reader.kind {
                crate::formats::Kind::Rtf => "RTF document".to_string(),
                crate::formats::Kind::Zip => "ZIP archive listing".to_string(),
                kind => format!("{} text", kind.name()),
            }
        };
        if let Some(note) = reader.load_note() {
            info.push_str(" · ");
            info.push_str(&note);
        }
        Some(info)
    } else {
        None
    };
    Ok((d, description))
}

pub fn convert(path: &Path, sheet: usize) -> io::Result<Conversion> {
    let (d, description) = prepare_conversion(path, sheet)?;
    Ok(Conversion {
        text: d.reader.map_or(d.buffer, |reader| reader.export()),
        final_newline: d.format.final_newline,
        description,
    })
}

/// Write the same conversion without constructing another indexed copy of
/// a formatted document solely to send it to stdout. Validate before writing.
pub fn convert_to(path: &Path, sheet: usize, out: &mut impl Write) -> io::Result<Option<String>> {
    let (d, description) = prepare_conversion(path, sheet)?;
    let emit = |s: &str| out.write_all(s.as_bytes());
    if let Some(reader) = &d.reader {
        reader.visit_export(emit)?;
    } else {
        d.buffer.chunks().try_for_each(emit)?;
    }
    if d.format.final_newline {
        out.write_all(b"\n")?;
    }
    Ok(description)
}

fn open_for(
    path: &Path,
    purpose: OpenFor,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<Document> {
    use std::io::Seek;
    let (readonly, paged) = match purpose {
        OpenFor::Editor { readonly, paged } => (readonly, paged),
        OpenFor::Conversion => (true, false),
    };
    let path = canonical(path)?;
    let Some(m) = metadata(&path)? else {
        return open(&path, readonly);
    };
    let mut input = File::open(&path)?;
    let mut head = [0; crate::formats::image::packed::PROBE_BYTES];
    let n = input.read(&mut head)?;
    // Preserve the document sniffers' existing 1 KiB view. Only the
    // packed image reader may need the rest of an indexed BMP palette.
    let signature = &head[..n.min(1024)];
    input.rewind()?;
    if crate::formats::image::recognized(signature) {
        use crate::formats::image;
        let limit = image::input_limit(signature) as u64;
        if m.len() > limit {
            return Err(io::Error::other("Image exceeds encoded size limit"));
        }
        let cancelled = || stop.is_some_and(crate::jobs::Cancellation::stopped);
        let stream_png = png::streamable(signature, m.len());
        let streamed = if m.len() >= 1024 * 1024
            && let Some(rows) = image::packed::Layout::probe(&head[..n], m.len() as usize)
        {
            input.seek(io::SeekFrom::Start(rows.offset as u64))?;
            let decoded = rows.stream(
                |buf| input.read_exact(buf).map_err(|_| "Truncated image data"),
                &cancelled,
            );
            Some(decoded.map(|image| image::Viewed {
                image,
                warning: None,
            }))
        } else if stream_png {
            png::try_stream(Checked(&mut input, stop).take(limit), &cancelled)
        } else {
            None
        };
        let picture = |path, frames, warning| -> io::Result<_> {
            let mut d = Document::default();
            d.load_frames(frames);
            d.image_warning = warning;
            d.readonly = true;
            d.path = Some(path);
            d.stamp = Some(stamp_of(&m)?);
            Ok(d)
        };
        if let Some(raster) = streamed {
            let raster = raster.map_err(io::Error::other)?;
            return picture(path, vec![(raster.image, 0)], raster.warning);
        }
        if image::gif_signature(signature) {
            let source = io::BufReader::with_capacity(64 * 1024, Checked(input, stop));
            let frames =
                image::stream_gif(source, usize::MAX, &cancelled).map_err(io::Error::other)?;
            return picture(path, frames, None);
        }
        // A streaming probe may already have consumed the header.
        if stream_png {
            input.rewind()?;
        }
        let mut bytes = input_buffer(m.len() as usize)?;
        Checked(&mut input, stop)
            .take(limit + 1)
            .read_to_end(&mut bytes)?;
        let large = image::jpeg_dimensions(&bytes)
            .map(|full| (full, crate::document::photo::opening(full)))
            .filter(|&(_, den)| den > 1);
        let mut warning = None;
        let loaded = if signature.starts_with(image::png::MAGIC)
            || signature.starts_with(&[255, 216, 255])
        {
            let result = if let Some((_, den)) = large {
                image::jpeg_view(&bytes, den, &cancelled)
            } else {
                image::read_for_view(&bytes, &cancelled)
            };
            result.map(|v| {
                warning = v.warning;
                vec![(v.image, 0)]
            })
        } else {
            image::read_frames_with(&bytes, &cancelled)
        };
        match loaded {
            Ok(frames) => {
                let mut d = picture(path, frames, warning)?;
                if let Some((full, den)) = large {
                    d.track_photo(full, den).map_err(io::Error::other)?;
                    if warning.is_some()
                        && let Some(p) = &mut d.photo
                    {
                        p.failed = true;
                    }
                }
                return Ok(d);
            }
            Err(_)
                if signature.starts_with(b"P")
                    && !bytes.contains(&0)
                    && std::str::from_utf8(&bytes).is_ok() =>
            {
                input.rewind()?;
            }
            Err(err) => return Err(io::Error::other(err)),
        }
    }
    let usage = match purpose {
        OpenFor::Editor { .. } => crate::formats::office::Usage::Editor,
        OpenFor::Conversion => crate::formats::office::Usage::SingleView,
    };
    let reader = container_reader(input, signature, m.len(), &path, usage, stop)?;
    if let Some(reader) = reader {
        let mut d = match purpose {
            OpenFor::Editor { .. } => Document::reader(reader),
            OpenFor::Conversion => {
                let mut d = Document::default();
                d.reader = Some(reader);
                d
            }
        };
        d.path = Some(path);
        d.stamp = Some(stamp_of(&m)?);
        return Ok(d);
    }
    if paged && m.len() > MAX_OPEN {
        return crate::pager::Pager::open_checked(&path, stop);
    }
    let mut d = match open_text(&path, readonly, stop) {
        Err(err) if err.kind() == io::ErrorKind::OutOfMemory && paged => {
            return crate::pager::Pager::open_checked(&path, stop);
        }
        Err(err) if err.kind() == io::ErrorKind::OutOfMemory => {
            return Err(io::Error::other("Not enough memory to edit this file"));
        }
        other => other?,
    };
    if d.is_rtf() && crate::formats::rtf::looks_like(signature) {
        let _ = d.show_rtf();
    }
    Ok(d)
}

fn container_reader(
    input: File,
    signature: &[u8],
    size: u64,
    path: &Path,
    usage: crate::formats::office::Usage,
    stop: Option<&crate::jobs::Cancellation>,
) -> io::Result<Option<crate::formats::Reader>> {
    Ok(if crate::formats::zip::magic(signature) {
        Some(
            crate::formats::office::read(Checked(input, stop), path, usage, &|| {
                stop.is_some_and(crate::jobs::Cancellation::stopped)
            })
            .map_err(io::Error::other)?,
        )
    } else if crate::formats::pdf::sniff(signature) {
        if size > crate::formats::pdf::MAX_FILE as u64 {
            return Err(io::Error::other("PDF exceeds 128 MiB"));
        }
        let mut bytes = input_buffer(size as usize)?;
        Checked(input, stop)
            .take(crate::formats::pdf::MAX_FILE as u64 + 1)
            .read_to_end(&mut bytes)?;
        Some(
            crate::formats::pdf::read_owned(bytes, &|| {
                stop.is_some_and(crate::jobs::Cancellation::stopped)
            })
            .map_err(io::Error::other)?,
        )
    } else {
        None
    })
}

/// The workspace walker needs only the readable sections. Use exactly the
/// file opener's container parser, without loading a first-sheet table,
/// restoring a bookmark or treating a damaged archive listing as text.
pub(crate) fn search_reader(
    path: &Path,
    limit: u64,
    stop: &crate::jobs::Cancellation,
) -> Option<(crate::formats::Reader, Stamp)> {
    use std::io::Seek;
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > limit || stop.stopped() {
        return None;
    }
    let stamp = stamp_of(&metadata).ok()?;
    let mut input = File::open(path).ok()?;
    let mut head = [0; 1024];
    let n = input.read(&mut head).ok()?;
    let signature = &head[..n];
    input.rewind().ok()?;
    let reader = if crate::formats::rtf::looks_like(signature) {
        let mut d = open_text(path, true, Some(stop)).ok()?;
        if !d.is_rtf() || d.stamp != Some(stamp) || stop.stopped() {
            return None;
        }
        d.show_rtf().ok()?;
        d.reader?
    } else {
        container_reader(
            input,
            signature,
            stamp.len,
            path,
            crate::formats::office::Usage::Search,
            Some(stop),
        )
        .ok()??
    };
    (reader.kind != crate::formats::Kind::Zip && !stop.stopped()).then_some((reader, stamp))
}

/// A process substitution is not a file that can be reopened. Never save a
/// descriptor path in the document, recents, session or refinement state.
pub(crate) fn read_pipe(path: &Path, stop: &crate::jobs::Cancellation) -> io::Result<Document> {
    use crate::{document::photo, formats::image};
    let mut file = crate::platform::open_inherited_pipe(path)?;
    let mut bytes = Vec::new();
    let mut scratch = [0; 16 * 1024];
    loop {
        if stop.stopped() {
            return Err(io::Error::other("Opening cancelled"));
        }
        match file.read(&mut scratch) {
            Ok(0) => break,
            Ok(n) if bytes.len() + n <= image::MAX_FILE => bytes.extend_from_slice(&scratch[..n]),
            Ok(_) => return Err(io::Error::other("Stream exceeds 64 MiB")),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::park_timeout(std::time::Duration::from_millis(3));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    let mut doc = if image::recognized(&bytes) {
        let mut doc = Document::default();
        let frames =
            image::read_frames_with(&bytes, &|| stop.stopped()).map_err(io::Error::other)?;
        doc.load_frames(frames);
        if let Some(full) = image::jpeg_dimensions(&bytes)
            && photo::opening(full) > 1
        {
            doc.track_photo(full, image::jpeg_fit_scale(full))
                .map_err(io::Error::other)?;
        }
        doc
    } else {
        decode(&bytes)?
    };
    doc.label = Some("Stream".into());
    doc.readonly = true;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unavailable_input_buffer_fails_the_open() {
        assert!(input_buffer(usize::MAX).is_err());
        let bytes = input_buffer(4096).unwrap();
        assert!(bytes.is_empty() && bytes.capacity() >= 4096);
    }
    #[test]
    fn command_output_matches_conversion_and_validates_before_writing() {
        use crate::formats::zip::original_archive::package;
        let tmp = crate::original::Scratch::new();
        let doc = format!(
            "<w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body>",
            "ab猫".repeat(16000)
        );
        for p in [
            tmp.file("text.csv", "\u{feff}a,b\r\n☀,x\r\n\r\n"),
            tmp.file("text.rtf", r"{\rtf1 one\line two\par three\page four}"),
            tmp.file("text.docx", package(&[("word/document.xml", &doc)])),
        ] {
            let converted = convert(&p, 1).unwrap();
            let mut expected = converted.text.text().into_owned();
            if converted.final_newline {
                expected.push('\n');
            }
            let mut out = Vec::new();
            assert_eq!(convert_to(&p, 1, &mut out).unwrap(), converted.description);
            assert_eq!(out, expected.as_bytes());
            assert!(convert_to(&p, 1, &mut &mut [0; 1][..]).is_err());
        }
        let mut broken = vec![b'a'; 200000];
        broken.push(0xff);
        let mut out = Vec::new();
        assert!(convert_to(&tmp.file("partial.txt", broken), 1, &mut out).is_err());
        assert!(out.is_empty());
    }

    #[test]
    fn exact_save_form() {
        for bytes in [
            b"".as_slice(),
            b"\n",
            b"\r",
            b"a\r\nb\r\n",
            b"\xef\xbb\xbfabc\n\n",
            "def😅é\rghi".as_bytes(),
        ] {
            let d = decode(bytes).unwrap();
            let mut out = Vec::new();
            encode(&d, &mut out).unwrap();
            assert_eq!(out, bytes);
        }
        assert!(decode(b"ab\0cd").is_err());
        assert!(decode(b"\xff").is_err());
    }
    #[test]
    fn changed_file_requires_explicit_override() {
        let path = std::env::temp_dir().join(format!("cmedit-test-{}-save", std::process::id()));
        fs::create_dir(&path).unwrap();
        let file = path.join("test");
        let d = decode(b"original").unwrap();
        let s = save(&d, &file, None).unwrap();
        assert!(matches!(
            save(&d, &file, None),
            Err(SaveError::Conflict(Some(_)))
        ));
        fs::write(&file, "external change").unwrap();
        assert!(matches!(
            save(&d, &file, Some(s)),
            Err(SaveError::Conflict(Some(_)))
        ));
        assert_eq!(fs::read(&file).unwrap(), b"external change");
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        save(&d, &file, stamp(&file).unwrap()).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"original");
        fs::remove_dir_all(path).unwrap();
    }
}

#[cfg(test)]
#[path = "../tests/original/stream_png.rs"]
pub(crate) mod original_stream_png;
