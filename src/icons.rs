//! CMeDit's own file and folder artwork. File classification here is for
//! presentation only. Reader selection and limits still use the file data.
use crate::{
    formats::{image::Image, svg},
    vector::{self, Matrix, Scene},
};
use std::{
    collections::VecDeque,
    path::{Component, Path},
    sync::{Arc, OnceLock},
};

// The compact catalogue is exported alongside the SVGs. A missing design
// fails the build. Only designs that actually reach the screen are parsed.
macro_rules! icon_set {
    ($($kind:ident, $label:literal, $glyph:literal, $rgb:expr $(=> $($ext:literal)|+)?;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Icon { $($kind,)+ }

        impl Icon {
            pub const ALL: &'static [Self] = &[$(Self::$kind,)+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$kind => $label,)+ }
            }

            pub fn cell(self) -> (char, [u8; 3]) {
                match self { $(Self::$kind => ($glyph, $rgb),)+ }
            }

            fn extension(ext: &str) -> Option<Self> {
                match ext {
                    $($( $($ext)|+ => Some(Self::$kind), )?)+
                    _ => None,
                }
            }

            fn scene(self) -> &'static Scene {
                match self {
                    $(Self::$kind => {
                        static SCENE: OnceLock<Scene> = OnceLock::new();
                        SCENE.get_or_init(|| {
                            let data = include_bytes!(concat!(stringify!($kind), ".svg"));
                            svg::parse(data).expect("bundled CMeDit icon")
                        })
                    },)+
                }
            }
        }
    }
}

include!("../assets/icons/catalog.rs");

impl Icon {
    pub fn for_path(path: &Path, dir: bool) -> Self {
        if dir && matches!(path.components().next_back(), Some(Component::ParentDir)) {
            return Self::FolderUp;
        }
        Self::for_name(&path.file_name().unwrap_or_default().to_string_lossy(), dir)
    }

    pub fn for_name(name: &str, dir: bool) -> Self {
        if dir {
            return if name == ".." {
                Self::FolderUp
            } else {
                Self::Folder
            };
        }
        let lower;
        let name = if name.bytes().any(|b| b.is_ascii_uppercase()) {
            lower = name.to_ascii_lowercase();
            &lower
        } else {
            name
        };
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        let base = stem.split('.').next().unwrap_or_default();
        if BUILD_NAMES.contains(&name)
            || ["makefile", "gnumakefile", "dockerfile", "containerfile"]
                .iter()
                .any(|p| name.starts_with(p))
            || name == "cmakelists.txt"
        {
            Self::Build
        } else if LICENSE_NAMES.contains(&base) && matches!(ext, "" | "txt" | "md") {
            Self::License
        } else if SHELL_RC.contains(&name) {
            Self::Shell
        } else if TEXT_NAMES.contains(&name) {
            Self::Text
        } else if stem.ends_with(".log")
            && !ext.is_empty()
            && ext.bytes().all(|b| b.is_ascii_digit())
        {
            Self::Log
        } else if let Some(icon) = Self::extension(ext) {
            icon
        } else if stem.is_empty() && !ext.is_empty() {
            Self::Config
        } else {
            Self::File
        }
    }

    pub fn raster(
        self,
        w: usize,
        h: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Image, &'static str> {
        raster(self.scene(), w, h, stop)
    }
}

