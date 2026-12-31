//! Font discovery is lazy, runs only on document workers and uses a fixed
//! set of font directories. A family name from a document never becomes
//! a path. Limit the number of filesystem entries and cached font bytes.
use crate::vector::font::{self, Face};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};

fn roots() -> Vec<PathBuf> {
    roots_for(cfg!(windows), |k| std::env::var_os(k))
}
fn roots_for(windows: bool, env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let mut roots = vec![];
    if windows {
        let system = env("WINDIR")
            .or_else(|| env("SystemRoot"))
            .map(PathBuf::from)
            .unwrap_or_else(|| "C:/Windows".into());
        roots.push(system.join("Fonts"));
        if let Some(local) = env("LOCALAPPDATA").map(PathBuf::from).or_else(|| {
            env("USERPROFILE")
                .or_else(|| env("HOME"))
                .map(|p| PathBuf::from(p).join("AppData/Local"))
        }) {
            roots.push(local.join("Microsoft/Windows/Fonts"))
        }
    } else {
        for path in [
            "/usr/share/fonts",
            "/usr/local/share/fonts",
            "/System/Library/Fonts",
            "/Library/Fonts",
        ] {
            roots.push(path.into())
        }
        if let Some(home) = env("HOME") {
            let home = PathBuf::from(home);
            for path in [".local/share/fonts", ".fonts", "Library/Fonts"] {
                roots.push(home.join(path))
            }
        }
    }
    roots
}
use font::family::normalize as norm;
type Index = BTreeMap<String, Vec<PathBuf>>;
pub(crate) fn warm_catalog() {
    let _ = files();
}
fn files() -> &'static Index {
    static LIST: OnceLock<Index> = OnceLock::new();
    catalog(&LIST, roots)
}

fn catalog(list: &OnceLock<Index>, roots: impl FnOnce() -> Vec<PathBuf>) -> &Index {
    list.get_or_init(|| scan(roots()))
}

fn scan(roots: Vec<PathBuf>) -> Index {
    let mut fonts = BTreeMap::<String, Vec<PathBuf>>::new();
    let mut dirs: Vec<_> = roots.into_iter().map(|r| (r, 0)).collect();
    let mut budget = 32768;
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(list) = std::fs::read_dir(dir) else {
            continue;
        };
        for ent in list.flatten() {
            if budget == 0 {
                return fonts;
            }
            budget -= 1;
            let Ok(kind) = ent.file_type() else { continue };
            let path = ent.path();
            if kind.is_dir() && depth < 12 {
                dirs.push((path, depth + 1));
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            insert(&mut fonts, path);
        }
    }
    sort(&mut fonts);
    fonts
}

fn insert(fonts: &mut Index, path: PathBuf) {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc" | "pfb" | "t1") {
        return;
    }
    let name = norm(&path.file_stem().unwrap_or_default().to_string_lossy());
    if !name.is_empty() {
        fonts.entry(name).or_default().push(path)
    }
}

fn sort(fonts: &mut Index) {
    for group in fonts.values_mut() {
        group.sort_by_key(|p| match p.extension().and_then(|e| e.to_str()) {
            Some("ttf") => 0,
            Some("otf") => 1,
            _ => 2,
        });
    }
}

#[derive(Default)]
struct Cache {
    bytes: usize,
    entries: VecDeque<(PathBuf, Entry)>,
}

enum Entry {
    Kept(Option<Arc<Face>>),
    // Aliases of a large collection can share it while in use. Closing
    // the last document immediately releases the font data.
    Large(Weak<Face>),
}

impl Cache {
    // An invalid font is a cached miss. An expired weak entry needs a
    // new load. Keep filesystem work outside the lock.
    fn find(&mut self, path: &Path) -> Option<Option<Arc<Face>>> {
        let i = self.entries.iter().position(|(p, _)| p == path)?;
        let entry = self.entries.remove(i)?;
        let face = match &entry.1 {
            Entry::Kept(face) => face.clone(),
            Entry::Large(face) => Some(face.upgrade()?),
        };
        self.entries.push_front(entry);
        Some(face)
    }

