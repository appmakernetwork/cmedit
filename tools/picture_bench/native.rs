//! Compile only in the disposable comparison project. Load one prepared
//! file per process and stop timing before any conversion or output.
use cmedit::{formats::svg, platform::fonts, vector};
use resvg::usvg;
use std::{
    env,
    error::Error,
    fs,
    hint::black_box,
    io::{self, Write},
    time::Instant,
};

#[cfg(feature = "heap")]
mod heap;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// CLOCK_PROCESS_CPUTIME_ID sums CPU time over all threads in this process.
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
compile_error!("This timing driver needs 64-bit Linux.");
fn cpu_ns() -> i64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(id: i32, ts: *mut Timespec) -> i32;
    }
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: Linux's 64-bit timespec and a writable pointer for the call.
    assert_eq!(unsafe { clock_gettime(2, &mut ts) }, 0);
    ts.sec * 1_000_000_000 + ts.nsec
}

fn parse_resvg(bytes: &[u8]) -> Result<usvg::Tree> {
    let inflated;
    let xml = if bytes.starts_with(&[0x1f, 0x8b]) {
        inflated = usvg::decompress_svgz(bytes)?;
        inflated.as_slice()
    } else {
        bytes
    };
    let opts = usvg::roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = usvg::roxmltree::Document::parse_with_options(std::str::from_utf8(xml)?, opts)?;
    // Follow resvg's CLI policy. Avoid system font discovery for artwork
    // without text, including compressed and metadata-heavy SVGs.
    let mut options = usvg::Options::default();
    if doc
        .descendants()
        .any(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "text")))
    {
        let db = options.fontdb_mut();
        db.load_system_fonts();
        db.set_serif_family("Times New Roman");
        db.set_sans_serif_family("Arial");
        db.set_cursive_family("Comic Sans MS");
        db.set_fantasy_family("Impact");
        db.set_monospace_family("Courier New");
    }
    Ok(usvg::Tree::from_xmltree(&doc, &options)?)
}

// The newer API discovers system fonts lazily through a resolver.
fn parse_new(bytes: &[u8]) -> Result<resvg_new::usvg::Tree> {
    use resvg_new::usvg::{FontdbResolver, Options, Resolvers, Tree, fontdb};
    let font = FontdbResolver::new(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db.set_serif_family("Times New Roman");
        db.set_sans_serif_family("Arial");
        db.set_cursive_family("Comic Sans MS");
        db.set_fantasy_family("Impact");
        db.set_monospace_family("Courier New");
        db
    });
    let resolvers = Resolvers {
        font: &font,
        ..Default::default()
    };
    Ok(Tree::from_data(bytes, &Options::default(), &resolvers)?)
}

fn run<T, P>(
    bytes: &[u8],
    parse: impl FnOnce(&[u8]) -> Result<T>,
    paint: impl FnOnce(&T) -> Result<(u32, u32, P)>,
    data: impl FnOnce(&P) -> &[u8],
) -> Result<()> {
    #[cfg(feature = "heap")]
    let base = heap::start();
    let cpu = cpu_ns();
    let start = Instant::now();
    let tree = black_box(parse(black_box(bytes))?);
    let parsed = Instant::now();
    let (w, h, pixmap) = black_box(paint(&tree)?);
    let done = Instant::now();
    let cpu = cpu_ns() - cpu;
    #[cfg(feature = "heap")]
    heap::report(base);
    // Both engines still own a reusable scene and the resulting raster
    // at the stop point. Include neither destruction nor pixel output.
    black_box(&tree);
    let elapsed = done.duration_since(start).as_nanos();
    let parse = parsed.duration_since(start).as_nanos();
    eprintln!("width={w} height={h} wall_ns={elapsed} cpu_ns={cpu} parse_ns={parse}");
    io::stdout().lock().write_all(data(&pixmap))?;
    Ok(())
}

// Both versions allocate their native premultiplied surface inside
// the timed region, using the same dimensions and identity transform.
macro_rules! compare {
    ($raw:expr, $engine:ident,$parse:expr) => {{
        use engine::tiny_skia;
        use $engine as engine;
        run(
            $raw,
            $parse,
            |tree| {
                let size = tree.size().to_int_size();
                let (w, h) = (size.width(), size.height());
                if u64::from(w) * u64::from(h) > 4_000_000 {
                    return Err("invalid dimensions".into());
                }
                let mut image = tiny_skia::Pixmap::new(w, h).ok_or("invalid size")?;
                engine::render(tree, tiny_skia::Transform::identity(), &mut image.as_mut());
                Ok((w, h, image))
            },
            |img| img.data(),
        )
    }};
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let engine = args.next().ok_or("missing renderer")?;
    let path = args.next().ok_or("missing input")?;
    if fs::metadata(&path)?.len() > svg::LIMIT as u64 {
        return Err("input too large".into());
    }
    let raw = fs::read(path)?;
    match engine.as_str() {
        "current" => run(
            &raw,
            |bytes| {
                let xml = svg::decode(bytes)?;
                Ok(svg::parse_with_fonts(
                    &xml,
                    &|_| None,
                    &fonts::resolve,
                    &|| false,
                )?)
            },
            |scene| {
                let (w, h) = (scene.width.round() as usize, scene.height.round() as usize);
                let pixels = vector::render(scene, w, h, vector::Matrix::ID, [0; 4], &|| false)?;
                if !scene.warnings.is_empty() || pixels.skipped != 0 || pixels.exhausted {
                    return Err("incomplete CMeDit render".into());
                }
                Ok((w as u32, h as u32, pixels.image))
            },
            |img| img.pixels.as_flattened(),
        ),
        "resvg" => compare!(&raw, resvg, parse_resvg),
        "resvg-51" => compare!(&raw, resvg_new, parse_new),
        _ => Err("unknown renderer".into()),
    }
}
