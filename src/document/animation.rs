//! The current frame lives in Document::image like any other picture. Its
//! slot in the timeline is vacant, so ordinary zoom/pan edits can still
//! mutate a uniquely held Arc without copying any raster data.
use super::Document;
use crate::formats::image::Image;
use std::sync::Arc;

pub(crate) struct Animation {
    frames: Vec<(Option<Arc<Image>>, u32)>,
    index: usize,
}

impl Animation {
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn delay(&self) -> u32 {
        self.frames[self.index].1
    }
    pub fn frames<'a>(
        &'a self,
        current: &'a Image,
    ) -> impl ExactSizeIterator<Item = (&'a Image, u32)> {
        self.frames
            .iter()
            .map(move |(image, delay)| (image.as_deref().unwrap_or(current), *delay))
    }
    fn advance(&mut self, current: &mut Arc<Image>) {
        let next = (self.index + 1) % self.frames.len();
        let mut image = self.frames[next].0.take().expect("inactive frame");
        let dst = Arc::make_mut(&mut image);
        dst.mode = current.mode;
        dst.zoom = current.zoom;
        dst.x = current.x;
        dst.y = current.y;
        self.frames[self.index].0 = Some(std::mem::replace(current, image));
        self.index = next;
    }
}

impl Document {
    pub(crate) fn load_frames(&mut self, mut frames: Vec<(Image, u32)>) {
        if frames.len() == 1 {
            self.image = frames.pop().map(|(im, _)| Arc::new(im));
            self.animation = None;
            return;
        }
        let mut frames: Vec<_> = frames
            .into_iter()
            .map(|(im, t)| (Some(Arc::new(im)), t))
            .collect();
        self.image = frames[0].0.take();
        self.animation = Some(Box::new(Animation { frames, index: 0 }));
    }
    pub(crate) fn playing(&self) -> Option<&Animation> {
        let animation = self.animation.as_deref()?;
        // Undo, redo and exports refer to the exact displayed pixels.
        if self
            .picture
            .as_ref()
            .is_some_and(|p| p.editing || p.written || !p.layers.is_empty() || p.depth() != (0, 0))
        {
            return None;
        }
        Some(animation)
    }
    pub(crate) fn advance_frame(&mut self) {
        if let (Some(a), Some(img)) = (&mut self.animation, &mut self.image) {
            a.advance(img)
        }
    }
}
