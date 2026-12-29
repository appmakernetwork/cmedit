//! Reduce NUL-delimited Git status records to one badge per direct child.
//! Paths stay in their filesystem encoding. A deep subtree never becomes
//! a retained list of filenames.
use super::{Entry, Kind};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum State {
    Ignored = 1,
    Untracked,
    Staged,
    Modified,
    Conflict,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Badge {
    pub state: State,
    pub inside: bool,
}
impl Badge {
    pub fn id(self) -> u32 {
        self.state as u32 + 5 * u32::from(self.inside)
    }
    pub fn letter(self) -> char {
        if self.inside {
            return '●';
        }
        match self.state {
            State::Ignored => ' ',
            State::Untracked => 'U',
            State::Staged => 'A',
            State::Modified => 'M',
            State::Conflict => '!',
        }
    }
    pub fn label(self) -> &'static str {
        match (self.state, self.inside) {
            (State::Ignored, _) => "ignored",
            (State::Untracked, false) => "untracked",
            (State::Staged, false) => "staged",
            (State::Modified, false) => "modified",
            (State::Conflict, false) => "conflicted",
            (State::Untracked, true) => "untracked files inside",
            (State::Staged, true) => "staged changes inside",
            (State::Modified, true) => "changes inside",
            (State::Conflict, true) => "conflicts inside",
        }
    }
    pub(crate) fn summary(self) -> String {
        if self.state == State::Ignored {
            "Git · ignored".into()
        } else {
            format!("Git {} · {}", self.letter(), self.label())
        }
    }
    pub(crate) fn explanation(self) -> &'static str {
        match (self.state, self.inside) {
            (State::Ignored, _) => "Git ignores this item.",
            (State::Untracked, false) => "Git isn't tracking this item.",
            (State::Staged, false) => "Ready for the next commit.",
            (State::Modified, false) => "There are unstaged edits.",
            (State::Conflict, false) => "A merge conflict needs resolving.",
            (State::Untracked, true) => "This folder has untracked files.",
            (State::Staged, true) => "Files here are ready to commit.",
            (State::Modified, true) => "Files here have unstaged edits.",
            (State::Conflict, true) => "Files here have merge conflicts.",
        }
    }
}
fn classify(pair: &[u8]) -> Option<State> {
    Some(match pair {
        b"DD" | b"AU" | b"UD" | b"UA" | b"DU" | b"AA" | b"UU" => State::Conflict,
        b"??" => State::Untracked,
        b"!!" => State::Ignored,
        [_, b'M' | b'D' | b'T'] => State::Modified,
        [b'M' | b'A' | b'D' | b'R' | b'C' | b'T', _] => State::Staged,
        _ => return None,
    })
}
#[derive(Default, Debug, PartialEq, Eq)]
pub struct Marks {
    by_name: HashMap<Vec<u8>, Badge>,
    inherited: Option<Badge>,
}
impl Marks {
    pub fn badge(&self, file: &Entry) -> Option<Badge> {
        if file.search_hit
            || file.kind == Kind::Parent
            || file.path.as_os_str().as_encoded_bytes().ends_with(&[0])
        {
            return None;
        }
        self.by_name
            .get(file.path.file_name()?.as_encoded_bytes())
            .copied()
            .or(self.inherited)
    }
    pub fn parse(prefix: &[u8], bytes: &[u8]) -> Self {
        let mut result = Self::default();
        let mut records = bytes.split_inclusive(|b| *b == 0);
        while let Some(raw) = records.next() {
            let Some(item) = raw.strip_suffix(&[0]) else {
                break;
            };
            if item.len() < 4 || item[2] != b' ' {
                continue;
            }
            if item[..2].iter().any(|c| matches!(c, b'R' | b'C'))
                && !records.next().is_some_and(|v| v.ends_with(&[0]))
            {
                break;
            }
            let Some(state) = classify(&item[..2]) else {
                continue;
            };
            let path = &item[3..];
            if let Some(relative) = path.strip_prefix(prefix)
                && !relative.is_empty()
            {
                let end = relative
                    .iter()
                    .position(|&b| b == b'/')
                    .unwrap_or(relative.len());
                let inside = end + 1 < relative.len();
                if end == 0 || inside && state == State::Ignored || end > 4096 {
                    continue;
                }
                let name = &relative[..end];
                let badge = Badge { state, inside };
                if let Some(prev) = result.by_name.get_mut(name) {
                    if (prev.inside && !inside) || (prev.inside == inside && state > prev.state) {
                        *prev = badge
                    }
                } else if result.by_name.len() < 20_000 {
                    result.by_name.insert(name.to_vec(), badge);
                }
            } else if path.ends_with(b"/")
                && prefix.starts_with(path)
                && matches!(state, State::Ignored | State::Untracked)
                && result.inherited.is_none_or(|b| state > b.state)
            {
                result.inherited = Some(Badge {
                    state,
                    inside: false,
                })
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_record_wins_and_ignored_descendants_do_not_colour_the_parent() {
        let records=b" M src/lib.rs\0A  src/sub/staged\0UU src/sub/conflict\0!! src/empty/foo\0?? src/other/\0 M src/other/a\0?? src/new file\none\0R  src/moved\0 M src/old\0?? src/partial";
        let m = Marks::parse(b"src/", records);
        let badge = |s: &str| m.by_name.get(s.as_bytes()).map(|b| (b.state, b.inside));
        assert_eq!(badge("lib.rs"), Some((State::Modified, false)));
        assert_eq!(badge("sub"), Some((State::Conflict, true)));
        assert_eq!(badge("empty"), None);
        assert_eq!(badge("other"), Some((State::Untracked, false)));
        assert_eq!(badge("new file\none"), Some((State::Untracked, false)));
        assert_eq!(badge("moved"), Some((State::Staged, false)));
        assert_eq!(badge("old"), None);
        assert_eq!(badge("partial"), None);
        assert_eq!(
            Marks::parse(b"src/other/", records)
                .inherited
                .unwrap()
                .state,
            State::Untracked
        );
        assert_eq!(classify(b"MM"), Some(State::Modified));
        assert_eq!(classify(b"M "), Some(State::Staged));
        assert_eq!(classify(b"AA"), Some(State::Conflict));
    }
    #[test]
    fn retain_only_the_first_component_of_a_deep_tree() {
        let records = b" M src/sub/file\nwith\xffbytes\0".repeat(10000);
        assert_eq!(Marks::parse(b"src/", &records).by_name.len(), 1);
        assert_eq!(Marks::parse(b"other/", &records), Marks::default());
    }
}

#[cfg(test)]
#[path = "../../tests/original/badges.rs"]
pub(crate) mod original_badges;
