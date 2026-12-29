//! Executable counterparts of the numbered checks in CMeDit's test/*.hs.
//! Each original ID can be reached once. An empty slot is never a pass.
use std::{
    fmt::{Debug, Write},
    panic::Location,
};

pub(crate) mod allocation;
mod buffer;
mod config;
mod control;
mod conversion;
pub(crate) mod couple;
mod csv;
pub(crate) mod dir_view;
pub(crate) mod editor;
pub(crate) mod encode;
mod files;
pub(crate) mod folder_pixels;
mod globs;
mod icons;
pub(crate) mod image_view;
mod images;
mod input;
mod jpeg;
mod lines;
pub(crate) mod panel;
mod quick_look;
mod retention;
mod search;
mod sixel;
mod syntax;
mod tree;
mod vt_keys;
mod vt_memory;
mod vt_screen;
mod width;
pub(crate) mod xfer;

const INVENTORY: &str = include_str!("../../docs/parity/assertions.tsv");
const KNOWN: &str = include_str!("known.tsv");
const COUNT: usize = 10_412;

/// One directory per invocation. Never reuse an existing file or directory.
pub(crate) struct Scratch(pub(crate) std::path::PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        Self::under(&std::env::temp_dir())
    }
    pub(crate) fn under(parent: &std::path::Path) -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = parent.join(format!("cmedit-original-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub(crate) fn file(&self, name: &str, bytes: impl AsRef<[u8]>) -> std::path::PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ResultRow {
    module: &'static str,
    line: u32,
    difference: Option<String>,
}

pub(crate) struct Checks {
    results: Vec<Option<ResultRow>>,
}

// Generated on Linux with the same installed fonts used by the
// reference. A missing dependency never produces a pass or allows
// publishing an incomplete map. Only consult this for an absent result.
fn unavailable(id: usize) -> Option<&'static str> {
    let unix = matches!(
        id,
        8785..=8788 | 8879 | 8895 | 9129..=9131 | 9272..=9273 | 9282..=9284
            | 9427..=9430 | 9442..=9444 | 9448..=9450 | 9455 | 9458..=9459
            | 9461..=9462 | 9467 | 9825..=9844
    );
    let linux = matches!(
        id,
        5462..=5469 | 6622 | 6673 | 6769 | 6771 | 6778 | 6781 | 6783..=6830
            | 7601..=7602 | 7677..=7699 | 7777..=7778 | 7811..=7812 | 7814..=7815
            | 7844..=7845 | 7865..=7882 | 7910..=7913 | 7921..=7942 | 7945..=7960
            | 9203..=9206 | 9220 | 9285..=9294 | 9439..=9441 | 9466
    );
    if crate::vector::font::original_fonts::absent(id)
        || crate::formats::docx::original_word_shape::absent(id)
    {
        Some("reference font is not installed")
    } else if unix && !cfg!(unix) {
        Some("requires Unix")
    } else if linux && !cfg!(target_os = "linux") {
        Some("requires Linux")
    } else {
        None
    }
}

impl Checks {
    #[track_caller]
    pub(crate) fn eq<T: Debug + PartialEq<U>, U: Debug>(&mut self, id: usize, got: T, want: U) {
        let at = Location::caller();
        let module = at
            .file()
            .rsplit(['/', '\\'])
            .next()
            .unwrap()
            .trim_end_matches(".rs");
        assert!((1..=COUNT).contains(&id), "unknown reference ID {id}");
        let slot = &mut self.results[id - 1];
        assert!(slot.is_none(), "duplicate result for reference ID {id}");
        let difference = (got != want).then(|| {
            let display = |s: String| {
                let mut text = s
                    .replace('\t', "\\t")
                    .replace('\n', "\\n")
                    .replace('\r', "\\r");
                if text.len() > 200 {
                    let end = text.floor_char_boundary(200);
                    text.replace_range(end.., "…");
                }
                text
            };
            format!(
                "expected {}, saw {}",
                display(format!("{want:?}")),
                display(format!("{got:?}"))
            )
        });
        *slot = Some(ResultRow {
            module,
            line: at.line(),
            difference,
        });
    }

    #[track_caller]
    pub(crate) fn ok(&mut self, id: usize, predicate: bool) {
        self.eq(id, predicate, true);
    }

