//! JPEG XL codestream and container decoder. A displayed image may require
//! several earlier reference or low-frequency frames.
use super::{Image, Result, area, prefix::Bits};
mod bits;
mod entropy;
mod filter;
mod header;
mod modular;
mod noise;
use super::parallel;
mod spline;
#[allow(clippy::excessive_precision, clippy::approx_constant)]
mod tables;
mod vardct;
use entropy::Code;
pub(super) use header::sniff;
use header::{Frame, Header, Toc};
use modular::{Channel, Global, Group, Info};
type Stop<'a> = &'a (dyn Fn() -> bool + Sync);
fn check(stop: Stop<'_>) -> Result<()> {
    if stop() {
        Err("Image decoding cancelled")
    } else {
        Ok(())
    }
}
fn scale(depth: usize) -> f32 {
    1. / ((1u64 << depth) - 1) as f32
}
fn lf_scale(b: &mut Bits<'_>) -> Result<[f32; 3]> {
    if b.flag()? {
        Ok([1. / 32., 1. / 4., 1. / 2.])
    } else {
        Ok([b.half()?, b.half()?, b.half()?])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Domain {
    Encoded,
    Xyb,
    Ycbcr,
}
struct Surface {
    w: usize,
    h: usize,
    stride: usize,
    colour: Vec<Vec<f32>>,
    extra: Vec<Vec<f32>>,
    domain: Domain,
}

fn sample_layout(ih: &Header, f: &Frame) -> Vec<Info> {
    let (w, h) = f.dims();
    ih.extra
        .iter()
        .zip(&f.ec_up)
        .map(|(e, u)| {
            let shift = (u.trailing_zeros() as usize + e.shift)
                .saturating_sub(f.up.trailing_zeros() as usize);
            Info {
                w: w.div_ceil(1 << shift),
                h: h.div_ceil(1 << shift),
                sx: shift as i32,
                sy: shift as i32,
            }
        })
        .collect()
}

fn extras(
    ih: &Header,
    ch: Vec<Channel>,
    stop: Stop<'_>,
    w: usize,
    h: usize,
    stride: usize,
) -> Result<Vec<Vec<f32>>> {
    if ch.len() != ih.extra.len() {
        return Err("JPEG XL extra channel mismatch");
    }
    let mut planes = Vec::new();
    for (channel, ec) in ch.into_iter().zip(&ih.extra) {
        let k = scale(ec.depth);
        let info = channel.info;
        if info.w == 0 || info.h == 0 || info.sx != info.sy || !(0..=11).contains(&info.sx) {
            return Err("JPEG XL invalid extra channel");
        }
        let values: Vec<_> = channel.pixels.into_iter().map(|v| v as f32 * k).collect();
        let (mut values, width) =
            filter::enlarge(ih, values, (info.w, info.h, info.w), info.sx as usize, stop)?;
        if width < w || values.len() / width < h {
            return Err("JPEG XL short extra channel");
        }
        if width != stride {
            if width < stride {
                values.resize(stride * h, 0.);
                for y in (1..h).rev() {
                    values.copy_within(y * width..y * width + w, y * stride);
                }
            } else {
                for y in 1..h {
                    values.copy_within(y * width..y * width + w, y * stride);
                }
                values.truncate(stride * h);
            }
        }
        planes.push(values);
    }
    Ok(planes)
}

enum Modular {
    Pixels(Image),
    Layers(Surface),
}

fn decode_modular(ih: &Header, f: &Frame, toc: &mut Toc<'_>, stop: Stop<'_>) -> Result<Modular> {
    if f.ycbcr {
        return Err("JPEG XL modular YCbCr is unsupported");
    }
    let (w, h) = f.dims();
    let count = if ih.grey && !ih.xyb { 1 } else { 3 };
    let mut layout = vec![Info::new(w, h); count];
    layout.extend(sample_layout(ih, f));
    let b = toc.at(0)?;
    let quant = lf_scale(b)?;
    let mut gm = Global::read(b, f, &layout, stop)?;
    let (nlf, groups) = (toc.lf, toc.groups);
    // Pointwise colour transforms on a final 8-bit canvas need no
    // full-size channel planes. Every sample belongs to pass zero, so the
    // low-frequency groups contain no channels. Each local transform and
    // entropy stream is still checked by the ordinary group reader.
    if !ih.xyb
        && ih.depth == 8
        && ih.orientation == 1
        && ih.extra.len() <= 1
        && ih
            .extra
            .iter()
            .all(|e| e.kind == 0 && e.depth == 8 && e.shift == 0)
        && f.last
        && f.kind == 0
        && f.flags == 0
        && f.up == 1
        && (f.x, f.y, w, h) == (0, 0, ih.w, ih.h)
        && f.blend.iter().all(|b| b.mode == 0)
        && f.shifts == [(0, 0, 3)]
        && f.ec_up.iter().all(|&u| u == 1)
        && gm.independent()
    {
        let mut out = Image::new(w, h, "JPEG XL")?;
        gm.groups(
            toc.pass(0)?,
            ih.depth,
            |index| Group::pass(f, nlf, 0, index, (0, 3)),
            Some(&mut out),
            stop,
        )?;
        return Ok(Modular::Pixels(out));
    }
    for g in 0..nlf {
        gm.group(toc.at(1 + g)?, ih.depth, Group::lf(f, nlf, g), stop)?;
    }
    for &(pass, lo, hi) in &f.shifts {
        gm.groups(
            toc.pass(pass)?,
            ih.depth,
            |index| Group::pass(f, nlf, pass * groups, index, (lo, hi)),
            None,
            stop,
        )?;
    }
    let mut channels = gm.finish(ih.depth, stop)?;
    if channels.len() != layout.len()
        || channels
            .iter()
            .zip(layout)
            .any(|(c, i)| c.info.w != i.w || c.info.h != i.h)
    {
        return Err("JPEG XL channel size mismatch");
    }
    let extra = extras(ih, channels.split_off(count), stop, w, h, w)?;
    let domain = if ih.xyb { Domain::Xyb } else { Domain::Encoded };
    if ih.xyb {
        channels.swap(0, 1);
        let (_, yb) = channels.split_at_mut(1);
        let (ys, bs) = yb.split_at_mut(1);
        for (v, &y) in bs[0].pixels.iter_mut().zip(&ys[0].pixels) {
            *v = v.wrapping_add(y)
        }
    }
    let colour = channels
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let k = if ih.xyb {
                quant[i] / 128.
            } else {
                scale(ih.depth)
            };
            c.pixels.into_iter().map(|v| v as f32 * k).collect()
        })
        .collect();
    let mut img = Surface {
        w,
        h,
        stride: w,
        colour,
        extra,
        domain,
    };
    if ih.xyb {
        filter::restore(&mut img, f, filter::Strength::Uniform(f.mod_sigma), stop)?;
    }
    Ok(Modular::Layers(img))
}

