//! At 1/8 scale no vertical filter crosses an MCU row. A row starting
//! with a restart interval can therefore be decoded independently.
use super::{super::parallel, Frame, Image, Metadata, Output, Result, Scan};

struct Part<'a> {
    first: usize,
    end: usize,
    bytes: &'a [u8],
    image: Option<Image>,
}

// Keep at most one range per worker, even for a restart at every block.
// Leave unsupported layouts and damaged marker sequences to the usual
// decoder. Every range still goes through the checked entropy reader.
fn parts<'a>(
    input: &mut &'a [u8],
    scan: Scan<'_>,
    workers: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<Part<'a>>> {
    let data = *input;
    let mut parts = Vec::with_capacity(workers);
    let (mut first, mut start, mut index, mut interval) = (0, 0, 0, 0);
    let intervals = (scan.cols * scan.rows).div_ceil(scan.restart);
    let mut next = 1;
    let mut poll = 0;
    while index < data.len() {
        if index >= poll {
            if stop() {
                return Err("Image decoding cancelled");
            }
            poll = index + 65536;
        }
        if data[index] != 255 {
            index += 1;
            continue;
        }
        let marker = index;
        while data.get(index) == Some(&255) {
            index += 1;
            if index >= poll {
                if stop() {
                    return Err("Image decoding cancelled");
                }
                poll = index + 65536;
            }
        }
        let Some(&code) = data.get(index) else { break };
        index += 1;
        if code == 0 {
            continue;
        }
        if code == 0xd9 && interval + 1 == intervals && first > 0 {
            parts.push(Part {
                first,
                end: scan.rows,
                bytes: &data[start..marker],
                image: None,
            });
            *input = &data[marker..];
            return Ok(parts);
        }
        if code != 0xd0 + (interval % 8) as u8 || interval + 1 >= intervals {
            break;
        }
        interval += 1;
        let units = interval * scan.restart;
        let row = units / scan.cols;
        if units.is_multiple_of(scan.cols) && next < workers && row >= next * scan.rows / workers {
            parts.push(Part {
                first,
                end: row,
                bytes: &data[start..marker],
                image: None,
            });
            first = row;
            start = index;
            // A single legal cut can cover several desired split points.
            while next < workers && row >= next * scan.rows / workers {
                next += 1;
            }
        }
    }
    Ok(vec![])
}

pub(super) fn decode(
    frame: &Frame,
    meta: Metadata,
    scan: Scan<'_>,
    data: &mut &[u8],
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Option<Image>> {
    let large = frame.width * frame.height >= 2_000_000;
    #[cfg(test)]
    let large = large || parallel::OVERRIDE.get().is_some();
    if !large
        || scan.restart == 0
        || scan.rows < 2
        || (frame.parts.len() == 1 && (frame.h, frame.v) != (1, 1))
    {
        return Ok(None);
    }
    let workers = parallel::cores().min(scan.rows).min(4);
    if workers < 2 {
        return Ok(None);
    }
    let mut jobs = parts(data, scan, workers, stop)?;
    if jobs.len() < 2 {
        return Ok(None);
    }
    parallel::run(jobs.iter_mut(), true, |part| {
        let top = part.first * 8 * frame.v;
        let height = (part.end * 8 * frame.v).min(frame.height) - top;
        let mut local = Frame {
            width: frame.width,
            height,
            h: frame.h,
            v: frame.v,
            den: frame.den,
            parts: frame.parts.clone(),
            progressive: false,
            work: 0,
            streamed: None,
        };
        local.prepare(true)?;
        let out = Output::new(&local, meta);
        let mut bytes = part.bytes;
        local.decode_units(
            Scan {
                rows: part.end - part.first,
                ..scan
            },
            part.first * scan.cols,
            &mut bytes,
            Some(out),
            stop,
        )?;
        if !bytes.is_empty() {
            return Err("Extra data before JPEG restart");
        }
        part.image = local.streamed;
        Ok(())
    })?;
    // Local rectangles already have the correct EXIF orientation. A turn
    // changes horizontal strips to columns. Reverse the stacking direction
    // for orientations which mirror the original vertical coordinate.
    if matches!(meta.orientation, 3 | 4 | 6 | 7) {
        jobs.reverse();
    }
    let mut out = Output::new(frame, meta).image;
    if meta.orientation < 5 {
        let mut dst = out.pixels.as_mut_slice();
        for job in &jobs {
            let block = &job.image.as_ref().unwrap().pixels;
            let (head, tail) = dst.split_at_mut(block.len());
            head.copy_from_slice(block);
            dst = tail;
        }
    } else {
        let mut x = 0;
        for job in &jobs {
            let img = job.image.as_ref().unwrap();
            for (dst, row) in out
                .pixels
                .chunks_exact_mut(out.width)
                .zip(img.pixels.chunks_exact(img.width))
            {
                dst[x..x + img.width].copy_from_slice(row);
            }
            x += img.width;
        }
    }
    #[cfg(test)]
    super::super::original_bands::STREAMED.set(true);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::super::{
        super::original_bands::{STREAMED, with_cores},
        scaled,
    };

    #[test]
    fn partial_mcu_rows_and_wrong_restart_numbers() {
        let mut bytes = include_bytes!("../../../../tests/fixtures/thumb/dri420.jpg").to_vec();
        let sof = bytes.windows(2).position(|m| m == [255, 192]).unwrap();
        // Trim the last row and column without changing the MCU count.
        bytes[sof + 5..sof + 9].copy_from_slice(&[0, 69, 0, 83]);
        let decode = |bytes: &[u8], workers| {
            STREAMED.set(false);
            with_cores(workers, || scaled(bytes, 8, &|| false))
        };
        let one = decode(&bytes, 1).unwrap();
        let many = decode(&bytes, 4).unwrap();
        assert!(STREAMED.get());
        assert_eq!((many.width, many.height), (11, 9));
        assert_eq!(one.pixels, many.pixels);
        let rst = bytes.windows(2).position(|m| m == [255, 208]).unwrap();
        bytes[rst + 1] += 1;
        assert_eq!(decode(&bytes, 4).err(), Some("Wrong JPEG restart marker"));
        assert!(!STREAMED.get());
    }
}