    fn insert(&mut self, path: &Path, face: &Option<Arc<Face>>) {
        let (entry, cost) = match face {
            Some(f) if f.bytes() > 16 * 1024 * 1024 => (Entry::Large(Arc::downgrade(f)), 0),
            _ => (
                Entry::Kept(face.clone()),
                face.as_ref().map_or(0, |f| f.bytes()),
            ),
        };
        while self.entries.len() >= 48 || self.bytes + cost > 24 * 1024 * 1024 {
            let Some((_, old)) = self.entries.pop_back() else {
                break;
            };
            if let Entry::Kept(Some(f)) = old {
                self.bytes -= f.bytes();
            }
        }
        self.bytes += cost;
        self.entries.push_front((path.to_owned(), entry));
    }
}

fn open(path: &Path) -> Option<(std::fs::File, usize)> {
    let file = super::open_regular(path).ok()?;
    let len = file.metadata().ok()?.len();
    (len <= font::MAX_BYTES as u64).then_some((file, len as usize))
}

fn read_file(mut file: std::fs::File, len: usize) -> io::Result<Option<Arc<Face>>> {
    // Allocate once, including for a multi-megabyte TTC. Never cache
    // a temporary allocation failure as a permanently invalid face.
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(len)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    bytes.resize(len, 0);
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Face::from_file_bytes(bytes).map(Arc::new))
}

#[cfg(test)]
fn read(path: &Path) -> Option<Arc<Face>> {
    let (file, len) = open(path)?;
    read_file(file, len).ok().flatten()
}

struct Labels<'a> {
    local: &'a RefCell<BTreeMap<PathBuf, Weak<Face>>>,
    letters: &'a font::Letters<'a>,
    stop: &'a dyn Fn() -> bool,
}

fn cached(path: &Path, labels: Option<&Labels<'_>>) -> Option<Arc<Face>> {
    if let Some(doc) = labels {
        if (doc.stop)() {
            return None;
        }
        if let Some(face) = doc.local.borrow().get(path).and_then(Weak::upgrade) {
            return Some(face);
        }
    }
    static FACES: OnceLock<Mutex<Cache>> = OnceLock::new();
    let lock = FACES.get_or_init(Default::default);
    if let Some(face) = lock.lock().ok()?.find(path) {
        return face;
    }
    let (mut file, len) = open(path)?;
    if let Some(doc) = labels {
        if len >= 8 * 1024 * 1024
            && let Some(chars) = (doc.letters)()
        {
            let read = |offset: usize, buf: &mut [u8]| {
                if (doc.stop)() || offset.checked_add(buf.len())? > len {
                    return None;
                }
                file.seek(SeekFrom::Start(offset as u64)).ok()?;
                file.read_exact(buf).ok()
            };
            if let Some(face) = Face::for_text(len, &chars, read) {
                let face = Arc::new(face);
                // A partial face can satisfy aliases in this document
                // only. Never install one in the shared font cache.
                doc.local
                    .borrow_mut()
                    .insert(path.to_owned(), Arc::downgrade(&face));
                return Some(face);
            }
            file.rewind().ok()?;
        }
        if (doc.stop)() {
            return None;
        }
    }
    let face = read_file(file, len).ok()?;
    let mut c = lock.lock().ok()?;
    if let Some(existing) = c.find(path) {
        return existing;
    }
    c.insert(path, &face);
    face
}
fn match_family(family: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
    match_in(files(), family, bold, italic, |path| cached(path, None))
}

fn match_in<T>(
    files: &Index,
    family: &str,
    bold: bool,
    italic: bool,
    mut read: impl FnMut(&Path) -> Option<T>,
) -> Option<T> {
    let suffixes: &[&str] = match (bold, italic) {
        (true, true) => &["bolditalic", "boldoblique", "boldital", "bdit", "bi", "z"],
        (true, false) => &["bold", "semibold", "bd", "b"],
        (false, true) => &["italic", "oblique", "ital", "it", "i"],
        _ => &["", "regular", "roman", "book", "normal", "mt", "r"],
    };
    let mut key = String::with_capacity(family.len() + 12);
    key.push_str(family);
    for suffix in suffixes {
        key.truncate(family.len());
        key.push_str(suffix);
        if let Some(paths) = files.get(&key) {
            for file in paths.iter().take(4) {
                if let Some(face) = read(file) {
                    return Some(face);
                }
            }
        }
    }
    None
}
fn family_name(s: &str) -> String {
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"');
    let s = s
        .split_once('+')
        .filter(|(prefix, _)| prefix.len() == 6)
        .map_or(s, |p| p.1);
    norm(s)
}
fn family_stem<'a>(raw: &'a str, weight: &mut bool, slant: &mut bool) -> &'a str {
    let mut f = raw;
    for end in ["mt", "italic", "oblique", "bold", "regular", "ps"] {
        if let Some(base) = f.strip_suffix(end) {
            *weight |= end == "bold";
            *slant |= matches!(end, "italic" | "oblique");
            f = base
        }
    }
    f
}

