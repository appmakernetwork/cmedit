//! Byte-for-byte cases from test/VtKeysSpec.hs, including empty wire results.
//! Apply mode changes to a real VT before each isolated event.
use super::Checks;
use crate::{
    editor::{Editor, Effect},
    input::{Button, Key, Mods, Mouse, Nav},
    terminal::Request,
    vt::Vt,
};

fn vt(setup: &[u8]) -> Vt {
    let mut vt = Vt::new(4, 12, 0);
    vt.set_host(Some((8, 16)), false);
    assert!(vt.feed(setup).is_empty());
    vt
}

#[track_caller]
fn key(t: &mut Checks, id: usize, setup: &[u8], key: Key, expected: &[u8]) {
    t.eq(id, vt(setup).encode(&key), expected)
}

#[track_caller]
fn mouse(
    t: &mut Checks,
    id: usize,
    setup: &[u8],
    m: Mouse,
    px: Option<(usize, usize)>,
    expected: &[u8],
) {
    t.eq(id, vt(setup).mouse_at(m, px), expected)
}

#[rustfmt::skip]
pub(super) fn run(t:&mut Checks){
    use Key::{Alt,Char,Ctrl,CtrlShift};
    let mods=Mods::from_bits;
    key(t, 6831, b"", Char('a'), b"a");
    key(t, 6832, b"", Char(' '), b" ");
    key(t, 6833, b"", Char('\u{e9}'), b"\xc3\xa9");
    key(t, 6834, b"", Char('\u{4e2d}'), b"\xe4\xb8\xad");
    key(t, 6835, b"", Char('\u{1f389}'), b"\xf0\x9f\x8e\x89");
    key(t, 6836, b"", Ctrl('a'), b"\x01");
    key(t, 6837, b"", Ctrl('c'), b"\x03");
    key(t, 6838, b"", Ctrl('z'), b"\x1a");
    key(t, 6839, b"", Ctrl('A'), b"\x01");
    key(t, 6840, b"", Ctrl('Z'), b"\x1a");
    key(t, 6841, b"", Ctrl('@'), b"\x00");
    key(t, 6842, b"", Ctrl(' '), b"\x00");
    key(t, 6843, b"", Ctrl('2'), b"\x00");
    key(t, 6844, b"", Ctrl('['), b"\x1b");
    key(t, 6845, b"", Ctrl('3'), b"\x1b");
    key(t, 6846, b"", Ctrl('\u{5c}'), b"\x1c");
    key(t, 6847, b"", Ctrl('4'), b"\x1c");
    key(t, 6848, b"", Ctrl(']'), b"\x1d");
    key(t, 6849, b"", Ctrl('5'), b"\x1d");
    key(t, 6850, b"", Ctrl('^'), b"\x1e");
    key(t, 6851, b"", Ctrl('6'), b"\x1e");
    key(t, 6852, b"", Ctrl('_'), b"\x1f");
    key(t, 6853, b"", Ctrl('/'), b"\x1f");
    key(t, 6854, b"", Ctrl('7'), b"\x1f");
    key(t, 6855, b"", Ctrl('?'), b"\x7f");
    key(t, 6856, b"", Ctrl('8'), b"\x7f");
    key(t, 6857, b"", Ctrl('0'), b"0");
    key(t, 6858, b"\x1b[=1u", Ctrl('0'), b"\x1b[48;5u");
    key(t, 6859, b"", Alt('a'), b"\x1ba");
    key(t, 6860, b"", Alt('\u{e9}'), b"\x1b\xc3\xa9");
    key(t, 6861, b"", Alt('\u{7f}'), b"\x1b\x7f");
    key(t, 6862, b"", CtrlShift('f'), b"\x06");
    key(t, 6863, b"\x1b[=1u", CtrlShift('f'), b"\x1b[102;6u");
    key(t, 6864, b"\x1b[=1u", CtrlShift('F'), b"\x1b[102;6u");
    key(t, 6865, b"", Key::Nav(Nav::Up, mods(0)), b"\x1b[A");
    key(t, 6866, b"", Key::Nav(Nav::Down, mods(0)), b"\x1b[B");
    key(t, 6867, b"", Key::Nav(Nav::Right, mods(0)), b"\x1b[C");
    key(t, 6868, b"", Key::Nav(Nav::Left, mods(0)), b"\x1b[D");
    key(t, 6869, b"\x1b[?1h", Key::Nav(Nav::Up, mods(0)), b"\x1bOA");
    key(t, 6870, b"\x1b[?1h", Key::Nav(Nav::Down, mods(0)), b"\x1bOB");
    key(t, 6871, b"\x1b[?1h", Key::Nav(Nav::Right, mods(0)), b"\x1bOC");
    key(t, 6872, b"\x1b[?1h", Key::Nav(Nav::Left, mods(0)), b"\x1bOD");
    key(t, 6873, b"", Key::Nav(Nav::Up, mods(1)), b"\x1b[1;2A");
    key(t, 6874, b"", Key::Nav(Nav::Down, mods(2)), b"\x1b[1;3B");
    key(t, 6875, b"", Key::Nav(Nav::Right, mods(3)), b"\x1b[1;4C");
    key(t, 6876, b"", Key::Nav(Nav::Left, mods(4)), b"\x1b[1;5D");
    key(t, 6877, b"\x1b[?1h", Key::Nav(Nav::Up, mods(5)), b"\x1b[1;6A");
    key(t, 6878, b"\x1b[?1h", Key::Nav(Nav::Down, mods(6)), b"\x1b[1;7B");
    key(t, 6879, b"\x1b[?1h", Key::Nav(Nav::Right, mods(7)), b"\x1b[1;8C");
    key(t, 6880, b"", Key::Nav(Nav::Home, mods(0)), b"\x1b[H");
    key(t, 6881, b"", Key::Nav(Nav::End, mods(0)), b"\x1b[F");
    key(t, 6882, b"\x1b[?1h", Key::Nav(Nav::Home, mods(0)), b"\x1bOH");
    key(t, 6883, b"\x1b[?1h", Key::Nav(Nav::End, mods(0)), b"\x1bOF");
    key(t, 6884, b"", Key::Nav(Nav::Home, mods(4)), b"\x1b[1;5H");
    key(t, 6885, b"\x1b[?1h", Key::Nav(Nav::End, mods(1)), b"\x1b[1;2F");
    key(t, 6886, b"", Key::Nav(Nav::Insert, mods(0)), b"\x1b[2~");
    key(t, 6887, b"", Key::Nav(Nav::Delete, mods(0)), b"\x1b[3~");
    key(t, 6888, b"", Key::Nav(Nav::PageUp, mods(0)), b"\x1b[5~");
    key(t, 6889, b"", Key::Nav(Nav::PageDown, mods(0)), b"\x1b[6~");
    key(t, 6890, b"", Key::Nav(Nav::Insert, mods(1)), b"\x1b[2;2~");
    key(t, 6891, b"", Key::Nav(Nav::Delete, mods(4)), b"\x1b[3;5~");
    key(t, 6892, b"", Key::Nav(Nav::PageUp, mods(6)), b"\x1b[5;7~");
    key(t, 6893, b"", Key::Nav(Nav::PageDown, mods(1)), b"\x1b[6;2~");
    key(t, 6894, b"", Key::Function(1, mods(0)), b"\x1bOP");
    key(t, 6895, b"", Key::Function(2, mods(0)), b"\x1bOQ");
    key(t, 6896, b"", Key::Function(3, mods(0)), b"\x1bOR");
    key(t, 6897, b"", Key::Function(4, mods(0)), b"\x1bOS");
    key(t, 6898, b"", Key::Function(1, mods(1)), b"\x1b[1;2P");
    key(t, 6899, b"", Key::Function(2, mods(4)), b"\x1b[1;5Q");
    key(t, 6900, b"", Key::Function(3, mods(2)), b"\x1b[1;3R");
    key(t, 6901, b"", Key::Function(4, mods(5)), b"\x1b[1;6S");
    key(t, 6902, b"", Key::Function(5, mods(0)), b"\x1b[15~");
    key(t, 6903, b"", Key::Function(6, mods(0)), b"\x1b[17~");
    key(t, 6904, b"", Key::Function(7, mods(0)), b"\x1b[18~");
    key(t, 6905, b"", Key::Function(8, mods(0)), b"\x1b[19~");
    key(t, 6906, b"", Key::Function(9, mods(0)), b"\x1b[20~");
    key(t, 6907, b"", Key::Function(10, mods(0)), b"\x1b[21~");
    key(t, 6908, b"", Key::Function(11, mods(0)), b"\x1b[23~");
    key(t, 6909, b"", Key::Function(12, mods(0)), b"\x1b[24~");
    key(t, 6910, b"", Key::Function(5, mods(1)), b"\x1b[15;2~");
    key(t, 6911, b"", Key::Function(12, mods(4)), b"\x1b[24;5~");
    key(t, 6912, b"", Key::Function(0, mods(0)), b"");
    key(t, 6913, b"", Key::Function(13, mods(0)), b"");
    key(t, 6914, b"", Key::Enter, b"\x0d");
    key(t, 6915, b"\x1b[20h", Key::Enter, b"\x0d\x0a");
    key(t, 6916, b"", Key::ModEnter, b"\x0d");
    key(t, 6917, b"\x1b[=1u", Key::ModEnter, b"\x1b[13;2u");
    key(t, 6918, b"", Key::Tab, b"\x09");
    key(t, 6919, b"", Key::BackTab, b"\x1b[Z");
    key(t, 6920, b"", Key::Backspace, b"\x7f");
    key(t, 6921, b"", Key::Esc, b"\x1b");
    key(t, 6922, b"\x1b[=1u", Key::Esc, b"\x1b[27u");
    key(t, 6923, b"\x1b[=2u", Key::Esc, b"\x1b");
    key(t, 6924, b"\x1b[=3u", Key::Esc, b"\x1b[27u");
    key(t, 6925, b"\x1b[?2004h", Key::Paste("hi".into()), b"\x1b[200~hi\x1b[201~");
    key(t, 6926, b"", Key::Truncated("a\nb".into()), b"a\x0db");
    key(t, 6927, b"", Key::Mouse(Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }), b"");
    key(t, 6928, b"\x1b[?1000h\x1b[?1006h", Key::Mouse(Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }), b"\x1b[<0;1;1M");
    key(t, 6930, b"\x1b[?1004h", Key::Focus(true), b"");
    key(t, 6931, b"", Key::Reply("[?62c".into()), b"");
    key(t, 6932, b"", Key::Unknown, b"");
    key(t, 6933, b"\x1b[=1u", Char('a'), b"a");
    key(t, 6934, b"\x1b[=1u", Char('A'), b"A");
    key(t, 6935, b"\x1b[=1u", Char('!'), b"!");
    key(t, 6936, b"\x1b[=1u", Char('\u{e9}'), b"\xc3\xa9");
    key(t, 6937, b"\x1b[=1u", Key::Enter, b"\x0d");
    key(t, 6938, b"\x1b[=1u", Key::Tab, b"\x09");
    key(t, 6939, b"\x1b[=1u", Key::Backspace, b"\x7f");
    key(t, 6940, b"\x1b[=1u", Ctrl('a'), b"\x1b[97;5u");
    key(t, 6941, b"\x1b[=1u", Ctrl('c'), b"\x1b[99;5u");
    key(t, 6942, b"\x1b[=1u", Ctrl('A'), b"\x1b[97;5u");
    key(t, 6943, b"\x1b[=1u", Ctrl(' '), b"\x1b[32;5u");
    key(t, 6944, b"\x1b[=1u", Ctrl('['), b"\x1b[91;5u");
    key(t, 6945, b"\x1b[=1u", Ctrl('\u{5c}'), b"\x1b[92;5u");
    key(t, 6946, b"\x1b[=1u", Ctrl('/'), b"\x1b[47;5u");
    key(t, 6947, b"\x1b[=1u", Ctrl('2'), b"\x1b[50;5u");
    key(t, 6948, b"\x1b[=1u", CtrlShift('`'), b"\x1b[96;6u");
    key(t, 6949, b"\x1b[=1u", Alt('a'), b"\x1b[97;3u");
    key(t, 6950, b"\x1b[=1u", Alt('A'), b"\x1b[97;4u");
    key(t, 6951, b"\x1b[=1u", Alt('.'), b"\x1b[46;3u");
    key(t, 6952, b"\x1b[=1u", Alt('\u{e9}'), b"\x1b[233;3u");
    key(t, 6953, b"\x1b[=1u", Alt('\u{7f}'), b"\x1b[127;3u");
    key(t, 6954, b"\x1b[=1u", Alt('\u{1c}'), b"\x1b[92;7u");
    key(t, 6955, b"\x1b[=1u", Key::CtrlTab, b"\x1b[9;5u");
    key(t, 6956, b"\x1b[=1u", Key::BackTab, b"\x1b[9;2u");
    key(t, 6957, b"\x1b[=1u", Key::ModEnter, b"\x1b[13;2u");
    key(t, 6958, b"\x1b[=1u", Key::Esc, b"\x1b[27u");
    key(t, 6959, b"\x1b[?1h\x1b[=1u", Key::Nav(Nav::Up, mods(0)), b"\x1b[A");
    key(t, 6960, b"\x1b[?1h\x1b[=1u", Key::Nav(Nav::Home, mods(0)), b"\x1b[H");
    key(t, 6961, b"\x1b[=1u", Key::Nav(Nav::Left, mods(4)), b"\x1b[1;5D");
    key(t, 6962, b"\x1b[=1u", Key::Nav(Nav::End, mods(1)), b"\x1b[1;2F");
    key(t, 6963, b"\x1b[=1u", Key::Nav(Nav::Delete, mods(0)), b"\x1b[3~");
    key(t, 6964, b"\x1b[=1u", Key::Nav(Nav::PageUp, mods(4)), b"\x1b[5;5~");
    key(t, 6965, b"\x1b[=1u", Key::Function(1, mods(0)), b"\x1b[P");
    key(t, 6966, b"\x1b[=1u", Key::Function(2, mods(1)), b"\x1b[1;2Q");
    key(t, 6967, b"\x1b[=1u", Key::Function(3, mods(0)), b"\x1b[13~");
    key(t, 6968, b"\x1b[=1u", Key::Function(3, mods(4)), b"\x1b[13;5~");
    key(t, 6969, b"\x1b[=1u", Key::Function(4, mods(0)), b"\x1b[S");
    key(t, 6970, b"\x1b[=1u", Key::Function(5, mods(0)), b"\x1b[15~");
    key(t, 6971, b"\x1b[=1u", Key::Function(12, mods(2)), b"\x1b[24;3~");
    key(t, 6972, b"\x1b[=1u", Key::Function(13, mods(0)), b"\x1b[57376u");
    key(t, 6973, b"\x1b[=1u", Key::Function(35, mods(4)), b"\x1b[57398;5u");
    key(t, 6974, b"\x1b[=1u", Key::Function(36, mods(0)), b"");
    key(t, 6975, b"\x1b[=1u", Key::Paste("x\ny".into()), b"x\x0dy");
    key(t, 6976, b"\x1b[=2u", Ctrl('a'), b"\x01");
    key(t, 6977, b"\x1b[?1h\x1b[=2u", Key::Nav(Nav::Up, mods(0)), b"\x1bOA");
    key(t, 6978, b"\x1b[=2u", Key::Function(1, mods(0)), b"\x1bOP");
    key(t, 6979, b"\x1b[=3u", Ctrl('a'), b"\x1b[97;5u");
    key(t, 6980, b"\x1b[=4u", CtrlShift('f'), b"\x06");
    key(t, 6981, b"\x1b[=5u", CtrlShift('f'), b"\x1b[102:70;6u");
    key(t, 6982, b"\x1b[=5u", Alt('A'), b"\x1b[97:65;4u");
    key(t, 6983, b"\x1b[=5u", Alt('a'), b"\x1b[97;3u");
    key(t, 6984, b"\x1b[=5u", CtrlShift('`'), b"\x1b[96;6u");
    key(t, 6985, b"\x1b[=5u", Char('A'), b"A");
    key(t, 6986, b"\x1b[=8u", Char('a'), b"\x1b[97u");
    key(t, 6987, b"\x1b[=9u", Char('a'), b"\x1b[97u");
    key(t, 6988, b"\x1b[=9u", Char('A'), b"\x1b[97;2u");
    key(t, 6989, b"\x1b[=9u", Char('!'), b"\x1b[33u");
    key(t, 6990, b"\x1b[=9u", Char(' '), b"\x1b[32u");
    key(t, 6991, b"\x1b[=9u", Char('\u{e9}'), b"\x1b[233u");
    key(t, 6992, b"\x1b[=9u", Char('\u{c9}'), b"\x1b[233;2u");
    key(t, 6993, b"\x1b[=9u", Char('\u{1f389}'), b"\x1b[127881u");
    key(t, 6994, b"\x1b[=9u", Key::Enter, b"\x1b[13u");
    key(t, 6995, b"\x1b[20h\x1b[=9u", Key::Enter, b"\x1b[13u");
    key(t, 6996, b"\x1b[=9u", Key::Tab, b"\x1b[9u");
    key(t, 6997, b"\x1b[=9u", Key::Backspace, b"\x1b[127u");
    key(t, 6998, b"\x1b[=9u", Key::Esc, b"\x1b[27u");
    key(t, 6999, b"\x1b[=9u", Ctrl('a'), b"\x1b[97;5u");
    key(t, 7000, b"\x1b[=8u", Key::Esc, b"\x1b[27u");
    key(t, 7001, b"\x1b[?1h\x1b[=8u", Key::Nav(Nav::Up, mods(0)), b"\x1b[A");
    key(t, 7002, b"\x1b[=17u", Char('a'), b"a");
    key(t, 7003, b"\x1b[=25u", Char('a'), b"\x1b[97;;97u");
    key(t, 7004, b"\x1b[=25u", Char('A'), b"\x1b[97;2;65u");
    key(t, 7005, b"\x1b[=25u", Char('\u{e9}'), b"\x1b[233;;233u");
    key(t, 7006, b"\x1b[=25u", Ctrl('a'), b"\x1b[97;5u");
    key(t, 7007, b"\x1b[=25u", Alt('a'), b"\x1b[97;3u");
    key(t, 7008, b"\x1b[=25u", Key::Enter, b"\x1b[13u");
    key(t, 7009, b"\x1b[=31u", Char('a'), b"\x1b[97;;97u");
    key(t, 7010, b"\x1b[=31u", Char('A'), b"\x1b[97:65;2;65u");
    key(t, 7011, b"\x1b[=31u", Char('!'), b"\x1b[33;;33u");
    key(t, 7012, b"\x1b[=31u", CtrlShift('f'), b"\x1b[102:70;6u");
    key(t, 7013, b"\x1b[=31u", Alt('A'), b"\x1b[97:65;4u");
    key(t, 7014, b"\x1b[=31u", Key::BackTab, b"\x1b[9;2u");
    key(t, 7015, b"\x1b[=31u", Key::Nav(Nav::Right, mods(5)), b"\x1b[1;6C");
    key(t, 7016, b"\x1b[=31u", Key::Function(3, mods(0)), b"\x1b[13~");
    key(t, 7017, b"\x1b[=31u", Key::Nav(Nav::Insert, mods(0)), b"\x1b[2~");
    key(t, 7018, b"\x1b[=31u\x1b[?1000h\x1b[?1006h", Key::Mouse(Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }), b"\x1b[<0;1;1M");
    mouse(t, 7020, b"\x1b[?1006h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7021, b"\x1b[?9h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(7), clicks: 1 }, None, b"\x1b[M !!");
    mouse(t, 7022, b"\x1b[?9h\x1b[?1006h", Mouse { button: Button::Left, x: 0, y: 0, pressed: false, drag: false, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7023, b"\x1b[?9h\x1b[?1006h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: true, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7024, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Right, x: 4, y: 9, pressed: false, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<2;5;10m");
    mouse(t, 7025, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Left, x: 4, y: 9, pressed: true, drag: true, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7026, b"\x1b[?1002h\x1b[?1006h", Mouse { button: Button::Left, x: 4, y: 9, pressed: true, drag: true, mods: mods(0), clicks: 1 }, None, b"\x1b[<32;5;10M");
    mouse(t, 7027, b"\x1b[?1002h\x1b[?1006h", Mouse { button: Button::None, x: 4, y: 9, pressed: false, drag: true, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7028, b"\x1b[?1003h\x1b[?1006h", Mouse { button: Button::None, x: 4, y: 9, pressed: false, drag: true, mods: mods(0), clicks: 1 }, None, b"\x1b[<35;5;10M");
    mouse(t, 7029, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Middle, x: 1, y: 2, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<1;2;3M");
    mouse(t, 7030, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::WheelUp, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<64;4;5M");
    mouse(t, 7031, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::WheelDown, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<65;4;5M");
    mouse(t, 7032, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::WheelLeft, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<66;4;5M");
    mouse(t, 7033, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::WheelRight, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<67;4;5M");
    mouse(t, 7034, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Back, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<128;4;5M");
    mouse(t, 7035, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Forward, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<129;4;5M");
    mouse(t, 7036, b"\x1b[?1000h\x1b[?1006h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(7), clicks: 1 }, None, b"\x1b[<28;1;1M");
    mouse(t, 7037, b"\x1b[?1000h", Mouse { button: Button::Right, x: 5, y: 6, pressed: false, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[M#&'");
    mouse(t, 7038, b"\x1b[?1000h", Mouse { button: Button::Left, x: 222, y: 222, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[M \xff\xff");
    mouse(t, 7039, b"\x1b[?1000h", Mouse { button: Button::Left, x: 223, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7040, b"\x1b[?1000h", Mouse { button: Button::Left, x: 0, y: 223, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7041, b"\x1b[?1000h\x1b[?1005h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[M !!");
    mouse(t, 7042, b"\x1b[?1000h\x1b[?1005h", Mouse { button: Button::Left, x: 99, y: 199, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[M \xc2\x84\xc3\xa8");
    mouse(t, 7043, b"\x1b[?1000h\x1b[?1005h", Mouse { button: Button::Left, x: 2015, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"");
    mouse(t, 7044, b"\x1b[?1000h\x1b[?1015h", Mouse { button: Button::Left, x: 0, y: 0, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[32;1;1M");
    mouse(t, 7045, b"\x1b[?1000h\x1b[?1015h", Mouse { button: Button::Right, x: 9, y: 19, pressed: false, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[35;10;20M");
    mouse(t, 7046, b"\x1b[?1000h\x1b[?1015h", Mouse { button: Button::Left, x: 4, y: 5, pressed: true, drag: false, mods: mods(4), clicks: 1 }, None, b"\x1b[48;5;6M");
    mouse(t, 7047, b"\x1b[?1000h\x1b[?1016h", Mouse { button: Button::Left, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, Some((120, 240)), b"\x1b[<0;121;241M");
    mouse(t, 7048, b"\x1b[?1000h\x1b[?1016h", Mouse { button: Button::Left, x: 3, y: 4, pressed: true, drag: false, mods: mods(0), clicks: 1 }, None, b"\x1b[<0;4;5M");
    mouse(t, 7049, b"\x1b[?1000h\x1b[?1016h", Mouse { button: Button::Right, x: 3, y: 4, pressed: false, drag: false, mods: mods(0), clicks: 1 }, Some((120, 240)), b"\x1b[<2;121;241m");
    // Resize is a separate event in the port. Check that it does not
    // enqueue a response to the child, in ordinary or enhanced mode.
    for (id,setup) in [(6929,b"".as_slice()),(7019,b"\x1b[=31u")] {
        let mut v=vt(setup);
        v.resize(8,30);
        t.ok(id, v.rows()==8 && v.cols()==30 && v.feed(b"").is_empty());
    }
    let bracket=vt(b"\x1b[?2004h");
    t.eq(7050,vt(b"").paste("line1\nline2\n"),b"line1\rline2\r".as_slice());
    t.eq(7051,vt(b"").paste("café"),b"caf\xc3\xa9".as_slice());
    t.eq(7052,bracket.paste("hello\nworld"),b"\x1b[200~hello\nworld\x1b[201~".as_slice());
    t.eq(7053,bracket.paste("ok\x1b[201~evil"),b"\x1b[200~ok[201~evil\x1b[201~".as_slice());
    t.eq(7054,bracket.paste("a\u{80}\u{9b}201~\u{9f}\u{a0}b"),b"\x1b[200~a201~\xc2\xa0b\x1b[201~".as_slice());

    let mut e=Editor::new(30,100,Default::default());
    e.update(Key::Ctrl('`'));
    t.ok(7055,e.update(Key::Focus(true)).is_empty());
    t.ok(7056,e.update(Key::Focus(false)).is_empty());
    e.terminal.tab_mut().unwrap().feed(b"\x1b[?1004h");
    for (id,on,bytes) in [(7057,true,b"\x1b[I"),(7058,false,b"\x1b[O")] {
        t.eq(id,e.update(Key::Focus(on)),[Effect::Terminal(Request::Write(1,bytes.to_vec()))]);
    }
}
