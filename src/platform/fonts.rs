//! Font discovery is lazy, runs only on document workers and uses a fixed
//! set of font directories. A family name from a document never becomes
//! a path. Limit the number of filesystem entries and cached font bytes.
use crate::vector::font::{self, Face};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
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
    entries: VecDeque<(PathBuf, Option<Arc<Face>>)>,
}
fn read(path: &Path) -> Option<Arc<Face>> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > font::MAX_BYTES as u64 {
        return None;
    }
    let mut bytes = vec![];
    file.take(font::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(Arc::new(Face::parse(bytes.into(), 0)?))
}
fn cached(path: &Path) -> Option<Arc<Face>> {
    static FACES: OnceLock<Mutex<Cache>> = OnceLock::new();
    let lock = FACES.get_or_init(Default::default);
    {
        let mut c = lock.lock().ok()?;
        if let Some(i) = c.entries.iter().position(|(p, _)| p == path) {
            let entry = c.entries.remove(i)?;
            let face = entry.1.clone();
            c.entries.push_front(entry);
            return face;
        }
    }
    let face = read(path);
    let mut c = lock.lock().ok()?;
    let cost = face.as_ref().map_or(0, |f| f.bytes());
    if cost <= 16 * 1024 * 1024 {
        while c.entries.len() >= 48 || c.bytes + cost > 24 * 1024 * 1024 {
            let Some(item) = c.entries.pop_back() else {
                break;
            };
            c.bytes -= item.1.map_or(0, |f| f.bytes())
        }
        c.bytes += cost;
        c.entries.push_front((path.to_owned(), face.clone()));
    }
    face
}
fn match_family(family: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
    match_in(files(), family, bold, italic, cached)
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
    for suffix in suffixes {
        if let Some(paths) = files.get(&format!("{family}{suffix}")) {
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

fn resolve_with<T>(
    families: &str,
    bold: bool,
    italic: bool,
    mut lookup: impl FnMut(&str, bool, bool) -> Option<T>,
) -> Option<T> {
    let mut candidates = vec![];
    let mut weight = bold;
    let mut slant = italic;
    for s in families.split(',').take(8) {
        let raw = family_name(s);
        if raw.is_empty() {
            continue;
        }
        let f = family_stem(&raw, &mut weight, &mut slant);
        let aliases: &[&str] = match f {
            "sansserif" | "sans" | "systemui" => {
                &["dejavusans", "notosans", "liberationsans", "arial"]
            }
            "serif" => &["dejavuserif", "notoserif", "liberationserif", "times"],
            "mono" | "monospace" | "fixed" => &["dejavusansmono", "liberationmono", "cour"],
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
                candidates.extend([stem.to_owned(), f.to_owned()]);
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
            _ => {
                if let Some(matches) = font::family::cjk(f) {
                    candidates.push(f.to_owned());
                    matches
                } else {
                    &[]
                }
            }
        };
        if aliases.is_empty() {
            candidates.push(f.to_owned());
            candidates.push(raw)
        } else {
            candidates.extend(aliases.iter().map(|s| s.to_string()))
        }
    }
    for variants in [(weight, slant), (weight, false), (false, false)] {
        for name in &candidates {
            if let Some(f) = lookup(name, variants.0, variants.1) {
                return Some(f);
            }
        }
        if !variants.0 && !variants.1 {
            break;
        }
    }
    lookup("dejavusans", weight, slant).or_else(|| lookup("arial", weight, slant))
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
