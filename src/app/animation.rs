//! One monotonic deadline for the visible animation. No thread, no
//! accumulation of overdue ticks if a slow terminal blocks on a write.
use super::Editor;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Image(u64, usize, u32),
    About(u8),
    Drag((u64, usize, isize)),
}
impl Frame {
    fn active(e: &Editor) -> Option<Self> {
        if let Some(d) = &e.dialog
            && matches!(d.kind, crate::dialog::Kind::About(_))
        {
            let n = d.about_frame(e.rows)?;
            return (n < crate::dialog::ABOUT_LAST && e.cols >= 8).then_some(Self::About(n));
        }
        if let Some(edge) = e.folder_drag_edge() {
            return Some(Self::Drag(edge));
        }
        let (doc, frame, delay) = e.image_timer()?;
        Some(Self::Image(doc, frame, delay))
    }
    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Image(_, _, delay) => delay.into(),
            Self::About(_) => 33,
            Self::Drag(_) => 100,
        })
    }
}

#[derive(Default)]
pub(super) struct Timer {
    armed: Option<(Frame, Instant)>,
}

impl Timer {
    pub fn wait(&mut self, e: &Editor) -> i32 {
        let Some(key) = Frame::active(e) else {
            self.armed = None;
            return i32::MAX;
        };
        let now = Instant::now();
        let deadline = match self.armed {
            Some((old, end)) if old == key => end,
            _ => now + key.duration(),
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
            return match key {
                Frame::Image(doc, frame, delay) => e.tick_image((doc, frame, delay)),
                Frame::Drag(edge) => e.tick_folder_drag(edge),
                Frame::About(frame) => e.dialog.as_mut().is_some_and(|d| d.advance_about(frame)),
            };
        }
        false
    }
}

#[test]
fn no_idle_timer_after_about_closes_or_settles() {
    use crate::dialog::{ABOUT_LAST, Dialog, Kind};
    let mut e = Editor::new(24, 80, Default::default());
    let mut t = Timer::default();
    e.dialog = Some(Dialog::about());
    for frame in 0..ABOUT_LAST {
        assert!((1..=33).contains(&t.wait(&e)));
        assert_eq!(e.dialog.as_ref().unwrap().kind, Kind::About(frame));
        t.armed.as_mut().unwrap().1 = Instant::now();
        assert!(t.tick(&mut e));
    }
    assert_eq!(t.wait(&e), i32::MAX);
    assert!(!t.tick(&mut e));
    e.dialog = Some(Dialog::about());
    t.wait(&e);
    t.armed.as_mut().unwrap().1 = Instant::now();
    e.dialog = None;
    assert!(!t.tick(&mut e));
    assert_eq!(t.wait(&e), i32::MAX);
}
