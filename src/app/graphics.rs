//! Driver lifetime of local terminal image uploads. Only the outer host
//! participates in these probes. Child graphics remain direct-only.
use crate::{
    caps::kitty_reply, encoding::base64, platform::local_pixels::Object, render::transport::Local,
};
use std::{
    collections::VecDeque,
    io::{self, Write},
    time::{Duration, Instant},
};

const MAX_OBJECTS: usize = 256;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const PROBE_LIFETIME: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Transfers {
    requested: bool,
    pending: Option<(Object, Instant)>,
    ready: bool,
    objects: VecDeque<Object>,
    bytes: usize,
    previous: usize,
}

fn local_probe(kind: char, name: &str) -> String {
    let mut query = format!("\x1b_Gi=32,s=1,v=1,a=q,t={kind},f=32;");
    base64(name.as_bytes(), &mut query);
    query.push_str("\x1b\\");
    query
}

impl Transfers {
    pub fn reply(&mut self, s: &str, out: &mut impl Write) -> io::Result<()> {
        match kitty_reply(s) {
            Some((31, true)) if !self.requested => {
                self.requested = true;
                if let Ok(object) = Object::store(&[0; 4]) {
                    let query = local_probe(Object::KIND, &object.name);
                    out.write_all(query.as_bytes())?;
                    out.flush()?;
                    self.pending = Some((object, Instant::now()));
                }
            }
            Some((32, ok)) => {
                if let Some((_, start)) = self.pending.take() {
                    self.ready = ok && start.elapsed() < PROBE_LIFETIME;
                } else if !ok {
                    self.ready = false;
                }
            }
            Some((31, false)) => {
                self.pending = None;
                self.ready = false;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn expire(&mut self) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(_, start)| start.elapsed() >= PROBE_LIFETIME)
        {
            self.pending = None;
        }
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn local(&mut self) -> Option<&mut dyn Local> {
        // Only objects from a previous write may be evicted. A frame can
        // include a mix of images, strips, sprites and terminal pictures.
        self.previous = self.objects.len();
        self.ready.then_some(self)
    }
}

impl Local for Transfers {
    fn prepare(&mut self, count: usize, bytes: usize) -> bool {
        if count > MAX_OBJECTS || bytes > MAX_BYTES {
            return false;
        }
        while self.objects.len() + count > MAX_OBJECTS || self.bytes + bytes > MAX_BYTES {
            if self.previous == 0 {
                return false;
            }
            self.previous -= 1;
            self.bytes -= self.objects.pop_front().unwrap().size;
        }
        true
    }

    fn store(&mut self, rgba: &[u8]) -> Option<(char, &str)> {
        if self.objects.len() >= MAX_OBJECTS || self.bytes + rgba.len() > MAX_BYTES {
            return None;
        }
        let obj = Object::store(rgba).ok()?;
        self.bytes += obj.size;
        self.objects.push_back(obj);
        Some((Object::KIND, &self.objects.back()?.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_local_upload_without_a_live_probe() {
        let mut transfers = Transfers::default();
        let mut out = Vec::new();
        for reply in ["_Gi=32;OK", "_Gi=33;OK", "_Gi=310;OK", "_Gi=31;ERROR"] {
            transfers.reply(reply, &mut out).unwrap();
        }
        assert!(out.is_empty() && transfers.local().is_none());
        transfers.reply("_Gi=31,p=0;OK", &mut out).unwrap();
        assert!(transfers.requested);
        if let Some((_, start)) = &mut transfers.pending {
            *start -= PROBE_LIFETIME;
            transfers.expire();
            assert!(transfers.pending.is_none());
            transfers.reply("_Gi=32;OK", &mut out).unwrap();
            assert!(transfers.local().is_none());
            out.clear();
            transfers.reply("_Gi=31;OK", &mut out).unwrap();
            assert!(out.is_empty());
        }
    }
    #[test]
    fn local_slots_never_discard_another_upload_in_this_frame() {
        let Ok(obj) = Object::store(&[0; 4]) else {
            return;
        };
        let mut transfers = Transfers {
            ready: true,
            ..Default::default()
        };
        transfers.bytes += obj.size;
        transfers.objects.push_back(obj);
        assert!(!transfers.prepare(MAX_OBJECTS, MAX_BYTES));
        assert_eq!(transfers.objects.len(), 1);
        assert!(transfers.local().unwrap().prepare(MAX_OBJECTS, MAX_BYTES));
        assert!(transfers.objects.is_empty());
        assert_eq!(transfers.bytes, 0);
    }

    #[test]
    fn local_limits_reject_the_whole_oversize_batch() {
        let mut transfers = Transfers::default();
        assert!(transfers.prepare(MAX_OBJECTS, MAX_BYTES));
        assert!(!transfers.prepare(MAX_OBJECTS + 1, 1024));
        assert!(!transfers.prepare(1, MAX_BYTES + 1));
    }
}

#[cfg(test)]
#[path = "../../tests/original/graphics_io.rs"]
pub(crate) mod original_graphics_io;
