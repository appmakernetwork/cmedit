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

fn decode_modular(ih: &Header, f: &Frame, toc: &mut Toc<'_>, stop: Stop<'_>) -> Result<Surface> {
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
    for g in 0..nlf {
        gm.group(toc.at(1 + g)?, ih.depth, Group::lf(f, nlf, g), stop)?;
    }
    for &(pass, lo, hi) in &f.shifts {
        gm.groups(
            toc.pass(pass)?,
            ih.depth,
            |index| Group::pass(f, nlf, pass * groups, index, (lo, hi)),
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
    Ok(img)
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
            (decode_modular(&ih, &f, &mut toc, stop)?, [0., 1.])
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
