//! Use FontSpec's synthetic ttFont for the image-label spacing checks.
//! Capture real draw calls before rasterisation rounds fractional origins.
use super::{Arc, Face, Point, RefCell};
use crate::picture::{Pixel, Shape, paint::Canvas};
pub(crate) type Glyph = (char, Point, Pixel);
struct Trace {
    face: Arc<Face>,
    glyphs: Vec<Glyph>,
}
thread_local! {
    static ACTIVE:RefCell<Option<Trace>>=const{RefCell::new(None)};
    static SLOT:std::cell::Cell<Option<&'static super::font::BundledFace>>=const{std::cell::Cell::new(None)};
}
pub(super) fn slot() -> Option<&'static super::font::BundledFace> {
    SLOT.get()
}
/// A cold font and one whose bytes fail the real TrueType parser.
pub(crate) fn unavailable<T>(loading: bool, f: impl FnOnce() -> T) -> T {
    use super::font::BundledFace;
    static COLD: BundledFace = BundledFace::new(include_bytes!("../data/font/simple.ttf"));
    static BAD: BundledFace = BundledFace::new(&[]);
    struct Restore(Option<&'static BundledFace>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SLOT.set(self.0);
        }
    }
    let source = if loading {
        &COLD
    } else {
        assert!(BAD.load().is_none());
        &BAD
    };
    let _restore = Restore(SLOT.replace(Some(source)));
    f()
}
pub(super) fn face() -> Option<Arc<Face>> {
    ACTIVE.with_borrow(|x| x.as_ref().map(|t| t.face.clone()))
}
pub(super) fn capture(ch: char, at: Point, color: Pixel) {
    ACTIVE.with_borrow_mut(|x| {
        if let Some(t) = x {
            t.glyphs.push((ch, at, color))
        }
    });
}
pub(crate) fn with_face<T>(f: impl FnOnce() -> T) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            ACTIVE.take();
        }
    }
    let _clear = Clear;
    let face = Arc::new(
        Face::parse(
            include_bytes!("../data/font/simple.ttf").as_slice().into(),
            0,
        )
        .unwrap(),
    );
    ACTIVE.set(Some(Trace {
        face,
        glyphs: vec![],
    }));
    f()
}
pub(crate) fn draw(s: &Shape) -> Vec<Glyph> {
    with_face(|| {
        let mut img = crate::original::encode::solid(280, 132, [0; 4]);
        Canvas::new(&mut img).shape(s, None);
        ACTIVE.take().unwrap().glyphs
    })
}