pub(super) fn read(bytes: &[u8], stop: Stop<'_>) -> Result<Image> {
    let stream = header::codestream(bytes)?;
    let mut b = Bits::new(&stream);
    let ih = Header::read(&mut b)?;

    let mut refs = layers::References::default();
    let mut work = 256usize * 1024 * 1024;
    for _ in 0..256 {
        check(stop)?;
        let f = Frame::read(&mut b, &ih)?;
        let mut toc = Toc::read(&mut b, &f)?;
        let shown = f.normal() && (f.last || f.duration != 0);
        let save = !f.last && (f.duration == 0 || f.slot != 0) && f.kind != 1;
        if !shown && !save && f.kind != 1 {
            continue;
        }
        let (w, h) = f.dims();
        work = work
            .checked_sub(w * h)
            .ok_or("JPEG XL cumulative frame work limit")?;
        if refs.storage() + (3 + ih.extra.len()) * w * h > 96 * 1024 * 1024 {
            return Err("JPEG XL reference storage limit");
        }
        let patches = layers::patches(toc.at(0)?, &ih, &f)?;
        let splines = if f.flags & 16 != 0 {
            Some(spline::Splines::read(toc.at(0)?, &f, stop)?)
        } else {
            None
        };
        let noise = if f.flags & 1 != 0 {
            Some(noise::Noise::read(toc.at(0)?)?)
        } else {
            None
        };
        let (mut img, base) = if f.modular {
            match decode_modular(&ih, &f, &mut toc, stop)? {
                Modular::Pixels(image) => return Ok(image),
                Modular::Layers(surface) => (surface, [0., 1.]),
            }
        } else {
            let lf = if f.flags & 32 != 0 {
                Some(
                    refs.low
                        .get(f.level)
                        .and_then(Option::as_ref)
                        .ok_or("JPEG XL missing low-frequency reference")?,
                )
            } else {
                None
            };
            vardct::decode(&ih, &f, &mut toc, lf, stop)?
        };
        img.apply_patches(&ih, &refs, patches, stop)?;
        if let Some(paths) = splines {
            paths.paint(&f, &mut img, base, stop)?;
        }
        filter::upscale(&ih, &f, &mut img, stop)?;
        if let Some(grain) = noise {
            let seed = ((shown as u64) << 32)
                + (refs.invisible + usize::from(f.normal() && !shown)) as u64;
            grain.apply(&f, &mut img, seed, base, stop)?;
        }
        if f.kind == 1 {
            refs.low[f.level - 1] = Some(img);
            continue;
        }
        if f.normal() {
            img = img.blend(&ih, &f, &refs, save, stop)?;
        }
        if shown {
            return render::image(&ih, img, stop);
        }
        if f.normal() {
            refs.invisible += 1
        }
        if save {
            refs.frames[f.slot] = Some(img)
        }
    }
    Err("JPEG XL frame count exceeds limit")
}
mod layers;
mod render;

