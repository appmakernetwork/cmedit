//! Scan conversion shared by scene layers, isolated row bands and glyphs.
use super::{
    Blend, Budget, Edge, Ink, MAX_CUTS, Matrix, Pen, Pixel, Point, Prepared, Rows, Rule, SAMPLES,
    Scan, area, gradient::Ramp, stamp, stroke,
};

#[derive(Default)]
pub(super) struct Sweep {
    active: Vec<u32>,
    cross: Crossings,
    row: Vec<f32>,
    ramp: Ramp,
}
// Convert each crossing once instead of doing the sign adjustment on
// every comparison. This is the order of f32::total_cmp. Applying the
// same operation after the sort recovers the original bits.
pub(super) fn ordered_bits(x: i32) -> i32 {
    x ^ ((x >> 31) & i32::MAX)
}

impl Edge {
    #[inline]
    fn crossing(&self, middle: f64, id: u32) -> i64 {
        let x = self.x + (middle - f64::from(self.first)) * self.slope;
        let key = ordered_bits((x as f32).to_bits() as i32);
        ((key as i64) << 32) | i64::from(id)
    }
}

impl Scan {
    pub(super) fn outline(
        &mut self,
        contours: &[crate::vector::Contour],
        m: Matrix,
        pen: Option<&Pen>,
        height: usize,
        limit: usize,
    ) -> Option<()> {
        self.edges.clear();
        if let Some(pen) = pen {
            stroke::expand_limited(contours, m, pen, limit, |a, b| self.edge(a, b, height))?;
        } else {
            for contour in contours {
                if let Some(last) = contour.points.last() {
                    let mut a = m.map(*last);
                    for &v in &contour.points {
                        let b = m.map(v);
                        self.edge(a, b, height);
                        a = b;
                    }
                }
            }
        }
        Some(())
    }
    pub(super) fn edge(&mut self, mut a: Point, mut b: Point, h: usize) {
        if a.y == b.y || !a.valid() || !b.valid() {
            return;
        }
        let winding = if a.y > b.y {
            std::mem::swap(&mut a, &mut b);
            -1
        } else {
            1
        };
        let first = a.y.max(0.);
        let end = b.y.min(h as f32);
        if end <= first {
            return;
        }
        // Clip before interpolation. Large offscreen endpoints must not
        // round away an entire on-screen interval.
        let slope = (b.x as f64 - a.x as f64) / (b.y as f64 - a.y as f64);
        let x = a.x as f64 + (first as f64 - a.y as f64) * slope;
        self.edges.push(Edge {
            first,
            signed_end: if winding < 0 { -end } else { end },
            x,
            slope,
        });
    }
    #[inline(always)]
    fn span(
        row: &mut [f32],
        first: i64,
        last: i64,
        height: f32,
        l: &mut usize,
        r: &mut usize,
    ) -> usize {
        let w = row.len() as u32 as f32;
        // Strictly ordered, on-screen crossings have positive float
        // keys. Use them directly without inverting the sign mapping.
        let (a, b, cost) = if first >= 0 && (last >> 32) <= i64::from(w.to_bits()) {
            let a = f32::from_bits((first >> 32) as u32);
            let b = f32::from_bits((last >> 32) as u32);
            (a, b, (b - a) as i32 as usize)
        } else {
            let x0 = f32::from_bits(ordered_bits((first >> 32) as i32) as u32);
            let x1 = f32::from_bits(ordered_bits((last >> 32) as i32) as u32);
            let cost = (x1 - x0).min(w) as i32 as usize;
            let a = x0.max(0.);
            let b = x1.min(w);
            if b <= a {
                return cost;
            }
            (a, b, cost)
        };
        let i = a as i32 as usize;
        // The last included cell is floor(next_down(b)). A clipped
        // exclusive endpoint is always strictly positive here.
        let j = f32::from_bits(b.to_bits() - 1) as i32 as usize;
        *l = (*l).min(i);
        *r = (*r).max(j + 1);
        let cells = &mut row[i..=j];
        if i == j {
            cells[0] += height * (b - a);
        } else {
            cells[0] += height * ((i as i32 + 1) as f32 - a);
            for v in &mut cells[1..j - i] {
                *v += height;
            }
            cells[j - i] += height * (b - (j as i32) as f32);
        }
        cost
    }

