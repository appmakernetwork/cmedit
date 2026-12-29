//! The breadcrumb, search field, history and zoom controls share one
//! physical row. Hit tests use exactly the spans used for painting.
use super::Folder;
use crate::{dialog::Rect, editor::Layout, width};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Header {
    pub nav: Option<Rect>,
    pub path: Rect,
    pub search: Option<Rect>,
    pub zoom: Option<Rect>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Hit {
    Back,
    Forward,
    Search,
    ZoomOut,
    ZoomIn,
    Path,
    Crumb(usize),
    Separator(usize),
    None,
}

type Crumb = (usize, String, PathBuf);

impl Header {
    pub(crate) fn new(l: Layout) -> Self {
        let left = l.left;
        let w = l.view.width;
        let right = left + w;
        let rect = |x, w| Rect {
            x,
            y: l.top,
            w,
            h: 1,
        };
        let nav = (w >= 24).then(|| rect(left + 1, 6));
        let zoom = (w >= 40).then(|| rect(right - 6, 6));
        let end = zoom.map_or(right, |r| r.x - 1);
        let search = (w >= 30).then(|| {
            let n = (w / 3).clamp(12, 32);
            rect(end - n, n)
        });
        let x = nav.map_or(left + 1, |r| r.x + r.w + 1);
        let space = search.map_or(end, |r| r.x).saturating_sub(x);
        let path = rect(x, space.saturating_sub(2).max(1).min(space));
        Self {
            nav,
            path,
            search,
            zoom,
        }
    }

    pub fn hit(self, x: usize, crumbs: &[Crumb]) -> Hit {
        let y = self.path.y;
        if let Some(r) = self.nav.filter(|r| r.contains(x, y)) {
            return if x < r.x + 3 { Hit::Back } else { Hit::Forward };
        }
        if self.search.is_some_and(|r| r.contains(x, y)) {
            return Hit::Search;
        }
        if let Some(r) = self.zoom.filter(|r| r.contains(x, y)) {
            return if x < r.x + 3 {
                Hit::ZoomOut
            } else {
                Hit::ZoomIn
            };
        }
        if !(self.path.x..self.path.x + self.path.w + 2).contains(&x) {
            return Hit::None;
        }
        for (i, (start, label, _)) in crumbs.iter().enumerate() {
            let end = start + width::cells(label);
            if (*start..end).contains(&x) {
                return Hit::Crumb(i);
            }
            let sep = if i + 1 == crumbs.len() { 2 } else { 3 };
            if (end..end + sep).contains(&x) {
                return Hit::Separator(i);
            }
        }
        if self.path.contains(x, y) {
            Hit::Path
        } else {
            Hit::None
        }
    }
}

impl Folder {
    pub(crate) fn header(&self, l: Layout) -> Header {
        let mut hd = Header::new(l);
        // A narrow window can still open Search with the keyboard.
        if hd.search.is_none() && self.search_focused() && hd.path.w > 0 {
            hd.search = Some(hd.path);
            hd.path.w = 0;
        }
        hd
    }

    pub fn crumbs(&self, l: Layout) -> Vec<Crumb> {
        let path = self.header(l).path;
        if path.w == 0 {
            return vec![];
        }
        let mut parts = Vec::new();
        for p in self.dir.ancestors() {
            let home = self.home.as_deref() == Some(p);
            let label = if home {
                "~".to_owned()
            } else {
                p.file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            };
            parts.push((label, p));
            if home {
                break;
            }
        }
        parts.reverse();
        fit(parts, path)
    }
}

fn fit(mut parts: Vec<(String, &Path)>, area: Rect) -> Vec<Crumb> {
    let cost = |s: &str| width::cells(s) + 3; // includes " › "
    let n = parts.len();
    // The last separator is two cells. Keep the root and as many trailing
    // components as can fit. The ellipsis names the nearest hidden parent
    // so navigating, dropping and listing its children all still work.
    if n > 1 && parts.iter().map(|(s, _)| cost(s)).sum::<usize>() > area.w + 1 {
        let mut keep = n - 1;
        let mut used = cost(&parts[0].0) + cost("…") + cost(&parts[keep].0) - 1;
        if n > 2 && used <= area.w {
            while keep > 2 {
                let more = cost(&parts[keep - 1].0);
                if used + more > area.w {
                    break;
                }
                used += more;
                keep -= 1;
            }
            parts.drain(1..keep - 1);
            parts[1].0 = "…".into();
        } else if area.w >= 7 {
            parts.drain(..n - 2);
            parts[0].0 = "…".into();
        } else {
            parts.drain(..n - 1);
        }
    }
    let mut x = area.x;
    parts
        .into_iter()
        .map(|(mut name, path)| {
            let room = (area.x + area.w).saturating_sub(x + 2).max(1);
            if width::cells(&name) > room {
                name = format!("…{}", width::suffix(&name, room - 1));
            }
            let at = x;
            x += cost(&name);
            (at, name, path.to_path_buf())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    fn layout() -> Layout {
        let mut l = Editor::new(24, 106, Default::default()).layout();
        l.left = 5;
        l.view.width = 100;
        l
    }

    #[test]
    fn header_breakpoints_and_all_hit_boxes_follow_the_reference() {
        let mut l = layout();
        let hd = Header::new(l);
        let mut f = Folder::new("/home/ben/work/cmedit".into());
        f.home = Some("/home/ben".into());
        let items = f.crumbs(l);
        assert_eq!(
            items
                .iter()
                .map(|(_, label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["~", "work", "cmedit"]
        );
        assert_eq!(
            hd.nav.unwrap(),
            Rect {
                x: 6,
                y: 1,
                w: 6,
                h: 1
            }
        );
        assert_eq!(
            hd.path,
            Rect {
                x: 13,
                y: 1,
                w: 51,
                h: 1
            }
        );
        assert_eq!(
            hd.search.unwrap(),
            Rect {
                x: 66,
                y: 1,
                w: 32,
                h: 1
            }
        );
        assert_eq!(
            hd.zoom.unwrap(),
            Rect {
                x: 99,
                y: 1,
                w: 6,
                h: 1
            }
        );
        for (x, want) in [
            (5, Hit::None),
            (6, Hit::Back),
            (11, Hit::Forward),
            (13, Hit::Crumb(0)),
            (16, Hit::Separator(0)),
            (17, Hit::Crumb(1)),
            (22, Hit::Separator(1)),
            (30, Hit::Separator(2)),
            (31, Hit::Separator(2)),
            (32, Hit::Path),
            (64, Hit::None),
            (66, Hit::Search),
            (97, Hit::Search),
            (98, Hit::None),
            (99, Hit::ZoomOut),
            (101, Hit::ZoomOut),
            (102, Hit::ZoomIn),
            (104, Hit::ZoomIn),
            (105, Hit::None),
        ] {
            assert_eq!(hd.hit(x, &items), want, "column {x}");
        }
        assert_eq!(hd.hit(13, &[]), Hit::Path);
        for w in 1..210 {
            l.view.width = w;
            let hd = Header::new(l);
            assert_eq!(hd.nav.is_some(), w >= 24);
            assert_eq!(hd.search.is_some(), w >= 30);
            assert_eq!(hd.zoom.is_some(), w >= 40);
            let mut right = l.left;
            for rect in [hd.nav, Some(hd.path), hd.search, hd.zoom]
                .into_iter()
                .flatten()
            {
                assert!(rect.x >= right, "overlap at {w}");
                right = rect.x + rect.w;
                assert!(right <= l.left + w);
            }
        }
    }

    #[test]
    fn collapsed_crumbs_keep_their_real_drop_target_and_never_cover_controls() {
        let mut l = layout();
        let mut f =
            Folder::new("/home/me/a/bbbbbbbb/cccccccc/dddddddd/eeeeeeee/ffffffff/gggggggg".into());
        f.home = Some("/home/me".into());
        l.view.width = 70;
        let items = f.crumbs(l);
        assert_eq!(items[0].1, "~");
        assert_eq!(items[1].1, "…");
        assert_eq!(items[2].2.parent(), Some(items[1].2.as_path()));
        assert_eq!(items.last().unwrap().2, f.dir);
        f.dir.push("日本語🙂e\u{301}非常に長い名前".repeat(8));
        for w in 8..210 {
            l.view.width = w;
            let hd = f.header(l);
            let crumbs = f.crumbs(l);
            let (x, name, path) = crumbs.last().unwrap();
            assert_eq!(path, &f.dir);
            assert!(
                *x + width::cells(name) <= hd.path.x + hd.path.w,
                "{w}: {name}"
            );
            for (i, (x, label, _)) in crumbs.iter().enumerate() {
                assert_eq!(hd.hit(*x, &crumbs), Hit::Crumb(i));
                assert_eq!(
                    hd.hit(*x + width::cells(label) + 1, &crumbs),
                    Hit::Separator(i)
                );
            }
        }
    }
}