pub fn resolve(families: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
    resolve_with(families, bold, italic, match_family)
}

/// Render a page on a document worker, with the same font selection
/// used for interactive viewing and the display comparison adapter.
pub fn render_page(
    source: &dyn crate::vector::pages::Source,
    page: usize,
    stop: &dyn Fn() -> bool,
) -> Result<crate::vector::Scene, &'static str> {
    if let Some(pdf) = source.pdf() {
        pdf.display(page, &document(stop), stop, None)
    } else {
        source.render(page, &resolve, stop)
    }
}

/// One resolver per SVG document or PDF page. An incomplete face
/// must never answer a request from a different page.
pub(crate) fn document(
    stop: &dyn Fn() -> bool,
) -> impl Fn(&str, bool, bool, &font::Letters<'_>) -> Option<Arc<Face>> {
    let local = RefCell::new(BTreeMap::new());
    move |family, bold, italic, letters| {
        let labels = Labels {
            local: &local,
            letters,
            stop,
        };
        resolve_with(family, bold, italic, |name, b, i| {
            match_in(files(), name, b, i, |p| cached(p, Some(&labels)))
        })
    }
}

fn resolve_with<T>(
    families: &str,
    bold: bool,
    italic: bool,
    mut lookup: impl FnMut(&str, bool, bool) -> Option<T>,
) -> Option<T> {
    // A requested family and its substitutes come before the next
    // family, even when the renderer must supply the weight or slant.
    // A PostScript style suffix only describes the name it occurs in.
    for s in font::family::names(families).take(8) {
        let raw = family_name(s);
        if raw.is_empty() {
            continue;
        }
        let (mut weight, mut slant) = (bold, italic);
        let f = family_stem(&raw, &mut weight, &mut slant);
        let quoted = s.starts_with(['\'', '"']);
        let mut extra = None;
        let aliases: &[&str] = match f {
            "serif" | "sansserif" | "monospace" | "systemui" | "uisansserif" | "uiserif"
            | "uimonospace"
                if quoted =>
            {
                &[]
            }
            "sansserif" | "sans" | "systemui" | "uisansserif" => {
                &["dejavusans", "notosans", "liberationsans", "arial"]
            }
            "serif" | "uiserif" => &["dejavuserif", "notoserif", "liberationserif", "times"],
            "mono" | "monospace" | "uimonospace" | "fixed" => {
                &["dejavusansmono", "liberationmono", "notosansmono", "cour"]
            }
            "bitstreamverasansmono" => &["veramono", "veramo", "dejavusansmono", "liberationmono"],
            "bitstreamverasans" => &["vera", "dejavusans", "liberationsans"],
            "bitstreamveraserif" => &["verase", "dejavuserif", "liberationserif"],
            "helvetica" => &["nimbussans", "helvetica", "liberationsans", "arial"],
            "arial" => &["liberationsans", "arial", "nimbussans"],
            "arialnarrow" | "helveticanarrow" => {
                &["nimbussansnarrow", "liberationsansnarrow", "liberationsans"]
            }
            "times" | "timesroman" => &["nimbusroman", "times", "liberationserif"],
            "timesnewroman" => &["liberationserif", "times", "nimbusroman"],
            "courier" => &["nimbusmonops", "liberationmono", "cour"],
            "couriernew" => &["liberationmono", "cour", "nimbusmonops"],
            "symbol" => &["standardsymbolsps", "symbol"],
            "zapfdingbats" => &["d050000l", "zapfdingbats"],
            "calibri" | "aptos" => &["calibri", "carlito", "dejavusans", "liberationsans"],
            "newcenturyschlbk"
            | "newcenturyschlbkroman"
            | "centuryschoolbook"
            | "texgyreschola" => &["c059", "c059bold", "texgyreschola", "dejavuserif"],
            "wingdings" | "wingdings2" | "wingdings3" | "webdings" => {
                let stem = match f {
                    "wingdings" => "wingding",
                    "wingdings2" => "wingdng2",
                    "wingdings3" => "wingdng3",
                    _ => "webdings",
                };
                extra = Some(stem);
                &[
                    "seguisym",
                    "notosanssymbols2",
                    "symbolahint",
                    "symbola",
                    "notosanssymbols",
                ]
            }
            "cambria" => &["cambria", "caladea", "liberationserif"],
            "cambriamath" | "math" | "stixtwomath" | "stixmath" | "latinmodernmath"
            | "notosansmath" => &[
                "cambriamath",
                "stixtwomath",
                "stix2math",
                "stixmath",
                "latinmodernmath",
                "lmmath",
                "dejavumathtexgyre",
                "texgyredejavumath",
                "notosansmath",
                "libertinusmath",
                "cambria",
                "dejavuserif",
            ],
            "consolas" => &["consola", "liberationmono", "dejavusansmono"],
            "segoeui" => &["segoeui", "notosans", "dejavusans"],
            "georgia" => &["georgia", "dejavuserif"],
            "urwbookman" | "bookman" | "bookmanlight" => {
                &["urwbookmanlight", "urwbookmandemi", "liberationserif"]
            }
            "palatino" | "palatinolinotype" => &["p052", "palatino", "liberationserif"],
            "avantgarde" => &["urwgothic", "liberationsans"],
            _ => font::family::cjk(f).unwrap_or_default(),
        };
        let candidates = std::iter::once(f)
            .chain((f != raw).then_some(raw.as_str()))
            .chain(extra)
            .chain(aliases.iter().copied().filter(|&s| s != f));
        if let Some(face) = match_styles(candidates, weight, slant, &mut lookup) {
            return Some(face);
        }
    }
    match_styles(
        ["dejavusans", "notosans", "liberationsans", "arial"].into_iter(),
        bold,
        italic,
        &mut lookup,
    )
}

