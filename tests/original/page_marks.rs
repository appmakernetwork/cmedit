//! PageStripSpec: apply the reference colours and one-pixel outline via
//! the same rectangle compositor used for page selections and drags.
use super::{EDGE, Editor, Image, Rect, SELECT, marks, outline, tint};
use crate::original::{Checks, image_view::blank};
pub(crate) fn check(t: &mut Checks, img: Image) {
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];
    let mut fill = img.clone();
    tint(
        &mut fill,
        0,
        0,
        [(
            blue,
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 1,
            },
        )],
    );
    t.eq(5237, [fill.pixels[0], fill.pixels[3]], [blue, red]);
    let mut outlined = img;
    let border = outline(
        Rect {
            x: 0,
            y: 0,
            w: 8,
            h: 10,
        },
        1,
    );
    tint(&mut outlined, 0, 0, border.map(|r| (green, r)));
    t.eq(5238, [outlined.pixels[8], outlined.pixels[9]], [green, red]);
    t.eq(5239, outlined.pixels[16], green);
    let mut highlight = blank(3, 2, "highlights");
    tint(
        &mut highlight,
        0,
        0,
        [(
            [1, 2, 3, 255],
            Rect {
                x: 1,
                y: 0,
                w: 2,
                h: 2,
            },
        )],
    );
    t.eq(
        5240,
        [highlight.pixels[0], highlight.pixels[1]],
        [[0; 4], [1, 2, 3, 255]],
    );
}
pub(crate) fn highlights(e: &Editor) -> (usize, usize) {
    let list = marks(e);
    [SELECT, EDGE]
        .map(|op| list.iter().filter(|m| m.0 == op).count())
        .into()
}
