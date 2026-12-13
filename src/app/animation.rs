//! One monotonic deadline for the visible animation. No thread, no
//! accumulation of overdue ticks if a slow terminal blocks on a write.
use super::Editor;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Timer {
    armed: Option<((u64, usize, u32), Instant)>,
}

impl Timer {
    pub fn wait(&mut self, e: &Editor) -> i32 {
        let Some(key) = e.image_timer() else {
            self.armed = None;
            return i32::MAX;
        };
        let now = Instant::now();
        let deadline = match self.armed {
            Some((old, end)) if old == key => end,
            _ => now + Duration::from_millis(key.2.into()),
        };
        self.armed = Some((key, deadline));
        deadline
            .saturating_duration_since(now)
            .as_micros()
            .div_ceil(1000) as i32
    }

    pub fn tick(&mut self, e: &mut Editor) -> bool {
        if let Some((key, end)) = self.armed
            && Instant::now() >= end
        {
            self.armed = None;
            return e.tick_image(key);
        }
        false
    }
}