    // Opposite vertical edges sharing both endpoints in y form a
    // rectangle. Fill its interior directly and composite just the
    // fractional edges. Charge the same cuts and spans as sample_row.
    fn solid_rect(
        &self,
        dst: &mut Rows<'_>,
        color: Pixel,
        budget: &mut Budget<'_>,
    ) -> Option<bool> {
        let [a, b] = self.edges.as_slice() else {
            return None;
        };
        if a.slope != 0.
            || b.slope != 0.
            || a.forward() == b.forward()
            || a.first != b.first
            || a.end() != b.end()
        {
            return None;
        }
        let (x0, x1) = (a.x.min(b.x) as f32, a.x.max(b.x) as f32);
        let left = (x0 as usize).min(dst.width);
        let right = (x1.ceil() as usize).min(dst.width);
        let cost = (x1 - x0).min(dst.width as f32) as usize;
        let end = a.end().ceil() as usize;
        for y in (a.first as usize).max(dst.first)..end.min(dst.end) {
            let top = y as f32;
            let bottom = top + 1.;
            if (a.first > top && !budget.spend(5))
                || !budget.spend(5)
                || !budget.spend(cost)
                || (a.end() < bottom && !budget.spend(5))
            {
                return Some(false);
            }
            if left >= right {
                continue;
            }
            let height = a.end().min(bottom) - a.first.max(top);
            let row = &mut dst.row(y)[left..right];
            if left + 1 == right {
                let coverage = height * (x1.min(right as f32) - x0.max(left as f32));
                Blend::Normal.over(&mut row[0], color, coverage);
                continue;
            }
            let (first, rest) = row.split_first_mut().unwrap();
            let (last, inside) = rest.split_last_mut().unwrap();
            Blend::Normal.over(
                first,
                color,
                height * ((left + 1) as f32 - x0.max(left as f32)),
            );
            Blend::Normal.over(
                last,
                color,
                height * (x1.min(right as f32) - (right - 1) as f32),
            );
            if height == 1. {
                inside.fill(color);
            } else {
                for p in inside {
                    Blend::Normal.over(p, color, height);
                }
            }
        }
        Some(end < dst.first || end >= dst.end || budget.spend(1))
    }

    pub(super) fn draw(
        &mut self,
        dst: &mut Rows<'_>,
        ink: Ink<'_>,
        rule: Rule,
        opacity: f32,
        blend: Blend,
        budget: &mut Budget<'_>,
    ) -> bool {
        if self.edges.is_empty() {
            return true;
        }
        if let Ink::Color(color) = ink
            && color[3] == 255
            && opacity == 1.
            && blend == Blend::Normal
            && let Some(done) = self.solid_rect(dst, color, budget)
        {
            return done;
        }
        let prior = *budget.fuel;
        let record = if let Ink::Color(color) = ink {
            match self
                .stamps
                .prepare(&self.edges, rule, dst, (color, blend, opacity), budget)
            {
                stamp::Action::Hit(done) => return done,
                stamp::Action::Record(i) => Some(i),
                stamp::Action::Skip => None,
            }
        } else {
            None
        };
        // Vertical coordinates and cuts are already clipped at zero.
        self.edges
            .sort_unstable_by_key(|e| e.first.to_bits() as i32);
        let sorted = Prepared {
            edges: &self.edges,
            ink,
            rule,
            opacity,
            blend,
        };
        if self.splits < super::MAX_SPLITS
            && let Some(done) = sorted.split(dst, budget)
        {
            self.splits += 1;
            return done;
        }
        let ok = self.sweep.paint(
            dst,
            &sorted,
            record.map(|slot| (&mut self.stamps, slot)),
            budget,
        );
        if ok && let Some(slot) = record {
            self.stamps.finish(slot, prior - *budget.fuel);
        }
        ok
    }
}

