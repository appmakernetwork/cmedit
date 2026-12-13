//! Only positive terminal replies enable pixel output. A terminal that
//! ignores every probe stays on the cell renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Kitty,
    Sixel,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Caps {
    pub pixel_mode: Option<bool>,
    pub blue: Option<[u8; 3]>,
    pub rep: bool,
    pub scroll: bool,
    kitty: bool,
    kitty_anim: bool,
    window: bool,
    transfer: bool,
    sixel: bool,
    cell: Option<(usize, usize)>,
}
impl Caps {
    /// Native pixels are consumed by the local compositor. No capability
    /// negotiation, escape sequences or file transfer reach stdout.
    pub fn window(cell: (usize, usize)) -> Self {
        Self {
            window: true,
            pixel_mode: Some(true),
            kitty: true,
            cell: Some(cell),
            ..Self::default()
        }
    }
    pub fn windowed(self) -> bool {
        self.window
    }
    pub fn receive(&mut self, reply: &str) {
        let s = reply.trim_end_matches(['\x1b', '\\', '\x07']);
        if let Some(rgb) = s.strip_prefix("]4;4;rgb:") {
            let mut parts = rgb.split('/');
            let mut values = [0; 3];
            for v in &mut values {
                let Some(ch) = parts.next().filter(|s| {
                    (1..=4).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit())
                }) else {
                    return;
                };
                *v = (u32::from_str_radix(ch, 16).unwrap() * 255 / ((1 << (4 * ch.len())) - 1))
                    as u8;
            }
            if parts.next().is_none() {
                self.blue = Some(values);
            }
        }
        if let Some(v) = s.strip_prefix("P>|") {
            self.kitty_anim = v
                .get(..5)
                .is_some_and(|name| name.eq_ignore_ascii_case("kitty"));
            self.transfer = crate::transfer::supported(v)
        }
        if let Some(cpr) = s.strip_prefix("[?1;").and_then(|s| s.strip_suffix('R')) {
            match cpr.split(';').next() {
                Some("5") => self.rep = true,
                Some("3") => self.rep = false,
                _ => {}
            }
        }
        match s {
            "[?1016;1$y" => self.pixel_mode = Some(true),
            "[?1016;2$y" => self.pixel_mode = Some(false),
            "[?1016;0$y" | "[?1016;3$y" | "[?1016;4$y" => self.pixel_mode = None,
            _ => {}
        }
        if s == "_Gi=31;OK" {
            self.kitty = true
        }
        if let Some(args) = s.strip_prefix("[?").and_then(|s| s.strip_suffix('c')) {
            self.scroll |= matches!(
                args.split(';').next(),
                Some("1" | "6" | "62" | "63" | "64" | "65")
            );
            self.sixel |= args.split(';').skip(1).any(|a| a == "4")
        }
        if let Some((h, w)) = s
            .strip_prefix("[6;")
            .and_then(|s| s.strip_suffix('t'))
            .and_then(|s| s.split_once(';'))
            && let (Ok(w), Ok(h)) = (w.parse::<usize>(), h.parse::<usize>())
            && (1..=128).contains(&w)
            && (1..=256).contains(&h)
        {
            self.cell = Some((w, h))
        }
    }
    /// A positive graphics probe alone also matches terminals that implement
    /// static kitty images but ignore frame and animation control commands.
    pub(crate) fn kitty_animation(self) -> bool {
        self.kitty && self.kitty_anim && !self.window
    }
    pub fn transfer(self) -> bool {
        self.transfer && cfg!(unix)
    }
    pub fn cell_size(self) -> Option<(usize, usize)> {
        self.cell
    }
    pub fn pixels(self) -> Option<(Protocol, usize, usize)> {
        let (w, h) = self.cell?;
        let p = if self.kitty {
            Protocol::Kitty
        } else if self.sixel {
            Protocol::Sixel
        } else {
            return None;
        };
        Some((p, w, h))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_reply_scales_channels_without_accepting_partial_colours() {
        let mut caps = Caps::default();
        caps.receive("]4;4;rgb:8181/a2a2/bebe\x1b\\");
        assert_eq!(caps.blue, Some([129, 162, 190]));
        for malformed in ["]4;4;rgb:ff/ff", "]4;4;rgb:0/0/0/0", "]4;5;rgb:ff/ff/ff"] {
            caps.receive(malformed);
            assert_eq!(caps.blue, Some([129, 162, 190]));
        }
    }
    #[test]
    fn graphics_require_explicit_confirmation() {
        let mut c = Caps::default();
        for s in ["_Gi=31;ERROR", "_Gi=32;OK", "[?4;22c", "[6;16;8t"] {
            c.receive(s)
        }
        assert_eq!(c.pixels(), None);
        c.receive("[?62;4;22c");
        assert_eq!(c.pixels(), Some((Protocol::Sixel, 8, 16)));
        c.receive("_Gi=31;OK\x1b\\");
        assert_eq!(c.pixels(), Some((Protocol::Kitty, 8, 16)));
    }
}
