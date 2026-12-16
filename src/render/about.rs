//! Original CMeDit wordmark. Every frame is evaluated directly from the
//! timeline, with no bitmap, history or drawing outside the reserved rows.
use super::{Screen, Style};
use crate::{dialog::ABOUT_HEIGHT, vt};
use std::f64::consts::PI;

type Rgb = [u8; 3];
type Glyph = &'static [&'static str];
const C: Glyph = &[" ▄███▄", "██▀  ▀", "██    ", "██▄  ▄", " ▀███▀"];
const M: Glyph = &["█▄   ▄█", "██▄ ▄██", "██ █ ██", "██   ██", "██   ██"];
const D: Glyph = &["████▄ ", "██  ▀█", "██   █", "██  ▄█", "████▀ "];
const E: Glyph = &["▄███▄", "█▄▄▄▀", "▀███▀"];
const LOWER_D: Glyph = &["   ██", "▄▄▄██", "██ ██", "▀▀▀██"];
const I: Glyph = &["██", "  ", "██", "██", "██"];
const T: Glyph = &[" ██ ", "████", " ██ ", " ▀██"];
const BLUE: Rgb = [25, 80, 200];
const RED: Rgb = [205, 50, 45];
const GREY: Rgb = [110, 116, 128];
const GOLD: Rgb = [200, 150, 30];
const LAUNCH: i32 = 56;
const IMPACT: i32 = 82;
const SHINE: i32 = 100;

fn round(x: f64) -> i32 {
    x.round_ties_even() as i32
}
fn progress(frame: i32, start: i32, length: i32) -> f64 {
    (f64::from(frame - start) / f64::from(length)).clamp(0., 1.)
}
fn ease(p: f64) -> f64 {
    if p < 0.5 {
        2. * p * p
    } else {
        1. - 2. * (1. - p).powi(2)
    }
}
fn wave(amplitude: f64, damping: f64, letter: i32, time: i32) -> i32 {
    let phase = 0.9 * f64::from(letter) - 0.35 * f64::from(time);
    -round(amplitude * damping * (0.5 + 0.5 * phase.sin()))
}
fn flight(margin: i32, frame: i32) -> (i32, i32) {
    let p = progress(frame, LAUNCH, IMPACT - LAUNCH);
    let x = f64::from(margin + 7)
        + 14. * ease(p)
        + 2.2 * (PI * ((p - 0.55) / 0.45).clamp(0., 1.)).sin();
    let arc = if p < 0.45 {
        ((p - 0.45) / 0.45).powi(2)
    } else {
        ((p - 0.45) / 0.55).powi(3)
    };
    let wobble = 0.5 * (7. * p).sin() * (1. - p);
    (round(x), 3 - round(3. * (1. - arc) + wobble))
}
fn lighten(rgb: Rgb, amount: f64) -> Rgb {
    rgb.map(|c| round(f64::from(c) + f64::from(255 - c) * amount) as u8)
}
fn color([r, g, b]: Rgb) -> u32 {
    vt::TRUE | u32::from_be_bytes([0, r, g, b])
}

struct Canvas<'a> {
    screen: &'a mut Screen,
    x: usize,
    y: usize,
    width: i32,
    bg: u32,
    shine: Option<f64>,
}
impl Canvas<'_> {
    fn put(&mut self, x: i32, y: i32, ch: char, mut fg: Rgb) {
        if !(0..self.width).contains(&x) || !(0..ABOUT_HEIGHT as i32).contains(&y) {
            return;
        }
        if self
            .shine
            .is_some_and(|center| (f64::from(x) - center).abs() <= 2.5)
        {
            fg = lighten(fg, 0.5);
        }
        let paint = vt::Paint {
            underline: 0,
            fg: color(fg),
            bg: self.bg,
            flags: vt::BOLD,
        };
        self.screen.put(
            self.y + y as usize,
            self.x + x as usize,
            ch,
            Style::Terminal(paint),
        );
    }

    fn glyph(&mut self, (x, y): (i32, i32), glyph: Glyph, fg: Rgb, opaque: bool, flash: f64) {
        for (i, row) in glyph.iter().enumerate() {
            let gradient = 0.18 * (1. - i as f64 / (glyph.len() - 1) as f64);
            let shade = lighten(fg, (gradient + flash).min(0.85));
            for (j, ch) in row.chars().enumerate() {
                if opaque || ch != ' ' {
                    self.put(x + j as i32, y + i as i32, ch, shade);
                }
            }
        }
    }
}

