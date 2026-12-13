use super::{Image, Mask, Patch, Stop, check, expand, sample::Offset, solver::Solver};

impl Mask {
    pub(super) fn heal(
        &self,
        dest: &Image,
        source: &Image,
        offset: Option<Offset>,
        stop: Stop<'_>,
    ) -> Result<Patch, &'static str> {
        let r = self.rect;
        let area = expand(r, 1, 1, (dest.width, dest.height));
        let mut inside = vec![0; area.w * area.h];
        let mut count = 0;
        let mut data = Vec::with_capacity(self.coverage.len());
        for (j, row) in self.coverage.chunks_exact(r.w).enumerate() {
            check(stop)?;
            let start = (r.y + j) * dest.width + r.x;
            data.extend_from_slice(&dest.pixels[start..start + r.w]);
            let start = (r.y + j - area.y) * area.w + (r.x - area.x);
            for (i, &cov) in row.iter().enumerate() {
                if cov > 0 {
                    inside[start + i] = 1;
                    count += 1;
                }
            }
        }
        let mut out = Patch {
            x: r.x,
            y: r.y,
            width: r.w,
            data,
        };
        if count == 0 {
            return Ok(out);
        }
        if count == inside.len() && offset.is_none() {
            return Err(
                "the stroke covers the whole picture, so there is nothing around it to heal from",
            );
        }
        let offset = match offset {
            Some(d) => Some(d),
            None => self.spot_offset(source, stop)?,
        };
        // With no good patch, the guide is zero and the same solver smoothly
        // interpolates the colour of the unpainted surroundings.
        let mut solver = Solver::new(area.w, area.h, inside);
        for channel in 0..3 {
            let guide = |x, y| offset.map_or(0., |d| d.sample(source, x, y)[channel]);
            let boundary = |i: usize, j: usize| {
                let (x, y) = (area.x + i, area.y + j);
                dest.pixels[y * dest.width + x][channel] as f64 - guide(x, y)
            };
            let correction = solver.channel(boundary, stop)?;
            for (j, row) in out.data.chunks_exact_mut(r.w).enumerate() {
                check(stop)?;
                let y = j + r.y;
                let start = (y - area.y) * area.w + r.x - area.x;
                for (i, pixel) in row.iter_mut().enumerate() {
                    let cov = self.coverage[j * r.w + i];
                    if cov == 0 {
                        continue;
                    }
                    let v = (guide(r.x + i, y) + correction[start + i]).clamp(0., 255.);
                    // Only feather the very outer rim. A wider ramp would
                    // mix the original blemish back into a solved region.
                    let t = (cov as f64 * (16. / 255.)).min(1.);
                    pixel[channel] = ((1. - t) * pixel[channel] as f64 + t * v + 0.5) as u8;
                }
            }
        }
        Ok(out)
    }
}
