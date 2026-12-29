//! TextOverlaySpec native input, from the same numeric events as the
//! platform bridge. Rust carries the pixel coordinates through Key and
//! converts them to cells just before editor dispatch.
use super::{Event, decode};
use crate::{
    caps::Caps,
    editor::Editor,
    input::{Button, Key, Nav},
    original::{
        Checks,
        panel::{CTRL, NONE, press},
    },
};
pub(crate) fn run(t: &mut Checks) {
    let mut e = Editor::new(20, 64, Default::default());
    e.caps = Caps::window((10, 20));
    let input = |packet| {
        if let Some(Event::Input(k)) = decode(packet) {
            Some(k)
        } else {
            None
        }
    };
    let special = [
        (0x110001, 0, Key::Enter),
        (0x110001, 1, Key::ModEnter),
        (0x110002, 0, Key::Esc),
        (0x110004, 1, Key::BackTab),
        (0x110005, 4, Key::Nav(Nav::Up, CTRL)),
        (0x110015, 0, Key::Function(5, NONE)),
        ('s' as i32, 4, Key::Ctrl('s')),
        ('Z' as i32, 5, Key::CtrlShift('z')),
        ('v' as i32, 2, Key::Alt('v')),
    ];
    let mouse = Key::Mouse(press(125, 65, 1));
    let mut wheel = press(50, 80, 1);
    wheel.button = Button::WheelUp;
    wheel.mods = CTRL;
    let wheel = Key::Mouse(wheel);
    t.ok(
        9976,
        special
            .into_iter()
            .all(|(code, mods, k)| input([1, code, 0, 0, mods]) == Some(k))
            && input([2, 1, 1, (65 << 16) | 125, 0]).as_ref() == Some(&mouse)
            && e.pixel_to_cell(&mouse) == Some((12, 3))
            && input([4, 1, 50, 80, 4]).as_ref() == Some(&wheel)
            && e.pixel_to_cell(&wheel) == Some((5, 4))
            && input([7, 1, 0, 0, 0]) == Some(Key::Focus(true))
            && input([7, 0, 0, 0, 0]) == Some(Key::Focus(false)),
    );
}