fn match_styles<'a, T>(
    candidates: impl Iterator<Item = &'a str> + Clone,
    bold: bool,
    italic: bool,
    lookup: &mut impl FnMut(&str, bool, bool) -> Option<T>,
) -> Option<T> {
    let order: &[(bool, bool)] = match (bold, italic) {
        (true, true) => &[(true, true), (true, false), (false, true), (false, false)],
        (false, true) => &[(false, true), (false, false)],
        (true, false) => &[(true, false), (false, false)],
        (false, false) => &[(false, false)],
    };
    for &(weight, slant) in order {
        for name in candidates.clone() {
            if !name.is_empty()
                && let Some(f) = lookup(name, weight, slant)
            {
                return Some(f);
            }
        }
    }
    None
}

/// Named families only. A miss must not insert the default sans face in
/// every slot. Leave room for CJK and symbol coverage on minimal systems.
pub(crate) fn fallbacks(stop: &dyn Fn() -> bool) -> Vec<Arc<Face>> {
    let mut result = Vec::new();
    let mut left = 20 * 1024 * 1024;
    for group in [
        &["dejavusans", "notosans", "arial", "freesans"][..],
        &["droidsansfallbackfull", "notosanscjk", "msyh", "unifont"],
        // Debian's Symbola is installed as Symbola_hint.ttf. It includes
        // many pictographs outside the coverage of Noto Sans Symbols 2.
        &["symbola", "symbolahint", "notosanssymbols2", "seguisym"],
        // Droid covers kana and Han but lacks Hangul. Unifont supplies
        // those cells without retaining a second large CJK collection.
        &["unifont", "freeserif", "notosansmath", "dejavuserif"],
    ] {
        for &family in group {
            if stop() {
                return result;
            }
            if let Some(f) = match_family(family, false, false)
                && f.bytes() <= left
                && !result.iter().any(|loaded| Arc::ptr_eq(loaded, &f))
            {
                left -= f.bytes();
                result.push(f);
                break;
            }
        }
    }
    result
}

