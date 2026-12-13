use super::{Editor, Effect};
use crate::{
    config::Config,
    input::Key,
    settings::{Decision, Settings},
};

impl Editor {
    pub(super) fn settings_key(&mut self, key: Key) -> Vec<Effect> {
        let Some(mut settings) = self.settings.take() else {
            self.settings = Some(Settings::new(&self.config));
            return vec![];
        };
        match settings.update(key, self.rows, self.cols) {
            Decision::Save => {
                self.settings = Some(settings);
                return vec![Effect::SaveSettings];
            }
            Decision::Cancel => self.apply_view(settings.original),
            Decision::Preview => {
                let mut live = settings.draft.clone();
                live.journal = settings.original.journal;
                live.auto_reload = settings.original.auto_reload;
                self.apply_view(live);
                self.settings = Some(settings);
            }
        }
        vec![]
    }
    pub fn settings_saved(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if let Some(settings) = self.settings.take() {
                    self.apply_view(settings.draft);
                    self.status = "Settings saved".into()
                }
            }
            Err(msg) => {
                if let Some(settings) = self.settings.as_mut() {
                    settings.error = msg
                }
            }
        }
    }
    pub(super) fn apply_view(&mut self, cfg: Config) {
        let reflow = cfg.graphics != self.config.graphics
            || cfg.prose != self.config.prose
            || cfg.prose_preview != self.config.prose_preview
            || cfg.text_font != self.config.text_font
            || cfg.wrap != self.config.wrap
            || cfg.tab_width != self.config.tab_width
            || cfg.numbers != self.config.numbers
            || cfg.vertical_bar != self.config.vertical_bar;
        if self.config.folder_follow != cfg.folder_follow {
            self.follow_override = None;
        }
        self.config = cfg;
        if reflow {
            self.prose_cache.clear();
            self.prose_column = None;
            for doc in &mut self.docs {
                doc.scroll_px = 0;
                doc.top.segment = 0;
                doc.left = 0;
            }
            let v = self.layout().view;
            self.doc_mut().update_desired(v);
        }
        self.ensure_visible()
    }
}

/// Terminal colour replies can use one through four hex digits per channel.
pub(super) fn background(reply: &str) -> Option<bool> {
    let rgb = reply
        .strip_prefix("]11;rgb:")?
        .trim_end_matches(['\x1b', '\\', '\x07']);
    let mut channels = rgb.split('/');
    let mut read = || {
        let s = channels.next()?;
        if !(1..=4).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let val = u32::from_str_radix(s, 16).ok()?;
        Some(255 * val / ((1 << (4 * s.len())) - 1))
    };
    let y = 299 * read()? + 587 * read()? + 114 * read()?;
    channels.next().is_none().then_some(y >= 128_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Nav;
    #[test]
    fn escape_reverts_and_recovery_preview_is_safe() {
        let cfg = Config::default();
        let mut e = Editor::new(25, 80, cfg.clone());
        e.update(Key::Ctrl(','));
        for _ in 0..4 {
            e.update(Key::Nav(Nav::Down, Default::default()));
        }
        e.update(Key::Char(' '));
        assert!(e.config.wrap);
        for _ in 0..8 {
            e.update(Key::Nav(Nav::Down, Default::default()));
        }
        e.update(Key::Char(' '));
        assert!(e.config.journal);
        assert!(!e.settings.as_ref().unwrap().draft.journal);
        e.update(Key::Esc);
        assert_eq!(e.config, cfg);
        assert!(e.settings.is_none());
    }
    #[test]
    fn light_and_dark() {
        assert_eq!(background("]11;rgb:ffff/ffff/ffff\x1b\\"), Some(true));
        assert_eq!(background("]11;rgb:1/20/0333\x07"), Some(false));
        assert_eq!(background("]11;rgb:gg/00/ab"), None);
        assert_eq!(background("]10;rgb:ee/ee/ee"), None);
    }
}
