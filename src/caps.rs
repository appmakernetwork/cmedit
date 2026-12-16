//! Only positive terminal replies enable pixel output. A terminal that
//! ignores every probe stays on the cell renderer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Kitty,
    Sixel,
}
/// Maximum number of samples in a still image sent to the terminal.
/// Kitty's placement can span more pixels than its uploaded raster.
pub(crate) const VECTOR_PIXELS: usize = 1_200_000;
pub(crate) const STILL_PIXELS: usize = 2 * 1024 * 1024;

/// The sixteen ANSI slots are reported independently. Keep the same
/// per-slot fallback as the original graphical compositor (termRGB).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TerminalColors {
    pub ansi: [[u8; 3]; 16],
    pub background: Option<[u8; 3]>,
}
impl Default for TerminalColors {
    fn default() -> Self {
        Self {
            ansi: [
                [0, 0, 0],
                [205, 0, 0],
                [0, 205, 0],
                [205, 205, 0],
                [0, 0, 238],
                [205, 0, 205],
                [0, 205, 205],
                [229, 229, 229],
                [127, 127, 127],
                [255, 0, 0],
                [0, 255, 0],
                [255, 255, 0],
                [92, 92, 255],
                [255, 0, 255],
                [0, 255, 255],
                [255, 255, 255],
            ],
            background: None,
        }
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Caps {
    pub pixel_mode: Option<bool>,
    fixed_pixels: bool,
    pub(crate) colors: TerminalColors,
    pub rep: bool,
    pub(crate) undercurl: bool,
    pub scroll: bool,
    kitty: bool,
    zlib: bool,
    kitty_anim: bool,
    pub extended_keys: bool,
    window: bool,
    transfer: bool,
    sixel: bool,
    cell: Option<(usize, usize)>,
    fallback_cell: Option<(usize, usize)>,
    area_cell: Option<(usize, usize)>,
}
impl Caps {
    /// Native pixels are consumed by the local compositor. No capability
    /// negotiation, escape sequences or file transfer reach stdout.
    pub fn window(cell: (usize, usize)) -> Self {
        Self {
            window: true,
            pixel_mode: Some(true),
            kitty: true,
            extended_keys: true,
            cell: Some(cell),
            ..Self::default()
        }
    }
    pub fn windowed(self) -> bool {
        self.window
    }
    /// Some hosts answer XTWINOPS 14 (text area in pixels) but ignore
    /// XTWINOPS 16 (cell size). The area is the least precise source and
    /// cannot itself establish graphics support.
    pub(crate) fn screen_reply(&mut self, reply: &str, rows: usize, cols: usize) {
        if let Some((width, height)) = dimensions(reply, "[4;") {
            if rows > 0
                && cols > 0
                && let Some(size) = valid_cell((width / cols, height / rows))
            {
                self.area_cell = Some(size);
            }
        } else {
            self.receive(reply);
        }
    }
    pub fn receive(&mut self, reply: &str) {
        let s = reply.trim_end_matches(['\x1b', '\\', '\x07']);
        if let Some(changes) = s.strip_prefix("]4;").and_then(palette_changes) {
            for (slot, color) in self.colors.ansi.iter_mut().zip(changes) {
                if let Some(rgb) = color {
                    *slot = rgb;
                }
            }
        }
        if let Some(bg) = s.strip_prefix("]11;").and_then(osc_color) {
            self.colors.background = Some(bg);
        }
        if let Some(flags) = s.strip_prefix("[?").and_then(|s| s.strip_suffix('u'))
            && flags.parse::<u32>().is_ok()
        {
            self.extended_keys = true;
        }
        if let Some(v) = s.strip_prefix("P>|") {
            // Keep colon SGR forms off unknown terminals. Some older
            // parsers read 4:3 as underline followed by italic.
            let name = v.to_ascii_lowercase();
            self.undercurl |= [
                "kitty",
                "wezterm",
                "ghostty",
                "foot",
                "iterm2",
                "contour",
                "vte",
                "alacritty",
                "cmedit",
            ]
            .iter()
            .any(|supported| name.contains(supported));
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
        if s.starts_with("[?1016;") && s.ends_with("$y") {
            self.fixed_pixels = s == "[?1016;3$y";
        }
        match s {
            "[?1016;1$y" => self.pixel_mode = Some(true),
            "[?1016;2$y" => self.pixel_mode = Some(false),
            "[?1016;0$y" | "[?1016;3$y" | "[?1016;4$y" => self.pixel_mode = None,
            _ => {}
        }
        match kitty_reply(s) {
            Some((31, ok)) => self.kitty = ok,
            Some((33, ok)) => self.zlib = ok,
            _ => {}
        }
        if let Some(args) = s.strip_prefix("[?").and_then(|s| s.strip_suffix('c')) {
            self.scroll |= matches!(
                args.split(';').next(),
                Some("1" | "6" | "62" | "63" | "64" | "65")
            );
            self.sixel |= args.split(';').skip(1).any(|a| a == "4")
        }
        if let Some(size) = dimensions(s, "[6;").and_then(valid_cell) {
            self.cell = Some(size)
        }
    }
    /// A positive graphics probe alone also matches terminals that implement
    /// static kitty images but ignore frame and animation control commands.
    pub(crate) fn kitty_animation(self) -> bool {
        self.kitty && self.kitty_anim && !self.window
    }
    pub(crate) fn kitty_zlib(self) -> bool {
        self.kitty && self.zlib && !self.window
    }
    pub(crate) fn reports_pixels(self) -> bool {
        self.fixed_pixels || self.pixel_mode == Some(true)
    }
    pub fn transfer(self) -> bool {
        self.transfer && cfg!(unix)
    }
    pub(crate) fn set_fallback_cell(&mut self, (w, h): (usize, usize)) {
        let next = valid_cell((w, h));
        // A font or DPI change can leave the grid dimensions untouched.
        // A previous CSI 16t answer is stale once the ioctl metrics move.
        // Ignore zero sizes reported by multiplexers and transient resizes.
        if next.is_some() && self.fallback_cell != next {
            self.cell = None;
            self.fallback_cell = next;
        }
    }
    // Exercise downstream layout bounds independently of probe validation.
    #[cfg(test)]
    pub(crate) fn force_cell(&mut self, dimensions: (usize, usize)) {
        self.cell = Some(dimensions);
    }
    pub fn cell_size(self) -> Option<(usize, usize)> {
        self.cell.or(self.fallback_cell).or(self.area_cell)
    }
    pub(crate) fn has_graphics(self) -> bool {
        self.kitty || self.sixel
    }
    pub fn pixels(self) -> Option<(Protocol, usize, usize)> {
        let (w, h) = self.cell_size()?;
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

fn dimensions(s: &str, prefix: &str) -> Option<(usize, usize)> {
    let (h, w) = s.strip_prefix(prefix)?.strip_suffix('t')?.split_once(';')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

fn valid_cell((w, h): (usize, usize)) -> Option<(usize, usize)> {
    ((1..=128).contains(&w) && (1..=256).contains(&h)).then_some((w, h))
}

/// i= may share an APC with placement and image numbers. The terminal
/// driver handles local replies only when it actually owns a pending probe.
pub(crate) fn kitty_reply(s: &str) -> Option<(u8, bool)> {
    let (params, msg) = s
        .trim_end_matches(['\x1b', '\\', '\x07'])
        .strip_prefix("_G")?
        .split_once(';')?;
    let mut fields = params
        .split(',')
        .filter_map(|field| field.strip_prefix("i="));
    let value = fields.next()?;
    if fields.next().is_some() || !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let id @ 31..=33 = value.parse().ok()? else {
        return None;
    };
    Some((id, msg == "OK"))
}

/// Some terminals combine several OSC 4 index/colour pairs. An odd
/// number of fields is incomplete. Unknown slots in a valid batch are
/// harmless, but an entirely unusable packet is not a capability reply.
pub(crate) fn palette_changes(spec: &str) -> Option<[Option<[u8; 3]>; 16]> {
    let mut changes = [None; 16];
    let mut fields = spec.split(';');
    while let Some(index) = fields.next() {
        let value = fields.next()?;
        if index.bytes().all(|b| b.is_ascii_digit())
            && let Ok(i @ 0..16) = index.parse::<usize>()
            && let Some(rgb) = osc_color(value)
        {
            changes[i] = Some(rgb);
        }
    }
    changes.iter().any(Option::is_some).then_some(changes)
}

/// Decode an OSC colour value without retaining any of its escape sequence.
pub(crate) fn osc_color(spec: &str) -> Option<[u8; 3]> {
    if let Some(hex) = spec.strip_prefix('#') {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        return Some([r, g, b]);
    }
    let mut parts = spec.strip_prefix("rgb:")?.split('/');
    let mut values = [0; 3];
    for v in &mut values {
        let ch = parts
            .next()
            .filter(|s| (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let max = (1 << (4 * ch.len())) - 1;
        *v = ((u32::from_str_radix(ch, 16).ok()? * 255 + max / 2) / max) as u8;
    }
    parts.next().is_none().then_some(values)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_text_area_reply_is_bounded_and_last_in_priority() {
        let mut c = Caps::default();
        for malformed in ["[4;1;89t", "[4;10000;99999999t", "[4;450;800;1t"] {
            c.screen_reply(malformed, 25, 80);
        }
        c.screen_reply("[4;450;800t", 0, 0);
        assert_eq!(c.cell_size(), None);
        c.screen_reply("[4;451;801t", 25, 80);
        assert_eq!(c.cell_size(), Some((10, 18)));
        assert!(c.pixels().is_none());
        c.receive("_Gi=31;OK");
        assert_eq!(c.pixels(), Some((Protocol::Kitty, 10, 18)));
        c.screen_reply("[4;400;720t", 25, 80);
        assert_eq!(c.cell_size(), Some((9, 16)));
        c.set_fallback_cell((7, 14));
        c.screen_reply("[4;450;800t", 25, 80);
        assert_eq!(c.cell_size(), Some((7, 14)));
        c.screen_reply("[6;20;12t", 25, 80);
        c.screen_reply("[4;450;800t", 25, 80);
        assert_eq!(c.cell_size(), Some((12, 20)));
        c.set_fallback_cell((6, 12));
        assert_eq!(c.cell_size(), Some((6, 12)));
    }
    #[test]
    fn palette_reply_scales_channels_without_accepting_partial_colours() {
        let mut caps = Caps::default();
        caps.receive("]4;4;rgb:8181/a2a2/bebe\x1b\\");
        assert_eq!(caps.colors.ansi[4], [129, 162, 190]);
        for malformed in ["]4;4;rgb:ff/ff", "]4;4;rgb:0/0/0/0", "]4;5;rgb:ff/ff/ff"] {
            caps.receive(malformed);
            assert_eq!(caps.colors.ansi[4], [129, 162, 190]);
        }
        caps.receive("]4;1;#abcdef;15;rgb:0101/0000/ffff;16;#000000\x07");
        assert_eq!(caps.colors.ansi[1], [171, 205, 239]);
        assert_eq!(caps.colors.ansi[15], [1, 0, 255]);
        caps.receive("]4;1;#123456\x1b\\");
        caps.receive("]4;+1;#abcdef\x07");
        caps.receive("]4;1;#abcdef;trailing\x07");
        assert_eq!(caps.colors.ansi[1], [18, 52, 86]);
        caps.receive("]11;rgb:12/23/34\x07");
        caps.receive("]11;rgb:0/0\x07");
        assert_eq!(caps.colors.background, Some([18, 35, 52]));
    }
    #[test]
    fn independent_graphics_probes_accept_reordered_exact_ids() {
        for s in [
            "_Gi=310;OK",
            "_Gi=+31;OK",
            "_GI=31;OK",
            "_Gi=31,i=33;OK",
            "_Gp=31;OK",
        ] {
            assert_eq!(kitty_reply(s), None);
        }
        assert_eq!(kitty_reply("_Gp=1,i=32;OK\x1b\\"), Some((32, true)));
        assert_eq!(kitty_reply("_Gi=32;ENOENT"), Some((32, false)));
        let mut c = Caps::default();
        c.receive("_Gi=33,I=7;OK");
        assert!(!c.kitty_zlib());
        c.receive("_Gi=31,p=0;OK");
        assert!(c.kitty_zlib());
        c.receive("_Gi=33;OK invalid");
        assert!(!c.kitty_zlib());
        assert!(c.kitty);
        c.receive("_Gi=31;ERROR");
        assert!(!c.kitty);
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
