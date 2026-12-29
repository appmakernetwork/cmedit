//! Resolve cover art entirely within the archive. Manifest paths are not
//! names on the host, and external references cannot trigger extra IO.
use super::{Archive, HashMap, Read, Result, Seek, resolve, xml};
use xml::Event::*;

#[derive(Default)]
pub(super) struct Package {
    pub manifest: HashMap<String, String>,
    pub spine: Vec<String>,
    pub title: String,
    pub truncated: bool,
    cover: Option<String>,
}
pub(super) fn package<R: Read + Seek>(zip: &mut Archive<R>) -> Result<Package> {
    let container = zip.text("META-INF/container.xml")?;
    let name = xml::parse(&container)
        .find_map(|ev| match ev {
            Start(t) if t.name == "rootfile" => t.attr("full-path").map(|s| s.into_owned()),
            _ => None,
        })
        .ok_or("EPUB root package missing")?;
    let name = resolve("", &name).ok_or("Invalid EPUB package path")?;
    manifest(&name, &zip.text(&name)?)
}
fn manifest(name: &str, source: &str) -> Result<Package> {
    let mut pkg = Package::default();
    let mut meta = None;
    let mut images = Vec::new();
    let mut documents = std::collections::HashSet::new();
    let mut title = false;
    let mut room = 16 * 1024 * 1024usize;
    if name.len() > 4096 {
        return Err("EPUB package path too long");
    }
    for ev in xml::parse(source) {
        match ev {
            Start(t) if t.name == "title" && pkg.title.is_empty() => title = true,
            End("title") => title = false,
            Text(s) if title && pkg.title.len() < 320 => {
                pkg.title.extend(s.trim().chars().take(80))
            }
            Start(t) if t.name == "meta" && t.attr("name").as_deref() == Some("cover") => {
                meta = t.attr("content").map(|s| s.into_owned())
            }
            Start(t) if t.name == "itemref" => {
                if pkg.spine.len() >= 5000 {
                    pkg.truncated = true;
                } else if let Some(id) = t.attr("idref") {
                    room = room
                        .checked_sub(id.len() + 1)
                        .ok_or("EPUB manifest too large")?;
                    pkg.spine.push(id.into_owned());
                }
            }
            Start(t) if t.name == "item" && pkg.manifest.len() < 16384 => {
                let (Some(id), Some(href)) = (t.attr("id"), t.attr("href")) else {
                    continue;
                };
                let Some(path) = resolve(name, &href) else {
                    continue;
                };
                room = room
                    .checked_sub(path.len() + id.len() + 1)
                    .ok_or("EPUB manifest too large")?;
                let lower = path.to_ascii_lowercase();
                if matches!(
                    t.attr("media-type").as_deref(),
                    Some(
                        "application/xhtml+xml"
                            | "text/html"
                            | "application/x-dtbook+xml"
                            | "text/x-oeb1-document"
                    )
                ) || lower
                    .rsplit_once('.')
                    .is_some_and(|(_, s)| matches!(s, "xhtml" | "htm" | "html" | "xml"))
                {
                    documents.insert(id.to_string());
                }
                if t.attr("media-type")
                    .is_some_and(|s| s.starts_with("image/"))
                    || lower.rsplit_once('.').is_some_and(|(_, s)| {
                        matches!(
                            s,
                            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "jxl" | "bmp"
                        )
                    })
                {
                    let preferred = t
                        .attr("properties")
                        .is_some_and(|s| s.split_ascii_whitespace().any(|p| p == "cover-image"));
                    let named =
                        lower.contains("cover") || id.to_ascii_lowercase().contains("cover");
                    images.push((id.to_string(), preferred, named));
                }
                pkg.manifest.insert(id.into_owned(), path);
            }
            _ => {}
        }
    }
    pkg.spine.retain(|id| documents.contains(id));
    let rank = |(id, preferred, named): &(String, bool, bool)| {
        if *preferred {
            0
        } else if Some(id) == meta.as_ref() {
            1
        } else if *named {
            2
        } else {
            3
        }
    };
    pkg.cover = images
        .iter()
        .min_by_key(|item| rank(item))
        .filter(|item| rank(item) < 3)
        .and_then(|(id, _, _)| pkg.manifest.get(id))
        .cloned();
    Ok(pkg)
}
fn chapter_image(chapter: &str, s: &str) -> Option<String> {
    xml::parse(s).find_map(|ev| {
        let Start(t) = ev else { return None };
        let href = match t.name {
            "img" => t.attr("src")?,
            "image" => t.attr("href")?,
            _ => return None,
        };
        if href.contains(':') || href.starts_with("//") || href.starts_with('#') || href.is_empty()
        {
            return None;
        }
        resolve(chapter, &href)
    })
}
pub(crate) fn embedded_picture<R: Read + Seek>(
    input: R,
) -> Result<(String, Vec<u8>, String, bool)> {
    let mut zip = Archive::open(input)?.for_view();
    if zip.has("META-INF/container.xml") {
        let p = package(&mut zip)?;
        let path = if let Some(cover) = p.cover {
            cover
        } else {
            let ch = p
                .spine
                .first()
                .and_then(|id| p.manifest.get(id))
                .ok_or("No cover")?;
            if !zip.entry(ch).is_some_and(|e| e.size <= 2 * 1024 * 1024) {
                return Err("Chapter too large");
            }
            chapter_image(ch, &zip.text(ch)?).ok_or("No cover")?
        };
        let data = zip.member(&path)?;
        return Ok((path, data, p.title, zip.unverified()));
    }
    const THUMBS: [&str; 4] = [
        "thumbnails/thumbnail.png",
        "docprops/thumbnail.jpeg",
        "docprops/thumbnail.jpg",
        "docprops/thumbnail.png",
    ];
    for wanted in THUMBS {
        if zip.has(wanted) {
            let bytes = zip.member(wanted)?;
            return Ok((wanted.to_owned(), bytes, String::new(), zip.unverified()));
        }
    }
    let mut found: [Option<usize>; 4] = [None; 4];
    for (i, e) in zip.entries.iter().enumerate() {
        for (slot, wanted) in THUMBS.iter().enumerate() {
            if found[slot].is_none()
                && e.name.len() == wanted.len()
                && e.name.eq_ignore_ascii_case(wanted)
            {
                found[slot] = Some(i);
                if slot == 0 {
                    let name = e.name.clone();
                    let bytes = zip.member(&name)?;
                    return Ok((name, bytes, String::new(), zip.unverified()));
                }
            }
        }
    }
    if let Some(idx) = found.into_iter().flatten().next() {
        let name = zip.entries[idx].name.clone();
        let bytes = zip.member(&name)?;
        return Ok((name, bytes, String::new(), zip.unverified()));
    }
    Err("No embedded preview")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn epub3_then_epub2_then_named_cover_images() {
        let items = "<item id='cover' href='front.jpg'/><item id='old' href='a.png'/><item id='new' href='picture.png' properties='nav cover-image'/>";
        let file =
            format!("<title>My &amp; Your Book</title><meta name='cover' content='old'/>{items}");
        let info = manifest("OPS/book.opf", &file).unwrap();
        assert_eq!(info.cover.as_deref(), Some("OPS/picture.png"));
        assert_eq!(info.title, "My & Your Book");
        assert_eq!(
            manifest("x", &file.replace("cover-image", ""))
                .unwrap()
                .cover
                .as_deref(),
            Some("a.png")
        );
        assert_eq!(
            manifest("x", "<item id='cover' href='cover.xhtml'/>")
                .unwrap()
                .cover,
            None
        );
        assert_eq!(
            chapter_image(
                "OPS/text/ch.xhtml",
                "<img src='data:xx'/><img src='https://x'/><image xlink:href='../img/p.png'/>"
            )
            .as_deref(),
            Some("OPS/img/p.png")
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/original/cover.rs"]
pub(crate) mod original_cover;