// Most intersections move by a tiny fraction of a pixel between
// successive subscanlines. Repair their order in linear time for small
// changes. Limit shifts before switching to a worst-case O(n log n) sort.
#[inline]
fn sort_crossings(cross: &mut [i64]) -> bool {
    let mut left = cross.len() * 2;
    for i in 1..cross.len() {
        let p = cross[i];
        if p < cross[i - 1] {
            let mut j = i;
            while j > 0 && cross[j - 1] > p {
                cross[j] = cross[j - 1];
                j -= 1;
            }
            cross[j] = p;
            if i - j >= left {
                cross.sort_unstable();
                return true;
            }
            left -= i - j;
        }
    }
    false
}

// The high half sorts by x. The low half is the edge index with one
// bit for winding, so equal crossings have a deterministic order.
// Keep this order across rows. Most edges move only slightly between
// successive samples, and only a few start or finish at each height.
#[derive(Default)]
struct Crossings {
    order: Vec<i64>,
    bins: Vec<i64>,
    counts: Vec<u32>,
    // Two back-to-back slow sorts trigger at most 16 dense passes.
    disordered: u8,
    live: usize,
    next: usize,
}
impl Crossings {
    fn reset(&mut self, edges: &[Edge], active: &[u32]) {
        self.disordered = 0;
        self.next = edges.len();
        self.live = active.len();
        self.order.clear();
        self.order.extend(
            active
                .iter()
                .map(|&i| 2 * i64::from(i) + i64::from(edges[i as usize].forward())),
        );
    }

    // Dense, repeatedly intersecting paths quickly lose all ordering.
    // Stable 16-bit passes on x alone preserve the active list's edge id
    // order, including coincidences. Cap the extra workspace at 2 MiB plus
    // 512 KiB for counts. Probe the cheaper adaptive sort periodically.
    fn dense(&mut self, edges: &[Edge], active: &[u32], middle: f64) -> &[i64] {
        self.disordered = (self.disordered + 1) % 18;
        // A later sample can return to the ordinary sweep mid-row.
        // Leave any edges below this cut for that sweep to activate.
        self.next = edges.partition_point(|e| f64::from(e.first) <= middle);
        let low = |v: i64| ((v as u64 >> 32) & 65535) as usize;
        let high = |v: i64| ((v ^ i64::MIN) as u64 >> 48) as usize;
        let mut used = 0;
        self.counts.clear();
        self.counts.resize(131072, 0);
        let (ls, hs) = self.counts.split_at_mut(65536);
        for &id in active {
            let e = &edges[id as usize];
            if middle >= f64::from(e.first) && middle < f64::from(e.end()) {
                let v = e.crossing(middle, 2 * id + u32::from(e.forward()));
                self.order[used] = v;
                ls[low(v)] += 1;
                hs[high(v)] += 1;
                used += 1;
            }
        }
        self.live = used;
        if self.bins.len() < used {
            self.bins.resize(used.next_power_of_two(), 0);
        }
        let (mut l, mut h) = (0, 0);
        for (a, b) in ls.iter_mut().zip(hs.iter_mut()) {
            let (c, d) = (*a, *b);
            (*a, *b) = (l, h);
            l += c;
            h += d;
        }
        for &v in &self.order[..used] {
            let n = &mut ls[low(v)];
            self.bins[*n as usize] = v;
            *n += 1;
        }
        for &v in &self.bins[..used] {
            let n = &mut hs[high(v)];
            self.order[*n as usize] = v;
            *n += 1;
        }
        &self.order[..used]
    }