    fn finish(&self, mode: &str) {
        let mut known = vec![None; COUNT];
        for row in KNOWN.lines().skip(1) {
            let mut parts = row.splitn(3, '\t');
            let id: usize = parts.next().unwrap().parse().unwrap();
            assert!((1..=COUNT).contains(&id), "unknown exception {id}");
            let issue = parts.next().unwrap();
            let difference = parts.next().unwrap();
            assert!(!issue.is_empty() && !difference.is_empty());
            assert!(
                known[id - 1].replace((issue, difference)).is_none(),
                "duplicate exception {id}"
            );
        }

        let update = mode == "map-original";
        let strict = mode == "test-original-strict";
        let publish = update || strict || mode == "test-original";
        let mut map = String::from("id\tsource\trust\tassertion\n");
        let mut report = String::from("id\tsource\trust\tstatus\tassertion\tdifference\treason\n");
        let (mut passed, mut failed, mut problems, mut added) = (0, 0, 0, 0);
        let mut skipped = 0;
        let rows = INVENTORY.lines().skip(1);
        assert_eq!(rows.clone().count(), COUNT);
        for (i, row) in rows.enumerate() {
            let id = i + 1;
            let mut fields = row.splitn(4, '\t');
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), id);
            let (file, old, label) = (
                fields.next().unwrap(),
                fields.next().unwrap(),
                fields.next().unwrap(),
            );
            let case = self.results[i].as_ref();
            let unavailable = if case.is_none() {
                unavailable(id)
            } else {
                None
            };
            let module = case.map_or(old, |r| r.module);
            let location =
                case.map_or_else(|| "-".to_owned(), |r| format!("{module}.rs:{}", r.line));
            if old != module {
                if old == "-" {
                    added += 1;
                } else if !update {
                    problems += 1;
                    eprintln!("Moved #{id} {old} -> {module} ({label})");
                }
            }
            let diff = case.and_then(|r| r.difference.as_deref());
            let exception = known[i];
            let issue = unavailable.unwrap_or_else(|| exception.map_or("", |(note, _)| note));
            let status = match (case, diff, exception) {
                (None, _, _) if unavailable.is_some() && old != "-" => {
                    skipped += 1;
                    "unavailable"
                }
                (None, _, _) => {
                    problems += 1;
                    "missing test"
                }
                (Some(_), None, None) => {
                    passed += 1;
                    "pass"
                }
                (Some(_), Some(actual), Some((_, expected))) if actual == expected => {
                    failed += 1;
                    "known failure"
                }
                (Some(_), None, Some(_)) => {
                    problems += 1;
                    passed += 1;
                    "unexpected pass"
                }
                (Some(_), Some(_), _) => {
                    problems += 1;
                    failed += 1;
                    "new failure"
                }
            };
            if status != "pass" && (publish || !matches!(status, "known failure" | "unavailable")) {
                eprintln!(
                    "{status} #{id} {file} {label} [{location}] {} {issue}",
                    diff.unwrap_or("")
                );
            }
            if update {
                writeln!(map, "{id}\t{file}\t{module}\t{label}").unwrap();
            }
            if publish {
                writeln!(
                    report,
                    "{id}\t{file}\t{location}\t{status}\t{label}\t{}\t{issue}",
                    diff.unwrap_or("")
                )
                .unwrap();
            }
        }
        if publish {
            std::fs::create_dir_all("target").unwrap();
            std::fs::write("target/original.tsv", report).unwrap();
        }
        let mapped = self.results.iter().flatten().count();
        println!(
            "Haskell assertions: {mapped}/{COUNT} executed, {passed} passed, {failed} failed, {skipped} unavailable, {} missing",
            COUNT - mapped - skipped
        );
        assert_eq!(problems, 0, "unexpected results in the reference suite");
        assert_eq!(mapped, passed + failed, "a result was not counted");
        if strict || update {
            assert_eq!(skipped, 0, "this mode requires the complete Linux suite");
        }
        if strict {
            assert_eq!(failed, 0, "strict mode includes known failures");
        }
        if update {
            std::fs::write("docs/parity/assertions.tsv", map).unwrap();
        } else {
            assert_eq!(
                added, 0,
                "new checks must be registered with make map-original"
            );
        }
    }
}

