//! Decode one sequential scan on several cores. Huffman codes are not
//! aligned to anything, but a walk started at an arbitrary byte soon falls
//! into step with the true one. First survey equal parts of the scan by
//! code lengths alone. Then continue each part into the next until both
//! have started an MCU at the same bit, which fixes the block number and
//! DC levels of everything after it. Bands of rows can then be read with
//! full checks, transformed and coloured on any thread, holding only a
//! few rows of samples. Restart markers give the same positions directly.
//!
//! The survey is only a guide. Every block is read again by the band which
//! owns it, starting from a state that equals the serial decoder's. On any
//! doubt or damage return None, so the serial path alone decides which
//! error a file reports.
use super::{
    super::parallel,
    Frame, Result, Scan,
    bands::{self, Raster, Stop, check},
    entropy::{Band, Bits, Huff, Lengths},
};
use std::ptr;

/// Positions kept at the start of each part. A part that has not fallen
/// into step after this many MCUs is not worth waiting for.
const SETTLE: usize = 2048;
/// Distance between resumption points, and the longest walk from one.
const STEP: usize = 32;
const REACH: usize = SETTLE + 2 * STEP;
/// Attempts to start one part after an invalid code.
const TRIES: usize = 4096;

#[derive(Clone, Copy, Default)]
pub(super) struct Point {
    unit: usize,
    mark: usize,
    pred: [i32; 4],
}

struct Context<'a> {
    scan: Scan<'a>,
    lengths: Vec<Lengths>,
    /// Blocks per MCU of each component in scan order.
    units: Vec<usize>,
    /// The entropy coded data, up to the next marker other than a restart.
    data: &'a [u8],
}

/// Walks whole MCUs. `unit` counts from the start of the scan.
struct Walk<'a> {
    bits: Bits<'a>,
    pred: [i32; 4],
    eob: usize,
    unit: usize,
}

impl<'a> Walk<'a> {
    fn at(context: &Context<'a>, point: Point) -> Result<Self> {
        Ok(Self {
            bits: Bits::at(context.data, point.mark)?,
            pred: point.pred,
            eob: 0,
            unit: point.unit,
        })
    }
    fn point(&self, context: &Context<'_>) -> Point {
        Point {
            unit: self.unit,
            mark: self.bits.mark(context.data),
            pred: self.pred,
        }
    }
    fn pass(&mut self, context: &Context<'_>) -> Result<()> {
        for ((&(id, dc, ac), lengths), &n) in context
            .scan
            .order
            .iter()
            .zip(&context.lengths)
            .zip(&context.units)
        {
            for _ in 0..n {
                Band::dc(&mut self.bits, &mut self.pred[id], dc)?;
                Band::pass(&mut self.bits, &mut self.eob, ac, lengths)?;
            }
        }
        // A run of blocks past its MCU would be part of the state. Those
        // never occur in ordinary sequential files.
        if self.eob != 0 {
            return Err("Unsettled JPEG scan");
        }
        self.advance(context)
    }
    /// Count an MCU and read the restart marker after it, if any.
    fn advance(&mut self, context: &Context<'_>) -> Result<()> {
        self.unit += 1;
        let Scan {
            restart,
            cols,
            rows,
            ..
        } = context.scan;
        if restart != 0 && self.unit.is_multiple_of(restart) && self.unit < cols * rows {
            self.bits.restart(self.unit / restart - 1)?;
            self.pred = [0; 4];
            self.eob = 0;
        }
        Ok(())
    }
    /// Read a row of MCUs into the sample ring. Components that are not
    /// wanted are only walked over.
    fn row(
        &mut self,
        context: &Context<'_>,
        frame: &mut Frame,
        row: usize,
        wanted: [bool; 4],
    ) -> Result<()> {
        let several = context.scan.order.len() > 1;
        for col in 0..context.scan.cols {
            for (&(id, dc, ac), lengths) in context.scan.order.iter().zip(&context.lengths) {
                let c = &mut frame.parts[id];
                let (nx, ny) = if several { (c.h, c.v) } else { (1, 1) };
                for i in 0..nx * ny {
                    let index = (row * ny + i / nx) * c.cols + col * nx + i % nx;
                    if wanted[id] {
                        c.decode(
                            index,
                            &mut self.bits,
                            &mut self.pred[id],
                            &mut self.eob,
                            dc,
                            ac,
                            Some(lengths),
                        )?;
                    } else {
                        Band::dc(&mut self.bits, &mut self.pred[id], dc)?;
                        Band::pass(&mut self.bits, &mut self.eob, ac, lengths)?;
                    }
                }
            }
            self.advance(context)?;
        }
        Ok(())
    }
}

