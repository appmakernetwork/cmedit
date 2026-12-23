//! PdfImageSpec CMYK and YCCK fixtures including display, metadata and
//! component-stream paths. Each mutation is exercised in both sample modes.
use super::{parse_as, read, samples};
use crate::{formats::pdf::original_pdf_objects::mutations, original::Checks};

const CMYK: &[u8] = include_bytes!("../data/pdf_image/cmyk.jpg");
const YCCK: &[u8] = include_bytes!("../data/pdf_image/ycck.jpg");
fn near(actual: &[u8], expected: &[u8], tol: u8) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(x, y)| x.abs_diff(*y) <= tol)
}
pub(crate) fn run(t: &mut Checks) {
    let display = [
        [55, 225, 255, 255],
        [235, 69, 180, 255],
        [245, 245, 55, 255],
        [35, 35, 35, 255],
    ];
    let positions = [(3, 3), (12, 3), (3, 12), (12, 12)];
    for (id, data) in [(4514, CMYK), (4515, YCCK)] {
        t.ok(
            id,
            read(data, &|| false).is_ok_and(|im| {
                im.width == 16
                    && im.height == 16
                    && positions
                        .into_iter()
                        .zip(display)
                        .all(|((x, y), c)| near(&im.pixels[y * im.width + x], &c, 4))
            }),
        );
    }
    let meta = |data| {
        parse_as(data, 1, super::Target::Samples(&|| false, None))
            .ok()
            .and_then(|(_, m, _)| m.adobe)
    };
    let c = samples(CMYK, None).unwrap();
    let y = samples(YCCK, None).unwrap();
    t.ok(
        4516,
        c.2 == 4 && meta(CMYK) == Some(0) && near(&c.3[..4], &display[0], 4),
    );
    t.ok(4517, meta(YCCK) == Some(2) && near(&y.3[..4], &c.3[..4], 6));
    let (mut displayed, mut raw) = (true, true);
    for fixture in [CMYK, YCCK] {
        displayed &= mutations(fixture, |b| {
            let _ = std::hint::black_box(read(b, &|| false));
        });
        for convert in [None, Some(true)] {
            raw &= mutations(fixture, |b| {
                let _ = std::hint::black_box(samples(b, convert));
            });
        }
    }
    t.ok(4544, displayed);
    t.ok(4545, raw);
}
