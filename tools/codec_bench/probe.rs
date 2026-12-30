//! Independent comparison executable, never linked into the editor.
//! The Python driver validates the trusted fixture dimensions and the complete output.
use cmedit::formats::image as ours;
use image::{DynamicImage, ImageFormat};
use std::{
    env,
    error::Error,
    fs,
    hint::black_box,
    io::{self, Write},
    path::Path,
    time::Instant,
};
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::{JpegDecoder, JpegScale};

#[cfg(feature = "heap")]
mod heap;
#[cfg(feature = "png-peers")]
mod png_probe;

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

enum Pixels {
    Editor(ours::Image),
    Image(DynamicImage),
    Raw(usize, usize, Vec<u8>),
}
impl Pixels {
    fn bytes(&self) -> (usize, usize, &[u8]) {
        match self {
            Self::Editor(i) => (i.width, i.height, i.pixels.as_flattened()),
            Self::Image(i) => (i.width() as usize, i.height() as usize, i.as_bytes()),
            Self::Raw(w, h, bytes) => (*w, *h, bytes),
        }
    }
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn decode(
    name: &str,
    path: &Path,
    source: Option<&[u8]>,
    format: ImageFormat,
    den: u8,
) -> Result<Pixels> {
    #[cfg(feature = "png-peers")]
    if matches!(name, "editor" | "png" | "png-native") {
        return png_probe::decode(name, path, source);
    }
    if name == "image" || name == "native" {
        let result = match source {
            Some(data) => image::load_from_memory_with_format(data, format)?,
            None => image::open(path)?,
        };
        return Ok(Pixels::Image(if name == "native" {
            result
        } else {
            DynamicImage::ImageRgba8(result.into_rgba8())
        }));
    }
    let owned;
    let bytes = match source {
        Some(data) => data,
        None => {
            owned = fs::read(path)?;
            &owned
        }
    };
    match name {
        "cmedit" => Ok(Pixels::Editor(if den == 1 {
            ours::read(bytes)?
        } else {
            ours::jpeg_scaled(bytes, den.into(), &|| false)?
        })),
        "zune" => {
            let mut options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
            if den > 1 {
                options = options.jpeg_set_scale(match den {
                    2 => JpegScale::Half,
                    4 => JpegScale::Quarter,
                    _ => return Err("unsupported scale".into()),
                });
            }
            let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
            let pixels = decoder.decode()?;
            let (w, h) = decoder.output_dimensions().ok_or("missing dimensions")?;
            Ok(Pixels::Raw(w, h, pixels))
        }
        "jpeg-decoder" => {
            let mut decoder = jpeg_decoder::Decoder::new(bytes);
            let pixels = decoder.decode()?;
            let info = decoder.info().ok_or("missing dimensions")?;
            let (w, h) = (u32::from(info.width), u32::from(info.height));
            let image = match info.pixel_format {
                jpeg_decoder::PixelFormat::RGB24 => DynamicImage::ImageRgb8(
                    image::RgbImage::from_raw(w, h, pixels).ok_or("invalid RGB length")?,
                ),
                jpeg_decoder::PixelFormat::L8 => DynamicImage::ImageLuma8(
                    image::GrayImage::from_raw(w, h, pixels).ok_or("invalid grayscale length")?,
                ),
                _ => return Err("unsupported benchmark format".into()),
            };
            Ok(Pixels::Image(DynamicImage::ImageRgba8(image.into_rgba8())))
        }
        _ => Err("unknown decoder".into()),
    }
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let name = args.next().ok_or("missing decoder")?;
    let file = args.next().ok_or("missing file")?;
    let mode = args.next().ok_or("missing mode")?;
    let den: u8 = args.next().ok_or("missing scale")?.parse()?;
    let path = Path::new(&file);
    let format = ImageFormat::from_path(path)?;
    if fs::metadata(path)?.len() > ours::MAX_FILE as u64 {
        return Err("file too large".into());
    }
    if den != 1 && (format != ImageFormat::Jpeg || !matches!(name.as_str(), "cmedit" | "zune")) {
        return Err("no reduced decode for this entry".into());
    }
    let source = match mode.as_str() {
        "file" => None,
        "bytes" => Some(fs::read(path)?),
        _ => return Err("unknown mode".into()),
    };
    #[cfg(feature = "heap")]
    let base = heap::start();
    let cpu = cpu_ns();
    let begin = Instant::now();
    let pixels = black_box(decode(&name, path, source.as_deref(), format, den)?);
    let elapsed = begin.elapsed().as_nanos();
    let cpu = cpu_ns() - cpu;
    #[cfg(feature = "heap")]
    heap::report(base);
    let (w, h, p) = pixels.bytes();
    eprintln!("width={w} height={h} wall_ns={elapsed} cpu_ns={cpu}");
    io::stdout().lock().write_all(p)?;
    Ok(())
}
