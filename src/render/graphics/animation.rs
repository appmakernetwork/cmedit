//! Animated GIF output for kitty-capable terminals. A placement swap
//! references two resident images and never needs to revisit the pixels.
use super::{
    Command, Editor, Image, Packed, Placement, Transport,
    transport::{Inline, Packet, Source, Stats},
};
use crate::editor::Playback;
use std::{fmt::Write, rc::Rc};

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

// All remote frames have the same geometry. Keep just a reference to
// each image until its turn on the wire. Neither the fitted raster nor
// its compressed copy needs to survive the next frame.
struct Sequence {
    fitted: Placement,
    zlib: bool,
    placement: u64,
}
pub(in crate::render) struct Deferred<'a> {
    sequence: Rc<Sequence>,
    image: &'a Image,
    packed: &'a Packed,
    command: Command,
}
impl<'a> Deferred<'a> {
    pub(in crate::render) fn prepare(self, header: &mut String, stats: &mut Stats) -> Packet<'a> {
        let mut tx = Transport {
            local: None,
            zlib: self.sequence.zlib,
            mode: "kitty direct",
            stats: Stats::default(),
        };
        let p = self.sequence.fitted;
        let packet = p
            .inline(
                self.image,
                (p.w, p.h),
                self.packed,
                self.command,
                &mut tx,
                header,
            )
            .expect("a remote frame always has an inline payload");
        // Later overlays may already have recorded a different mode.
        if self.sequence.placement == stats.placements && tx.mode == "kitty zlib" {
            stats.mode = tx.mode;
        }
        packet
    }
}

fn resolution(w: usize, h: usize, count: usize) -> (usize, usize) {
    super::fit_samples(w, h, 4_000_000 / count)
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
    pub(super) fn draw_animation<'a>(
        self,
        img: &'a Image,
        e: &'a Editor,
        tx: &mut Transport,
        out: &mut String,
        stream: Option<&mut Vec<Inline<'a>>>,
    ) {
        let Some(a) = e.doc().playing() else {
            return;
        };
        let frames = a.frames(img);
        // Kitty can enlarge a resident frame at placement time. Avoid
        // constructing a bigger CPU raster for every frame of a small GIF.
        let size = resolution(
            (self.w * self.cell_w).min(img.width),
            (self.h * self.cell_h).min(img.height),
            frames.len(),
        );
        self.draw_frames(
            size,
            frames.map(|(image, delay)| (image, delay, &Packed::Untried)),
            tx,
            out,
            stream,
        );
    }
    pub(super) fn draw_frames<'a>(
        self,
        (w, h): (usize, usize),
        frames: impl ExactSizeIterator<Item = (&'a Image, u32, &'a Packed)>,
        tx: &mut Transport,
        out: &mut String,
        stream: Option<&mut Vec<Inline<'a>>>,
    ) {
        let mut stream = stream.filter(|_| frames.len() * w * h >= 16384);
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
        let zlib = tx.zlib;
        let placement = tx.stats.placements + 1;
        let remote = || {
            Rc::new(Sequence {
                fitted,
                zlib,
                placement,
            })
        };
        let mut sequence = (stream.is_some() && tx.local.is_none()).then(remote);
        let native = self.upload == Upload::Native;
        let mut root_delay = 0;
        for (i, (frame, ms, packed)) in frames.enumerate() {
            let command = if !native {
                Command::Upload(i as u32 + 1)
            } else if i == 0 {
                let _ = write!(out, "\x1b7\x1b[{};{}H", self.y + 1, self.x + 1);
                root_delay = ms;
                Command::Display(self.w, self.h)
            } else {
                Command::Frame(ms)
            };
            if let Some(parts) = &mut stream {
                let source = if let Some(sequence) = &sequence {
                    Source::Frame(Deferred {
                        sequence: sequence.clone(),
                        image: frame,
                        packed,
                        command,
                    })
                } else if let Some(packet) = fitted.inline(frame, (w, h), packed, command, tx, out)
                {
                    // Local storage filled up. Keep this fallback packet
                    // and defer the rest, just like a remote connection.
                    sequence = Some(remote());
                    Source::Ready(packet)
                } else {
                    continue;
                };
                parts.push(Inline {
                    offset: out.len(),
                    source,
                });
            } else {
                fitted.kitty_payload(frame, (w, h), packed, command, tx, out);
            }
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