/// Find the end of the scan, and with restart markers the start of the
/// interval holding each of the ascending MCU numbers in `wanted`.
pub(super) fn boundaries(
    data: &[u8],
    restart: usize,
    units: usize,
    wanted: &[usize],
    stop: &dyn Fn() -> bool,
) -> Result<Option<(usize, Vec<Point>)>> {
    let mut points = vec![];
    let mut interval = 0;
    let mut start = 0;
    let mut pos = 0;
    let mut poll = 0;
    loop {
        if pos >= poll {
            check(stop)?;
            poll = pos + 65536;
        }
        // Skip words without a 0xff byte.
        while let Some(chunk) = data[pos..].first_chunk::<8>()
            && let word = u64::from_ne_bytes(*chunk)
            && (!word).wrapping_sub(0x0101_0101_0101_0101) & word & 0x8080_8080_8080_8080 == 0
            && pos < poll
        {
            pos += 8;
        }
        match data.get(pos..pos + 2) {
            None => return Ok(None),
            Some([255, 0]) => pos += 2,
            Some([255, marker]) => {
                while restart != 0
                    && wanted
                        .get(points.len())
                        .is_some_and(|&unit| unit / restart == interval)
                {
                    points.push(Point {
                        unit: interval * restart,
                        mark: start * 8,
                        pred: [0; 4],
                    });
                }
                // Fill bytes before a marker are left to the serial path.
                if *marker != 0xd0 + (interval % 8) as u8
                    || restart == 0
                    || (interval + 1) * restart >= units
                {
                    return Ok(Some((pos, points)));
                }
                interval += 1;
                pos += 2;
                start = pos;
            }
            Some(_) => pos += 1,
        }
    }
}

struct Part<'a> {
    from: usize,
    to: usize,
    /// Positions of the first MCUs in the part.
    marks: Vec<u32>,
    points: Vec<Point>,
    /// The state at the first MCU to start at or after `to`.
    walk: Option<Walk<'a>>,
}

impl<'a> Part<'a> {
    /// Walk from the first byte until the end. Count MCUs from zero.
    fn survey(&mut self, context: &Context<'a>, stop: &dyn Fn() -> bool) -> Result<()> {
        let limit = context.scan.cols * context.scan.rows;
        let mut mark = self.from * 8;
        let mut polls = 0;
        for _ in 0..TRIES {
            self.marks.clear();
            self.points.clear();
            let mut walk = Walk::at(
                context,
                Point {
                    mark,
                    ..Point::default()
                },
            )?;
            loop {
                if polls % 512 == 0 {
                    check(stop)?;
                }
                polls += 1;
                let point = walk.point(context);
                mark = point.mark;
                if mark >= self.to * 8 {
                    self.walk = Some(walk);
                    return Ok(());
                }
                if walk.unit < SETTLE {
                    self.marks.push(mark as u32);
                }
                if walk.unit.is_multiple_of(STEP) {
                    self.points.push(point);
                }
                if walk.unit > limit {
                    return Err("Unsettled JPEG scan");
                }
                if walk.pass(context).is_err() {
                    break;
                }
            }
            // The last part ends in padding, where a walk must fail.
            if self.to == context.data.len() && mark / 8 + 16 >= self.to {
                return Ok(());
            }
            // Only a true start may be trusted to be valid.
            if self.from == 0 {
                break;
            }
            mark = (mark / 8 + 1) * 8;
            if context.data.get(mark / 8 - 1..=mark / 8) == Some(&[255, 0]) {
                mark += 8;
            }
        }
        Err("Unsettled JPEG scan")
    }
}