    #[inline]
    fn update(&mut self, edges: &[Edge], middle: f64) -> &[i64] {
        let mut used = 0;
        let cross = &mut self.order[..];
        for i in 0..self.live {
            let id = cross[i] as u32;
            let e = &edges[(id >> 1) as usize];
            if middle < e.end() as f64 {
                cross[used] = e.crossing(middle, id);
                used += 1;
            }
        }
        while self.next < edges.len() && edges[self.next].first as f64 <= middle {
            let e = &edges[self.next];
            if middle < e.end() as f64 {
                let id = 2 * self.next as u32 + u32::from(e.forward());
                cross[used] = e.crossing(middle, id);
                used += 1;
            }
            self.next += 1;
        }
        self.live = used;
        self.disordered = if sort_crossings(&mut cross[..used]) {
            self.disordered.saturating_add(1).min(2)
        } else {
            0
        };
        &cross[..used]
    }
}

impl Sweep {
    fn sample_row(
        &mut self,
        edges: &[Edge],
        top: f32,
        rule: Rule,
        l: &mut usize,
        r: &mut usize,
        budget: &mut Budget<'_>,
    ) -> bool {
        let bottom = top + 1.;
        // Split at actual endpoints, so a very thin horizontal
        // stroke cannot fall between samples. Vertical edges need
        // no subdivision. Limit additional cuts per row, including
        // for a malicious path with thousands of tiny segments.
        let mut cuts = [0f32; SAMPLES + 1 + MAX_CUTS];
        let steps = if self.active.iter().all(|&j| edges[j as usize].slope == 0.) {
            1
        } else {
            SAMPLES
        };
        for (k, v) in cuts[..=steps].iter_mut().enumerate() {
            *v = top + k as f32 / steps as f32;
        }
        let mut n = steps + 1;
        for &j in &self.active {
            let e = &edges[j as usize];
            if n == cuts.len() {
                break;
            }
            for cut in [e.first, e.end()] {
                if top < cut && cut < bottom && n < cuts.len() {
                    cuts[n] = cut;
                    n += 1;
                }
            }
        }
        if n > steps + 1 {
            cuts[..n].sort_unstable_by_key(|v| v.to_bits());
        }
        if self.cross.order.len() < self.active.len() {
            self.cross.order.resize(self.active.len(), 0);
        }
        for part in cuts[..n].windows(2) {
            let height = part[1] - part[0];
            if height <= 0. {
                continue;
            }
            let middle = (part[0] as f64 + part[1] as f64) * 0.5;
            if !budget.spend(1 + self.active.len() * 2) {
                return false;
            }
            let cross =
                if self.cross.disordered >= 2 && (32768..=262144).contains(&self.active.len()) {
                    self.cross.dense(edges, &self.active, middle)
                } else {
                    self.cross.update(edges, middle)
                };
            let mut cost = 0;
            // Each crossing changes winding by one. Starting from
            // zero, only even-numbered crossings can close a span.
            let mut level = 0;
            let mut start = 0;
            for &[a, b] in cross.as_chunks::<2>().0 {
                if level == 0 {
                    start = a;
                }
                if rule == Rule::Nonzero {
                    level += (a as i32 & 1) + (b as i32 & 1) - 1;
                }
                if level == 0 && (b >> 32) > (start >> 32) {
                    cost += Scan::span(&mut self.row, start, b, height, l, r);
                    if cost >= 16384 {
                        if !budget.spend(cost) {
                            return false;
                        }
                        cost = 0;
                    }
                }
            }
            if !budget.spend(cost) {
                return false;
            }
        }
        true
    }
    pub(super) fn paint(
        &mut self,
        dst: &mut Rows<'_>,
        sorted: &Prepared<'_>,
        mut record: Option<(&mut stamp::Cache, usize)>,
        budget: &mut Budget<'_>,
    ) -> bool {
        let Prepared {
            edges,
            ref ink,
            rule,
            opacity,
            blend,
        } = *sorted;
        self.ramp.reset();
        self.row.resize(dst.width, 0.);
        let mut i = 0;
        self.active.clear();
        let mut y = edges[0].first as usize;
        if y < dst.first {
            // Reconstruct the preceding row's active list, preserving its
            // order and the final empty pass at the end of a contour.
            i = edges.partition_point(|e| e.first < dst.first as f32);
            for (j, e) in edges[..i].iter().enumerate() {
                if e.end() > (dst.first - 1) as f32 {
                    self.active.push(j as u32);
                }
            }
            y = if self.active.is_empty() {
                edges.get(i).map_or(dst.end, |e| e.first as usize)
            } else {
                dst.first
            };
        }
        self.cross.reset(&[], &[]);
        let mut reset = None;
        while y < dst.end && (i < edges.len() || !self.active.is_empty()) {
            let top = y as f32;
            let bottom = top + 1.;
            self.active.retain(|&j| edges[j as usize].end() > top);
            while i < edges.len() && edges[i].first < bottom {
                self.active.push(i as u32);
                i += 1;
            }
            let (mut l, mut r) = (dst.width, 0);
            if let Some(cost) = area::row(
                edges,
                &self.active,
                &mut self.row,
                top,
                rule,
                &mut l,
                &mut r,
            ) {
                if !budget.spend(cost) {
                    self.row.clear();
                    return false;
                }
                // Analytically integrated rows need no sample ordering.
                // Defer the rebuild until the next row that does.
                reset = Some(i);
            } else {
                if let Some(end) = reset.take() {
                    let live = self.active.partition_point(|&j| (j as usize) < end);
                    self.cross.reset(&edges[..end], &self.active[..live]);
                }
                if r > l {
                    self.row[l..r].fill(0.);
                    l = dst.width;
                    r = 0;
                }
                if !self.sample_row(&edges[..i], top, rule, &mut l, &mut r, budget) {
                    self.row.clear();
                    return false;
                }
            }
            if r > l {
                if let Some((cache, slot)) = record.as_mut() {
                    cache.save(*slot, l, y, &self.row[l..r]);
                }
                let row = dst.row(y);
                let samples_in_row = &mut self.row[l..r];
                if let Ink::Gradient(g, inv) = *ink {
                    g.paint_row(
                        inv,
                        (l, y),
                        &mut self.ramp,
                        samples_in_row,
                        &mut row[l..r],
                        (blend, opacity),
                    );
                } else if let Ink::Color(c) = *ink {
                    super::solid::paint(samples_in_row, &mut row[l..r], c, opacity, blend);
                } else {
                    for (i, (v, d)) in samples_in_row.iter_mut().zip(&mut row[l..r]).enumerate() {
                        let weight = std::mem::take(v);
                        if weight <= 0. {
                            continue;
                        }
                        let color = ink.sample(Point::new((i + l) as f32 + 0.5, y as f32 + 0.5));
                        blend.over(d, color, weight * opacity)
                    }
                }
            }
            y += 1;
            if self.active.is_empty() && i < edges.len() {
                y = y.max(edges[i].first as usize)
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_and_incremental_sort_preserve_coincidences_and_future_edges() {
        let mut edges: Vec<_> = (0..40000)
            .map(|i| Edge {
                first: (i % 8) as f32 / 8.,
                signed_end: if i % 3 == 0 { 0.25 } else { -1. },
                x: f64::from(i * 73 % 1111 - 616),
                slope: f64::from(i * 47 % 1229 - 771),
            })
            .collect();
        edges.sort_by(|a, b| a.first.total_cmp(&b.first));
        let active: Vec<_> = (0..edges.len() as u32).collect();
        let mut c = Crossings::default();
        c.order.resize(edges.len(), 0);
        for (i, mid) in [0.0625, 0.21, 0.25, 0.46, 0.5625, 0.601, 0.922, 1.]
            .into_iter()
            .enumerate()
        {
            let mut expected: Vec<_> = edges
                .iter()
                .enumerate()
                .filter(|(_, e)| f64::from(e.first) <= mid && mid < f64::from(e.end()))
                .map(|(i, e)| e.crossing(mid, 2 * i as u32 + u32::from(e.forward())))
                .collect();
            expected.sort_unstable();
            let actual = if i % 2 == 0 {
                c.dense(&edges, &active, mid)
            } else {
                c.update(&edges, mid)
            };
            assert!(actual == expected, "sample {i}");
        }
        assert!(c.bins.len() <= 65536);
    }
}