fn raster(
    scene: &Scene,
    w: usize,
    h: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Image, &'static str> {
    if w == 0 || h == 0 || w > 4_000_000 / h {
        return Err("Invalid icon size");
    }
    let scale = (w as f32 / scene.width).min(h as f32 / scene.height);
    let tx = (w as f32 - scale * scene.width) * 0.5;
    let ty = (h as f32 - scale * scene.height) * 0.5;
    let view = Matrix(scale, 0., 0., scale, tx, ty);
    let mut out = vector::render(scene, w, h, view, [0; 4], stop)?;
    if out.skipped != 0 || out.exhausted {
        return Err("Incomplete icon");
    }
    out.image.kind = "Icon";
    Ok(out.image)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Badge {
    Inside,
    Modified,
    Staged,
    Untracked,
    Conflict,
}
impl Badge {
    fn source(self) -> &'static str {
        match self {
            Self::Inside => include_str!("../assets/badges/Inside.svg"),
            Self::Modified => include_str!("../assets/badges/Modified.svg"),
            Self::Staged => include_str!("../assets/badges/Staged.svg"),
            Self::Untracked => include_str!("../assets/badges/Untracked.svg"),
            Self::Conflict => include_str!("../assets/badges/Conflict.svg"),
        }
    }
    fn raster(self, [r, g, b]: [u8; 3], size: usize) -> Result<Image, &'static str> {
        let svg = self
            .source()
            .replace("#010203", &format!("#{r:02x}{g:02x}{b:02x}"));
        let scene = svg::parse(svg.as_bytes())?;
        raster(&scene, size, size, &|| false)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Icon(Icon, usize, usize),
    Badge(Badge, [u8; 3], usize),
}

