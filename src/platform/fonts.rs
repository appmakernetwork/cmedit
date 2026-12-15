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
    let mut roots = vec![];
    if cfg!(windows) {
        if let Some(r) = std::env::var_os("WINDIR") {
            roots.push(PathBuf::from(r).join("Fonts"))
        }
        if let Some(r) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(r).join("Microsoft/Windows/Fonts"))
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
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            for path in [".local/share/fonts", ".fonts", "Library/Fonts"] {
                roots.push(home.join(path))
            }
        }
    }
    roots
}
fn norm(name: &str) -> String {
    name.chars()
        .take(128)
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}
fn files() -> &'static BTreeMap<String, Vec<PathBuf>> {
    static LIST: OnceLock<BTreeMap<String, Vec<PathBuf>>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut fonts = BTreeMap::<String, Vec<PathBuf>>::new();
        let mut dirs: Vec<_> = roots().into_iter().map(|r| (r, 0)).collect();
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
                let ext = path
                    .extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if !matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc" | "pfb" | "t1") {
                    continue;
                }
                let name = norm(&path.file_stem().unwrap_or_default().to_string_lossy());
                if !name.is_empty() {
                    fonts.entry(name).or_default().push(path)
                }
            }
        }
        for group in fonts.values_mut() {
            group.sort_by_key(|p| match p.extension().and_then(|e| e.to_str()) {
                Some("ttf") => 0,
                Some("otf") => 1,
                _ => 2,
            });
        }
        fonts
    })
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
    let suffixes: &[&str] = match (bold, italic) {
        (true, true) => &["bolditalic", "boldoblique", "boldital", "bdit", "bi", "z"],
        (true, false) => &["bold", "semibold", "bd", "b"],
        (false, true) => &["italic", "oblique", "ital", "it", "i"],
        _ => &["", "regular", "roman", "book", "normal", "mt", "r"],
    };
    for suffix in suffixes {
        if let Some(paths) = files().get(&format!("{family}{suffix}")) {
            for file in paths.iter().take(4) {
                if let Some(face) = cached(file) {
                    return Some(face);
                }
            }
        }
    }
    None
}
pub fn resolve(families: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
    let mut candidates = vec![];
    let mut weight = bold;
    let mut slant = italic;
    for s in families.split(',').take(8) {
        let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\'' || c == '"');
        let s = s
            .split_once('+')
            .filter(|(prefix, _)| prefix.len() == 6)
            .map_or(s, |p| p.1);
        let raw = norm(s);
        if raw.is_empty() {
            continue;
        }
        let mut f = raw.as_str();
        for end in ["mt", "italic", "oblique", "bold", "regular", "ps"] {
            if let Some(base) = f.strip_suffix(end) {
                weight |= end == "bold";
                slant |= matches!(end, "italic" | "oblique");
                f = base
            }
        }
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
            "calibri" | "aptos" => &["calibri", "carlito", "liberationsans"],
            "cambria" => &["cambria", "caladea", "liberationserif"],
            "cambriamath" | "math" => &[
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
            _ => &[],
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
            if let Some(f) = match_family(name, variants.0, variants.1) {
                return Some(f);
            }
        }
        if !variants.0 && !variants.1 {
            break;
        }
    }
    match_family("dejavusans", weight, slant).or_else(|| match_family("arial", weight, slant))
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