/// Survey the scan in parallel and return resumption points in order, each
/// with the state of the serial decoder.
fn survey(context: &Context<'_>, workers: usize, stop: Stop<'_>) -> Result<Vec<Point>> {
    let data = context.data;
    let mut parts: Vec<_> = (0..workers)
        .map(|i| {
            let cut = |i| {
                let at = data.len() * i / workers;
                // Never start on the zero of an escaped 0xff.
                at + usize::from(at > 0 && data[at - 1] == 255)
            };
            Part {
                from: cut(i),
                to: if i + 1 == workers {
                    data.len()
                } else {
                    cut(i + 1)
                },
                marks: vec![],
                points: vec![],
                walk: None,
            }
        })
        .collect();
    bands::crew(
        parts.iter_mut(),
        true,
        stop,
        || Ok(()),
        |part, _, stop| part.survey(context, stop),
    )?;
    let mut points = std::mem::take(&mut parts[0].points);
    let mut walk = parts[0].walk.take();
    for part in &mut parts[1..] {
        check(stop.here)?;
        let mut w = walk.take().ok_or("Unsettled JPEG scan")?;
        // Both lists of positions only increase.
        let mut j = 0;
        let mut steps = 0;
        let same = loop {
            let here = w.point(context);
            while part.marks.get(j).is_some_and(|&m| (m as usize) < here.mark) {
                j += 1;
            }
            match part.marks.get(j) {
                Some(&m) if m as usize == here.mark => break here,
                None => return Err("Unsettled JPEG scan"),
                _ => (),
            }
            steps += 1;
            if steps > SETTLE {
                return Err("Unsettled JPEG scan");
            }
            w.pass(context)?;
        };
        // From MCU j of this part on, its count is short by a constant and
        // so is every DC level. Find the level it had there.
        let near = *part
            .points
            .iter()
            .rfind(|p| p.unit <= j)
            .ok_or("Unsettled JPEG scan")?;
        let mut local = Walk::at(context, near)?;
        while local.unit < j {
            local.pass(context)?;
        }
        if local.point(context).mark != same.mark {
            return Err("Unsettled JPEG scan");
        }
        let mut delta = [0; 4];
        for ((d, a), b) in delta.iter_mut().zip(same.pred).zip(local.pred) {
            *d = a.checked_sub(b).ok_or("JPEG DC overflow")?;
        }
        let shift = |unit: usize, pred: &mut [i32; 4]| -> Result<usize> {
            for (p, d) in pred.iter_mut().zip(delta) {
                *p = p.checked_add(d).ok_or("JPEG DC overflow")?;
            }
            Ok(unit - j + same.unit)
        };
        points.push(same);
        for mut p in part.points.drain(..).filter(|p| p.unit > j) {
            p.unit = shift(p.unit, &mut p.pred)?;
            points.push(p);
        }
        if let Some(mut w) = part.walk.take() {
            w.unit = shift(w.unit, &mut w.pred)?;
            walk = Some(w);
        }
    }
    Ok(points)
}

/// A scan divided into bands of rows, each with a nearby starting state.
pub(super) struct Plan<'a> {
    context: Context<'a>,
    starts: Vec<Point>,
    ring: Frame,
    rows: usize,
}

/// Turn every failure except cancellation into a reason to decode serially.
fn settled<T>(result: Result<T>) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(bands::CANCELLED) => Err(bands::CANCELLED),
        Err(_) => Ok(None),
    }
}