#[cfg(test)]
#[path = "../../tests/original/font_system.rs"]
pub(crate) mod original_font_system;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_fonts_are_shared_only_while_a_document_holds_them() {
        let mut bytes = include_bytes!("../../tests/data/font/simple.ttf").to_vec();
        bytes.resize(16 * 1024 * 1024 + 1, 0);
        let font = Arc::new(Face::from_file_bytes(bytes).unwrap());
        let path = Path::new("collection.ttc");
        let mut cache = Cache::default();
        cache.insert(path, &Some(font.clone()));
        assert_eq!(cache.bytes, 0);
        assert!(Arc::ptr_eq(&cache.find(path).unwrap().unwrap(), &font));
        assert_eq!(Arc::strong_count(&font), 1);
        drop(font);
        assert!(cache.find(path).is_none());
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn a_cache_of_invalid_faces_is_still_bounded() {
        let mut cache = Cache::default();
        for i in 0..80 {
            cache.insert(Path::new(&format!("{i}.ttf")), &None);
        }
        assert_eq!(cache.entries.len(), 48);
        assert!(cache.find(Path::new("0.ttf")).is_none());
        assert!(cache.find(Path::new("79.ttf")).unwrap().is_none());
    }

    fn choose(files: &[&str], families: &str, bold: bool, italic: bool) -> Option<String> {
        let mut index = Index::new();
        for path in files {
            insert(&mut index, path.into());
        }
        resolve_with(families, bold, italic, |name, b, i| {
            match_in(&index, name, b, i, |p| p.to_str().map(str::to_owned))
        })
    }

    #[test]
    fn a_family_match_beats_an_exact_style_in_a_later_family() {
        let files = [
            "First-Regular.ttf",
            "Second-BoldItalic.ttf",
            "Second-Regular.ttf",
        ];
        assert_eq!(
            choose(&files, "First, Second", true, true).as_deref(),
            Some("First-Regular.ttf")
        );
        assert_eq!(
            choose(&files, "Missing-BoldItalic, Second", false, false).as_deref(),
            Some("Second-Regular.ttf")
        );
        // The initial lookup can infer the slant without changing the next one.
        assert_eq!(
            choose(&files, "Second-BoldItalic, First", false, false).as_deref(),
            Some("Second-BoldItalic.ttf")
        );
    }

    #[test]
    fn commas_and_quoted_generics_are_part_of_the_family_name() {
        let files = [
            "North.ttf",
            "NorthSouth-Regular.ttf",
            "DejaVuSerif.ttf",
            "Other.ttf",
        ];
        for input in [
            r#""North, South", Other"#,
            "'North, South', Other",
            r"North\, South, Other",
        ] {
            assert_eq!(
                choose(&files, input, false, false).as_deref(),
                Some("NorthSouth-Regular.ttf")
            );
        }
        assert_eq!(
            choose(&files, "'serif', Other", false, false).as_deref(),
            Some("Other.ttf")
        );
        assert_eq!(
            choose(&files, "serif, Other", false, false).as_deref(),
            Some("DejaVuSerif.ttf")
        );
        assert_eq!(
            choose(&files, "O'Connor, Other", false, false).as_deref(),
            Some("Other.ttf")
        );
    }

    #[test]
    fn missing_legacy_fonts_retain_their_design_where_possible() {
        let files = [
            "DejaVuSans.ttf",
            "DejaVuSans-Bold.ttf",
            "DejaVuSansMono-Bold.ttf",
            "DejaVuSerif.ttf",
        ];
        assert_eq!(
            choose(&files, "Bitstream Vera Sans Mono", true, false).as_deref(),
            Some("DejaVuSansMono-Bold.ttf")
        );
        assert_eq!(
            choose(&files, "Bitstream Vera Serif", false, false).as_deref(),
            Some("DejaVuSerif.ttf")
        );
        assert_eq!(
            choose(
                &["VeraMoBd.ttf", "DejaVuSansMono-Bold.ttf"],
                "Bitstream Vera Sans Mono",
                true,
                false
            )
            .as_deref(),
            Some("VeraMoBd.ttf")
        );
        assert_eq!(
            choose(&["NotoSans-Regular.ttf"], "Missing", true, true).as_deref(),
            Some("NotoSans-Regular.ttf")
        );
    }
}