/// One bounded set of reusable transparent rasters per surface. It never
/// holds user thumbnails, file names, labels, selections or directory state.
#[derive(Default)]
pub(crate) struct Cache {
    items: VecDeque<(Key, Arc<Image>)>,
    bytes: usize,
}
impl Cache {
    pub fn icon(&mut self, icon: Icon, w: usize, h: usize) -> Arc<Image> {
        self.get(Key::Icon(icon, w, h))
    }
    pub fn badge(&mut self, kind: Badge, color: [u8; 3], size: usize) -> Arc<Image> {
        self.get(Key::Badge(kind, color, size))
    }
    fn get(&mut self, key: Key) -> Arc<Image> {
        const BUDGET: usize = 4 * 1024 * 1024;
        if let Some(i) = self.items.iter().position(|(k, _)| *k == key) {
            let hit = self.items.remove(i).unwrap();
            self.items.push_front(hit);
            return self.items[0].1.clone();
        }
        let img = match key {
            Key::Icon(icon, w, h) => icon.raster(w, h, &|| false),
            Key::Badge(mark, color, size) => mark.raster(color, size),
        }
        .expect("bounded CMeDit artwork");
        let bytes = img.pixels.len() * 4;
        let img = Arc::new(img);
        if bytes <= BUDGET {
            while self.items.len() >= 64 || self.bytes + bytes > BUDGET {
                self.bytes -= self.items.pop_back().unwrap().1.pixels.len() * 4;
            }
            self.items.push_front((key, img.clone()));
            self.bytes += bytes;
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_before_extensions_and_log_rotations_before_man_pages() {
        for (name, expected) in [
            ("Setup.PY", Icon::Build),
            ("LICENSE.md", Icon::License),
            ("LICENSE.rs", Icon::Rust),
            ("app.log.1", Icon::Log),
            ("cmd.1", Icon::Text),
            ("app.log.2.GZ", Icon::Archive),
            ("Image.jpEg", Icon::Image),
            ("logo.SVGZ", Icon::Vector),
            ("Map.JS", Icon::JavaScript),
            ("main.Ts", Icon::TypeScript),
            (".bashrc", Icon::Shell),
            (".dot", Icon::Config),
            (".dot.odd", Icon::File),
            ("plain", Icon::File),
            ("CMakeLists.txt", Icon::Build),
            ("MyFont.woff2", Icon::Font),
        ] {
            assert_eq!(Icon::for_name(name, false), expected, "{name}");
            assert_eq!(Icon::for_name(name, true), Icon::Folder);
        }
        assert_eq!(Icon::for_path(Path::new("dir/../"), true), Icon::FolderUp);
        assert_eq!(Icon::for_name("..", true), Icon::FolderUp);
    }

    #[test]
    fn original_designs_render_into_transparent_centered_boxes() {
        let mut seen = std::collections::HashSet::new();
        for &kind in Icon::ALL {
            let scene = kind.scene();
            assert!(scene.warnings.is_empty(), "{kind:?}: {:?}", scene.warnings);
            let img = kind.raster(86, 64, &|| false).unwrap();
            assert!(
                img.pixels
                    .as_chunks::<86>()
                    .0
                    .iter()
                    .all(|r| r[..11].iter().chain(&r[75..]).all(|p| p[3] == 0)),
                "{kind:?}"
            );
            assert!(img.pixels.iter().filter(|p| p[3] != 0).count() > 1000);
            assert!(
                seen.insert(img.pixels),
                "{kind:?} duplicates another design"
            );
        }
        assert!(Icon::Image.raster(1, 0, &|| false).is_err());
        assert!(Icon::Image.raster(usize::MAX, 2, &|| false).is_err());
        assert!(Icon::Image.raster(64, 64, &|| true).is_err());
    }

    #[test]
    fn raster_cache_shares_only_equal_artwork_and_bounds_resizes() {
        let mut cache = Cache::default();
        let first = cache.icon(Icon::Folder, 72, 72);
        assert!(Arc::ptr_eq(&first, &cache.icon(Icon::Folder, 72, 72)));
        let badge = cache.badge(Badge::Inside, [255, 0, 0], 20);
        let green = cache.badge(Badge::Inside, [0, 255, 0], 20);
        assert_eq!(badge.pixels[210], [255, 0, 0, 255]);
        assert_eq!(green.pixels[210], [0, 255, 0, 255]);
        for n in 12..86 {
            cache.badge(Badge::Staged, [0, 0, 0], n);
        }
        assert!(cache.items.len() <= 64);
        for n in 192..222 {
            cache.icon(Icon::Folder, n, 192);
        }
        assert!(cache.bytes <= 4 * 1024 * 1024);
        assert_eq!(
            cache.bytes,
            cache.items.iter().map(|(_, i)| i.pixels.len() * 4).sum()
        );
    }

    // Compare premultiplied RGBA so the colour of transparent pixels does
    // not count. The Haskell and Rust vector engines antialias independently.
    #[test]
    #[ignore = "make check-artwork exports the original CMeDit rasters first"]
    fn reference_artwork() {
        let dir = Path::new("target/artwork-export/reference");
        let mut worst = (0., String::new());
        let mut count = 0;
        let mut compare = |name: String, img: Image| {
            let expected = std::fs::read(dir.join(format!("{name}.rgba"))).unwrap();
            assert_eq!(img.pixels.len() * 4, expected.len());
            let mut diff = 0u64;
            for (p, q) in img.pixels.iter().zip(expected.as_chunks::<4>().0) {
                diff += p[3].abs_diff(q[3]) as u64 * 255;
                for c in 0..3 {
                    diff += (p[3] as u64 * p[c] as u64).abs_diff(q[3] as u64 * q[c] as u64);
                }
            }
            let mae = diff as f64 / (expected.len() * 255) as f64;
            if mae > worst.0 {
                worst = (mae, name);
            }
            count += 1;
        };
        for &kind in Icon::ALL {
            for (w, h) in [
                (18, 20),
                (64, 64),
                (99, 100),
                (128, 96),
                (96, 128),
                (192, 192),
            ] {
                compare(
                    format!("{kind:?}-{w}x{h}"),
                    kind.raster(w, h, &|| false).unwrap(),
                );
            }
        }
        for badge in [
            Badge::Inside,
            Badge::Modified,
            Badge::Staged,
            Badge::Untracked,
            Badge::Conflict,
        ] {
            for size in [12, 28, 57] {
                compare(
                    format!("{badge:?}-{size}"),
                    badge.raster([18, 93, 170], size).unwrap(),
                );
            }
        }
        let names = std::fs::read_to_string(dir.join("names.tsv")).unwrap();
        for line in names.lines() {
            let (name, expected) = line.split_once('\t').unwrap();
            assert_eq!(
                format!("{:?}", Icon::for_name(name, false)),
                expected,
                "{name}"
            );
        }
        println!(
            "{} names, {count} rasters, worst mean channel error {:.3}/255 ({})",
            names.lines().count(),
            worst.0,
            worst.1
        );
        assert!(worst.0 < 2.);
    }
}