pub(super) fn plan<'a>(
    frame: &Frame,
    scan: Scan<'a>,
    input: &'a [u8],
    stop: Stop<'_>,
) -> Result<Option<Plan<'a>>> {
    let (large, least) = (frame.width * frame.height >= 512 * 1024, 65536);
    #[cfg(test)]
    let (large, least) = match parallel::OVERRIDE.get() {
        Some(_) => (true, 4096),
        None => (large, least),
    };
    if !large || scan.recover || scan.rows < 2 {
        return Ok(None);
    }
    // With the same tables for every component nothing tells a walk that it
    // is out of phase with the MCUs, so most parts would never settle.
    let (_, dc, ac) = scan.order[0];
    let alike = |&(_, a, b): &(usize, &Huff, &Huff)| ptr::eq(a, dc) && ptr::eq(b, ac);
    if scan.restart == 0 && scan.order.len() > 1 && scan.order.iter().all(alike) {
        return Ok(None);
    }
    // Two cores gain nothing from a survey at the scales where the serial
    // reader can already overlap with the transform.
    let few = if scan.restart == 0 && frame.den != 8 {
        3
    } else {
        2
    };
    let workers = parallel::cores();
    if workers < few {
        return Ok(None);
    }
    let Some(ring) = settled(frame.ring())? else {
        return Ok(None);
    };
    if ring.samples() > bands::RING {
        return Ok(None);
    }
    let halo = usize::from(ring.halo().contains(&true));
    let rows = scan.rows.div_ceil(4 * workers).max(2);
    let wanted: Vec<_> = (0..scan.rows)
        .step_by(rows)
        .map(|top| top.saturating_sub(halo) * scan.cols)
        .collect();
    let units = scan.cols * scan.rows;
    let Some((end, mut starts)) = boundaries(input, scan.restart, units, &wanted, stop.here)?
    else {
        return Ok(None);
    };
    if scan.restart == 0 && end < least {
        return Ok(None);
    }
    let context = Context {
        lengths: scan
            .order
            .iter()
            .map(|&(_, _, ac)| Lengths::new(ac))
            .collect(),
        units: scan
            .order
            .iter()
            .map(|&(id, _, _)| frame.parts[id].h * frame.parts[id].v)
            .collect(),
        data: &input[..end],
        scan,
    };
    if scan.restart == 0 {
        let Some(points) = settled(survey(&context, workers, stop))? else {
            return Ok(None);
        };
        starts = wanted
            .iter()
            .map_while(|&unit| {
                let next = points.partition_point(|p| p.unit <= unit);
                points.get(next.checked_sub(1)?).copied()
            })
            .collect();
    }
    let near = |(a, b): (&Point, &usize)| b - a.unit <= REACH;
    if starts.len() != wanted.len() || !starts.iter().zip(&wanted).all(near) {
        return Ok(None);
    }
    Ok(Some(Plan {
        context,
        starts,
        ring,
        rows,
    }))
}

impl Plan<'_> {
    /// Decode into the raster and return the length of the scan. Without
    /// a result the raster may be partly written.
    pub fn paint<T: Copy + Default + Send, L: FnMut(&Frame, usize, &mut [T])>(
        self,
        raster: Raster<'_, T>,
        stop: Stop<'_>,
        line: impl Fn() -> L + Sync,
    ) -> Result<Option<usize>> {
        let Self {
            context,
            starts,
            ring,
            rows,
        } = self;
        let (cols, count) = (context.scan.cols, context.scan.rows);
        let orientation = raster.orientation;
        let halo = ring.halo();
        let lead = usize::from(halo.contains(&true));
        let step = ring.v * (8 / ring.den);
        let bands = raster.bands(count, rows, step);
        let result = bands::crew(
            bands.zip(starts),
            true,
            stop,
            || Ok((ring.ring()?, line())),
            |(band, start), (local, line), stop| {
                let mut walk = Walk::at(&context, start)?;
                while walk.unit < band.top.saturating_sub(lead) * cols {
                    walk.pass(&context)?;
                }
                let last = band.end == count;
                let load = |frame: &mut Frame, row, owned| {
                    check(stop)?;
                    walk.row(&context, frame, row, if owned { [true; 4] } else { halo })
                };
                band.paint(local, orientation, count, load, line)?;
                if last && !walk.bits.finish()?.is_empty() {
                    return Err("Extra JPEG scan data");
                }
                Ok(())
            },
        );
        let done = settled(result)?;
        #[cfg(test)]
        if done.is_some() {
            super::super::original_bands::STREAMED.set(true);
        }
        Ok(done.map(|()| context.data.len()))
    }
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
        let decode = |bytes: &[u8], workers, den| {
            STREAMED.set(false);
            with_cores(workers, || scaled(bytes, den, &|| false))
        };
        for den in [1, 2, 4, 8] {
            let one = decode(&bytes, 1, den).unwrap();
            let many = decode(&bytes, 4, den).unwrap();
            assert!(STREAMED.get());
            assert_eq!(
                (many.width, many.height),
                (83usize.div_ceil(den), 69usize.div_ceil(den))
            );
            assert_eq!(one.pixels, many.pixels);
        }
        let rst = bytes.windows(2).position(|m| m == [255, 208]).unwrap();
        bytes[rst + 1] += 1;
        assert_eq!(
            decode(&bytes, 4, 8).err(),
            Some("Wrong JPEG restart marker")
        );
        assert!(!STREAMED.get());
    }
}