#[test]
fn reference_assertions() {
    let _state = crate::app::original_session::isolate();
    let mut t = Checks {
        results: (0..COUNT).map(|_| None).collect(),
    };
    search::run(&mut t);
    crate::formats::docx::original_word_draw::run(&mut t);
    crate::formats::docx::original_word_presets::run(&mut t);
    crate::formats::docx::original_word_chart::run(&mut t);
    crate::formats::docx::original_word_math::run(&mut t);
    crate::formats::docx::original_word_parse::run(&mut t);
    crate::formats::docx::original_word_opc::run(&mut t);
    crate::formats::docx::original_word_layout::run(&mut t);
    crate::formats::docx::original_word_shape::run(&mut t);
    crate::formats::docx::original_word_checkpoint::run(&mut t);
    crate::formats::docx::original_word_model::run(&mut t);
    crate::formats::docx::original_xml_ns::run(&mut t);
    crate::app::original_xfer_engine::run(&mut t);
    crate::app::original_file_plan::run(&mut t);
    crate::editor::original_file_clip::run(&mut t);
    crate::file_ops::original_folder_names::run(&mut t);
    crate::render::original_menu_pixels::run(&mut t);
    crate::app::original_folder_io::run(&mut t);
    folder_pixels::run(&mut t);
    crate::app::original_quick_load::run(&mut t);
    crate::formats::office::original_cover::run(&mut t);
    crate::app::original_thumb::run(&mut t);
    crate::render::gui::original_gui_surface::run(&mut t);
    crate::platform::gui::original_gui_events::run(&mut t);
    crate::render::original_prose_rows::run(&mut t);
    crate::render::gui::original_occlusion::run(&mut t);
    crate::render::original_overlay::run(&mut t);
    crate::render::original_render_cache::run(&mut t);
    crate::render::original_row_oracle::run(&mut t);
    vt_memory::run(&mut t);
    crate::file::original_stream_png::run(&mut t);
    crate::formats::image::original_bands::run(&mut t);
    crate::picture::retouch::original_retouch::run(&mut t);
    crate::formats::pdf::original_pdf_render::run(&mut t);
    crate::formats::pdf::original_intervals::run(&mut t);
    crate::vector::strip::original_page_geometry::run(&mut t);
    crate::formats::pdf::original_pdf_select::run(&mut t);
    crate::vector::original_pdf_sharing::run(&mut t);
    crate::app::original_pdf_view::run(&mut t);
    crate::app::original_svg_view::run(&mut t);
    crate::formats::svg::original_svg::run(&mut t);
    crate::formats::svg::original_svg_path::run(&mut t);
    crate::formats::image::original_pdf_jpeg::run(&mut t);
    crate::formats::pdf::original_pdf_fax::run(&mut t);
    crate::formats::pdf::original_pdf_color::run(&mut t);
    crate::formats::pdf::original_pdf_functions::run(&mut t);
    crate::formats::pdf::original_pdf_images::run(&mut t);
    crate::formats::pdf::original_pdf_objects::run(&mut t);
    crate::formats::pdf::original_pdf_codes::run(&mut t);
    crate::app::original_discovery::run(&mut t);
    crate::formats::docx::original_symbol_fonts::run(&mut t);
    crate::platform::fonts::original_font_system::run(&mut t);
    crate::vector::font::original_fonts::run(&mut t);
    crate::vector::original_raster::run(&mut t);
    quick_look::run(&mut t);
    xfer::run(&mut t);
    dir_view::run(&mut t);
    crate::folder::location::original_dir_nav::run(&mut t);
    crate::folder::git::original_badges::run(&mut t);
    crate::app::original_badge_driver::run(&mut t);
    crate::app::original_typeahead::run(&mut t);
    crate::folder::naming::original_naming::run(&mut t);
    crate::folder::original_dir_sort::run(&mut t);
    crate::editor::original_hint_bar::run(&mut t);
    crate::editor::original_activity::run(&mut t);
    crate::app::original_couple_io::run(&mut t);
    couple::run(&mut t);
    #[cfg(target_os = "linux")]
    crate::platform::pty::original_pty::run(&mut t);
    #[cfg(target_os = "linux")]
    crate::platform::control::original_shell::run(&mut t);
    control::run(&mut t);
    crate::terminal::original_stats::run(&mut t);
    crate::app::original_terminal_io::run(&mut t);
    panel::run(&mut t);
    crate::vt::graphics::original_vt_graphics::run(&mut t);
    crate::render::original_wire::run(&mut t);
    crate::app::original_graphics_io::run(&mut t);
    crate::document::photo::original_fit::run(&mut t);
    crate::render::original_frames::run(&mut t);
    crate::formats::pdf::original_pdf::run(&mut t);
    conversion::run(&mut t);
    crate::editor::original_readers::run(&mut t);
    crate::formats::office::original_office::run(&mut t);
    crate::formats::docx::original_word::run(&mut t);
    crate::formats::zip::original_archive::run(&mut t);
    crate::editor::original_rtf::run(&mut t);
    crate::app::original_session::run(&mut t);
    crate::app::original_journal::run(&mut t);
    crate::editor::original_doc_search::run(&mut t);
    crate::settings::original_lint_settings::run(&mut t);
    crate::app::original_lint::run(&mut t);
    crate::editor::original_scroll::run(&mut t);
    crate::editor::original_navigation::run(&mut t);
    crate::app::original_picker::run(&mut t);
    lines::run(&mut t);
    config::run(&mut t);
    crate::render::original_cards::run(&mut t);
    crate::app::original_picture_output::run(&mut t);
    crate::picture::original_annotation::run(&mut t);
    crate::editor::original_picture_ui::run(&mut t);
    crate::picture::original_transform::run(&mut t);
    encode::run(&mut t);
    crate::app::original_photo::run(&mut t);
    image_view::run(&mut t);
    globs::run(&mut t);
    width::run(&mut t);
    tree::run(&mut t);
    editor::run(&mut t);
    jpeg::run(&mut t);
    images::run(&mut t);
    crate::formats::inflate::original::run(&mut t);
    csv::run(&mut t);
    syntax::run(&mut t);
    retention::run(&mut t);
    vt_screen::run(&mut t);
    sixel::run(&mut t);
    icons::run(&mut t);
    vt_keys::run(&mut t);
    input::run(&mut t);
    files::run(&mut t);
    crate::app::original_reload::run(&mut t);
    crate::app::original_workspace::run(&mut t);
    crate::app::original_definitions::run(&mut t);
    crate::formats::office::original_formula::run(&mut t);
    buffer::run(&mut t);
    t.finish(&std::env::var("CMEDIT_ORIGINAL").unwrap_or_default());
}
