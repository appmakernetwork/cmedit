//! Spec.hs JPEG XL restoration and spline work accounting.
use super::{
    Bits, Domain, Frame, Header, Surface,
    filter::{Strength, restore_bands},
    spline::area_case,
};
use crate::original::Checks;
pub(crate) fn run(t: &mut Checks) {
    let mut bytes = Bits::new(include_bytes!("../fixtures/images/JxlLossy.jxl"));
    let header = Header::read(&mut bytes).unwrap();
    let mut f = Frame::read(&mut bytes, &header).unwrap();
    f.gab = Some([0.115, 0.061, 0.12, 0.055, 0.1, 0.06]);
    f.scale = [40., 5., 3.5];
    f.sigma[1..].copy_from_slice(&[1.65, 0.45, 0.7]);
    f.iters = 3;
    for (id, w, h) in [(369, 17usize, 129usize), (370, 513, 9)] {
        let stride = w + 3;
        let set = || Surface {
            w,
            h,
            stride,
            extra: vec![],
            domain: Domain::Xyb,
            colour: (0..3)
                .map(|c| {
                    (0..stride * h)
                        .map(|i| ((i * 37 + c * 13) % 1009) as f32 / 1024.)
                        .collect()
                })
                .collect(),
        };
        let mut direct = set();
        let mut split = set();
        let sw = w.div_ceil(8);
        let sigma = vec![1.; sw * h.div_ceil(8)];
        let apply = |s: &mut Surface, band| {
            restore_bands(s, &f, Strength::Blocks(&sigma, sw), &|| false, band)
        };
        apply(&mut direct, h).unwrap();
        super::super::original_bands::with_cores(2, || apply(&mut split, h.div_ceil(2))).unwrap();
        let bits = |p: &Surface| {
            p.colour
                .iter()
                .flatten()
                .map(|x| x.to_bits())
                .collect::<Vec<_>>()
        };
        t.ok(
            id,
            bits(&split) == bits(&direct) && bits(&direct) != bits(&set()),
        );
    }
    t.eq(
        371,
        area_case(1_000_000, [[0; 32]; 4], [0.; 2]).0,
        32_000_000,
    );
    let mut c = [[0; 32]; 4];
    c[1][0] = 1;
    c[3] = [1; 32];
    t.eq(372, area_case(100, c, [0.; 2]).0, 3_200);
    let (actual, limit) = area_case(1 << 60, [[i32::MAX; 32]; 4], [1., 1.]);
    t.ok(373, actual > limit && actual > 0);
}