#[cfg(test)]
#[path = "../../../../tests/original/jxl_filters.rs"]
pub(super) mod original_filters;

#[cfg(test)]
mod tests {
    use super::*;

    // cjxl -d 0 -e 7 -g 0 -C 6 --patches=0, using the RGBA pattern
    // below. Four 128-pixel groups, with both dimensions ending mid-tile.
    const TILES: &[u8] = include_bytes!("../../../../tests/fixtures/images/tiles.jxl");

    #[test]
    fn modular_tiles_match_the_source_and_full_surface_on_one_and_four_cores() {
        let mut bits = Bits::new(TILES);
        let mut header = Header::read(&mut bits).unwrap();
        let frame = Frame::read(&mut bits, &header).unwrap();
        let mut toc = Toc::read(&mut bits, &frame).unwrap();
        assert_eq!(toc.groups, 4);
        // A pending orientation forces construction of full planes.
        header.orientation = 2;
        let Modular::Layers(surface) =
            decode_modular(&header, &frame, &mut toc, &|| false).unwrap()
        else {
            panic!()
        };
        header.orientation = 1;
        let full = render::image(&header, surface, &|| false).unwrap();
        assert_eq!((full.width, full.height), (131, 133));
        for (i, p) in full.pixels.iter().enumerate() {
            let (x, y) = (i % 131, i / 131);
            assert_eq!(
                *p,
                [
                    x as u8,
                    y as u8,
                    (3 * x + 7 * y) as u8,
                    255 - (x / 16 + y / 16) as u8
                ]
            );
        }
        for cores in [1, 4] {
            parallel::OVERRIDE.set(Some(cores));
            let mut bits = Bits::new(TILES);
            let h = Header::read(&mut bits).unwrap();
            let f = Frame::read(&mut bits, &h).unwrap();
            let mut table = Toc::read(&mut bits, &f).unwrap();
            let Modular::Pixels(image) = decode_modular(&h, &f, &mut table, &|| false).unwrap()
            else {
                panic!()
            };
            assert_eq!(image.pixels, full.pixels);
            assert!(read(&TILES[..TILES.len() - 1], &|| false).is_err());
            let calls = std::sync::atomic::AtomicUsize::new(0);
            assert_eq!(
                read(TILES, &|| calls
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    >= 24)
                .unwrap_err(),
                "Image decoding cancelled"
            );
            parallel::OVERRIDE.set(None);
        }
    }
}