pub(super) fn draw(s: &mut Screen, y: usize, x: usize, width: usize, frame: u8) {
    let f = i32::from(frame);
    let w = width as i32;
    let margin = ((w - 35) / 2).max(0);
    let shine = (SHINE..SHINE + 22)
        .contains(&f)
        .then(|| f64::from(margin - 4) + progress(f, SHINE, 22) * 43.);
    // ANSI panel backgrounds use SGR 47. Preserve the chosen theme's panel
    // colour where the editor controls it.
    let bg = if s.theme.paints_background() {
        color(s.theme.rgb(Style::Panel).1)
    } else {
        8
    };
    let mut canvas = Canvas {
        screen: s,
        x,
        y,
        width: w,
        bg,
        shine,
    };

    // The two groups enter as rigid words riding damped waves. C and M
    // slide into their final slots while the D is in the air.
    let left = 1. - (1. - progress(f, 0, 34)).powi(3);
    let right = 1. - (1. - progress(f, 6, 34)).powi(3);
    let from_left = round(f64::from(margin + 21) * (left - 1.));
    let from_right = round(f64::from(w - margin - 15) * (1. - right));
    let lift = |i| wave(2., (1. - left).powf(0.7), i, f);
    let hop = |delay| -i32::from((IMPACT + delay..IMPACT + delay + 3).contains(&f));
    let slide = round(8. * ease(progress(f, LAUNCH + 4, IMPACT - LAUNCH - 4))) - 8;
    if f < IMPACT {
        for (back, k) in [(2, 0.45), (4, 0.62), (6, 0.78)] {
            if f - back > LAUNCH {
                let (x, y) = flight(margin, f - back);
                canvas.put(x + 2, y + 2, '·', lighten(BLUE, k));
            }
        }
    }
    for (i, offset, glyph, jump) in [(0, 0, C, 0), (1, 7, M, hop(2))] {
        let x = margin + offset + if f < LAUNCH { from_left - 8 } else { slide };
        canvas.glyph((x, 3 + lift(i) + jump), glyph, BLUE, false, 0.);
    }
    for (i, offset, top, glyph, fg, delay) in [
        (0, 15, 5, E, RED, 1),
        (1, 21, 4, LOWER_D, GREY, 0),
        (2, 28, 3, I, GREY, 3),
        (3, 31, 4, T, RED, 5),
    ] {
        if i == 1 && f >= IMPACT {
            continue;
        }
        let y = top + wave(2.4, (1. - right).powf(0.7), i, f - 6) + hop(delay);
        canvas.glyph((margin + offset + from_right, y), glyph, fg, false, 0.);
    }
    let squash = (IMPACT..IMPACT + 4).contains(&f);
    let pos = if f < LAUNCH {
        (margin + 7 + from_left, 3 + lift(2))
    } else if f < IMPACT {
        flight(margin, f)
    } else {
        (margin + 21, 3 + i32::from(squash))
    };
    canvas.glyph(
        pos,
        D,
        BLUE,
        (LAUNCH..IMPACT).contains(&f),
        if squash { 0.3 } else { 0. },
    );

    let elapsed = f - IMPACT;
    if (0..12).contains(&elapsed) {
        let time = f64::from(elapsed) * 0.9;
        for (life, vx, vy, ch) in [
            (10, -1.1, -0.9, '▪'),
            (8, -0.7, -1.2, '·'),
            (11, -0.3, -0.5, '·'),
            (9, 0.5, -1.1, '·'),
            (11, 1., -0.8, '▪'),
            (8, 1.4, -0.4, '·'),
        ] {
            if elapsed < life {
                let x = margin + if vx < 0. { 20 } else { 27 } + round(vx * time);
                let y = 6 + round(vy * time + 0.22 * time * time);
                let fg = if elapsed * 2 >= life {
                    lighten(GREY, 0.55)
                } else {
                    GREY
                };
                canvas.put(x, y, ch, fg);
            }
        }
    }
    for (x, y, offset) in [(3, 1, 3), (19, 0, 9), (33, 1, 15)] {
        if (SHINE + offset..SHINE + offset + 4).contains(&f) {
            canvas.put(margin + x, y, '✦', GOLD);
        }
    }
}
