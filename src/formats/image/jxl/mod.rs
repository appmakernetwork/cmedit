//! JPEG XL codestream and container decoder. A displayed image may require
//! several earlier reference or low-frequency frames.
use super::{Image, Result, area, prefix::Bits};
mod bits;
mod entropy;
mod header;
mod modular;
mod tables;
use entropy::Code;
pub(super) use header::sniff;
use header::{Frame, Header, Toc};
use modular::{Channel, Global, Group, Info};
type Stop<'a> = &'a dyn Fn() -> bool;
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
        if channel.info.w != w || channel.info.h != h {
            return Err("JPEG XL extra channel subsampling");
        }
        let mut values: Vec<_> = channel.pixels.into_iter().map(|v| v as f32 * k).collect();
        if stride > w {
            values.resize(stride * h, 0.);
            for y in (1..h).rev() {
                values.copy_within(y * w..(y + 1) * w, y * stride);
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
        for g in 0..groups {
            let b = toc.at(2 + nlf + pass * groups + g)?;
            gm.group(
                b,
                ih.depth,
                Group::pass(f, nlf, pass * groups, g, (lo, hi)),
                stop,
            )?;
        }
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
    let extra = extras(ih, channels.split_off(count), w, h, w)?;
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
    Ok(Surface {
        w,
        h,
        stride: w,
        colour,
        extra,
        domain,
    })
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
        if f.flags & 17 != 0 {
            return Err("JPEG XL spline or noise feature");
        }
        if !f.modular {
            return Err("JPEG XL VarDCT frame");
        }
        let mut img = decode_modular(&ih, &f, &mut toc, stop)?;
        img.apply_patches(&ih, &refs, patches, stop)?;
        if f.up != 1 {
            return Err("JPEG XL upsampling");
        }
        if f.kind == 1 {
            refs.low[f.level - 1] = Some(img);
            continue;
        }
        if f.normal() {
            img = img.blend(&ih, &f, &refs, save, stop)?;
        }
        if shown {
            return render::image(&ih, &img, stop);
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
