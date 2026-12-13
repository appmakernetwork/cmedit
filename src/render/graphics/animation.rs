//! Animated GIF output for kitty-capable terminals. A placement swap
//! references two resident images and never needs to revisit the pixels.
use super::{Editor, Image, Placement, Transport};
use crate::editor::Playback;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Upload {
    Still,
    Native,
    Swap,
}

impl Upload {
    pub(super) fn for_editor(e: &Editor) -> Self {
        match e.playback() {
            Some(Playback::Terminal) => Self::Native,
            Some(Playback::Swap(_)) => Self::Swap,
            _ => Self::Still,
        }
    }
}

// Enforce the total budget even for a very thin frame that rounds up
// from less than one pixel along its short axis.
fn resolution(w: usize, h: usize, count: usize) -> (usize, usize) {
    let cap = 4_000_000 / count;
    let factor = (cap as f64 / (w * h) as f64).sqrt().min(1.);
    let w = ((w as f64 * factor).round() as usize).clamp(1, cap);
    let h = ((h as f64 * factor).round() as usize).clamp(1, cap / w);
    (w, h)
}
impl Placement {
    pub(in crate::render) fn swap_from(self, prev: Self) -> bool {
        self.upload == Upload::Swap
            && self.frame != prev.frame
            && self
                == Self {
                    frame: self.frame,
                    ..prev
                }
    }
    pub(in crate::render) fn swap(self, previous: Option<Self>, out: &mut String) {
        if let Some(p) = previous {
            let _ = write!(out, "\x1b_Ga=d,d=i,q=2,i={}\x1b\\", p.frame + 1);
        }
        let _ = write!(
            out,
            "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,i={},C=1,c={},r={}\x1b\\\x1b8",
            self.y + 1,
            self.x + 1,
            self.frame + 1,
            self.w,
            self.h
        );
    }
    pub(super) fn draw_animation(
        self,
        img: &Image,
        e: &Editor,
        tx: &mut Transport,
        out: &mut String,
    ) {
        let Some(a) = e.doc().playing() else {
            return;
        };
        let frames = a.frames(img);
        let (w, h) = resolution(self.w * self.cell_w, self.h * self.cell_h, frames.len());
        tx.begin(frames.len(), w, h);
        let fitted = Self {
            full_w: w,
            full_h: h,
            cell_w: 1,
            cell_h: 1,
            pan_x: 0,
            pan_y: 0,
            w,
            h,
            ..self
        };
        let native = self.upload == Upload::Native;
        let mut root_delay = 0;
        for (i, (frame, ms)) in frames.enumerate() {
            if !native {
                let _ = write!(out, "\x1b_Ga=t,f=32,q=2,i={},s={w},v={h},", i + 1);
            } else if i == 0 {
                let _ = write!(
                    out,
                    "\x1b7\x1b[{};{}H\x1b_Ga=T,f=32,i=1,q=2,s={w},v={h},c={},r={},",
                    self.y + 1,
                    self.x + 1,
                    self.w,
                    self.h
                );
                root_delay = ms;
            } else {
                let _ = write!(out, "\x1b_Ga=f,i=1,f=32,q=2,s={w},v={h},z={ms},");
            }
            fitted.kitty_payload(
                frame,
                (w, h),
                &super::Packed::Untried,
                native && i > 0,
                tx,
                out,
            );
        }
        if native {
            let _ = write!(
                out,
                "\x1b_Ga=a,i=1,q=2,r=1,z={root_delay}\x1b\\\x1b_Ga=a,i=1,q=2,s=3,v=1\x1b\\\x1b8"
            );
        } else {
            self.swap(None, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn common_resolution_obeys_total_upload_cap() {
        for (w, h) in [(8, 16), (4096, 1), (1, 4096), (1024, 2048), (2047, 1024)] {
            for n in [2, 13, 300, 4096] {
                let (a, b) = resolution(w, h, n);
                assert!(a <= w && b <= h && a * b > 0 && a * b * n <= 4_000_000);
            }
        }
    }
}
