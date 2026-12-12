# Port coverage and verification

The reference is the sibling CMeDit 0.17.0 checkout at
[378ba67](reference.txt). The [source inventory](inventory.tsv) records
SHA-256 hashes and direct CMeDit imports for the source and test inputs.
[checks.tsv](checks.tsv) indexes 7,711 statically named assertions. It omits
generated cases, and a label alone conveys no result. Run `make inventory`
only when deliberately updating the baseline.

## Where to work

| Reference area | Rust entry points | Scope reached and important gaps |
| --- | --- | --- |
| TextBuffer, Width, History | [buffer](../../src/buffer/mod.rs), [geometry](../../src/buffer/geometry.rs), [width](../../src/width.rs), [document](../../src/document.rs) | Persistent UTF-8 rope, Unicode cell widths, bounded undo, navigation, wrap and selection. Cursor units are Unicode scalars. Complex grapheme clusters still depend on terminal behavior. |
| EditorState, EditorEdit, EditorDoc, Editor | [editor](../../src/editor.rs), [lifecycle](../../src/editor/lifecycle.rs), [batch](../../src/editor/batch.rs) | Modeless editing, documents, menus, dialogs, Save All, navigation history, bookmarks, completion and common line operations. Some menu items and keyboard variants remain to be mapped. |
| Term, Input, Caps, Render | [platform](../../src/platform/mod.rs), [input](../../src/input.rs), [caps](../../src/caps.rs), [screen](../../src/render/screen.rs) | Raw mode, input batching, resize, SGR mouse, bracketed paste, extended keys, cell diffs, wide-glyph continuations, combining marks, themes, bitmap overlays. Hardware scroll, REP, hyperlinks and full terminal negotiation remain open. |
| App, Clipboard, FileOps | [app](../../src/app.rs), [file](../../src/file.rs), [file_ops](../../src/file_ops.rs), [jobs](../../src/jobs.rs) | File IO, change detection, save conflict checks, desktop clipboard and cancellable jobs. Some opening, conversion and saving paths still run synchronously. Windows is type-checked only. |
| ConfigFile, Journal, sessions | [settings](../../src/settings.rs), [store](../../src/app/store.rs), [journal](../../src/app/journal.rs) | Live preview, atomic config writing, per-workspace sessions, changed-file snapshots, search history and crash recovery. Separate cmedit-rs state paths. No automatic migration of existing CMeDit settings. |
| Syntax, Definition | [syntax](../../src/syntax/mod.rs), [highlight](../../src/render/highlight.rs), [definition](../../src/definition.rs) | Lexical highlighting, bounded lookback, F12 picker and Ctrl+click. Shared language families use simplified token rules. External linter integration is pending. |
| EditorFind, Search, QuickOpen | [local search](../../src/search.rs), [workspace](../../src/app/search.rs), [regex](../../src/regex.rs), [picker](../../src/picker.rs) | Literal and multiline local searches, fuzzy file and command lookup, workspace globs, regular expressions, captures and staged replacement. Workspace search is line-oriented and skips binary formats on disk. |
| Explorer, folder views | [browser](../../src/browser.rs), [tree](../../src/editor/tree.rs) | Keyboard and mouse explorer, open dialogs, create, rename, duplicate, move, delete and refresh. Graphical folder grids, previews, Git badges, recursive transfers and conflict workflows are pending. |
| Csv | [table](../../src/csv/mod.rs), [actions](../../src/editor/table.rs) | Ragged records, quoted newlines, transient editing, rectangles, resizing, sort, undo and text toggle. The rope stays current. Existing quoting can be preserved where Haskell normalises it. Column and bulk changes can still rebuild a grid. |
| Pager | [pager](../../src/pager.rs) | Sparse index, bounded line windows, scrolling, limited copy and restart. Very long lines have a display limit. |
| Rtf, Zip, Inflate, Docx, Xlsx, Odf, Epub | [formats](../../src/formats/mod.rs), [office](../../src/formats/office.rs) | ZIP listing and bounded member reads, text projection, some RTF emphasis, chapters and sheets. Unsupported projections can fall back to an archive listing. No full typesetting, embedded object rendering or document editing. |
| Pdf | [PDF](../../src/formats/pdf.rs), [thumbnail](../../src/render/pdf.rs) | Basic page trees, ordinary and Flate streams, text operators and approximate run locations. Encryption, object streams, font mapping, scanned pages, vector rendering and full layout are outside this subset. |
| Image, Gfx | [images](../../src/formats/image/mod.rs), [graphics](../../src/render/graphics.rs) | PNG including Adam7, GIF first frame, BMP subset, Netpbm, baseline and progressive Huffman JPEG, EXIF orientation, Kitty and sixel. Pixel scaling uses nearest samples and sixel uses 64 colours. Image editing, animation, WebP, JPEG XL and SVG rendering are pending. |
| Terminal panel, GUI, transfer | No Rust implementation yet | Embedded shell, VT emulation for child programs, native graphical windows, font rasterisation, desktop integration and file transfer protocols remain separate work. |

## Contracts to keep

- The editor accepts a key and returns effects. File, terminal, clipboard
  and worker access happens outside the model. Only the driver publishes
  a prepared journal or applies a completed background result.
- Buffer offsets, Unicode character positions and display cells are
  separate. Use buffer range and geometry methods. A buffer clone shares
  rope nodes and starts with an empty geometry cache. Editing invalidates
  wrap lookahead as well as the text it replaced.
- A CSV record indexes the current rope. Keep cell text, record offsets,
  physical-line counts and width histograms consistent through edits and
  undo. Inserting or deleting a record reuses all unaffected field arrays.
- Read-only paths need guards at dispatch, menu construction and file IO.
  Validate both the visible view and the source bytes after exercising them.
- Worker replacement drops the previous result receiver and cancels its
  producer. Search replacements validate document revisions or disk stamps
  before staging. Save All results leave edits made after dispatch dirty.

## Limits worth testing

| Resource | Current bound |
| --- | --- |
| Editable file, default paging threshold | 100 MiB |
| Undo snapshots per document | 1,000 |
| Wrap window and column checkpoints | 4,096 visual rows and 65,536 checkpoints per cached line |
| Bracketed paste and desktop helper input | 32 MiB |
| Workspace traversal | 50,000 files, 200,000 entries, depth 64 |
| Workspace disk inputs and results | 8 MiB per file, 2,000 matches per file, 20,000 total, 5,000 matching files |
| Bulk replacement | 50 files and a separate 128 MiB staging budget |
| Table | 1 million records, 4,096 columns, 12 million cells, records under 16 MiB |
| Session snapshots | 50 named files per session, up to 4 MiB per eligible clean file |
| Image | 64 MiB encoded, 16,777,216 pixels, 65,536 per axis |
| ZIP | 64 MiB central directory, 16 MiB per decoded member, 128 MiB cumulative decoded data |
| PDF | 128 MiB input, 2,000 pages, 16 MiB extracted text |

These are individual limits. They do not constitute a whole-process memory
ceiling. Editing a large amount of data across many undo steps, opening many
documents, or reading complex files can still consume significant memory.

## What the tests establish

Run these commands in the Rust checkout. The default `REFERENCE` is
`../cmedit`. For a different checkout export `REFERENCE` before running
the reference-dependent commands. Linux is the tested host.

| Command | Evidence |
| --- | --- |
| `make lint windows-check test-full` | Formatting, Clippy with warnings denied, Windows cross-target type check, then 68 Rust tests in debug and release. |
| `make pty` | 32 editor tests using a real pseudo-terminal. Includes signals, terminal restoration, screen reconstruction, mouse, clipboard stubs, config, recovery, concurrent instances, undo, workspace changes, mixed text/CSV session restart and a giant wrapped line. |
| `make formats images` | Eight file and conversion workflows, plus 76 lossless raster and 88 JPEG comparisons with Pillow and 28 rejected truncated inputs. |
| `make parity` | Builds [the Haskell driver](../../tools/Oracle.hs) against the reference sources, then replays identical raw key sessions through the two input decoders and pure editors. |
| `python3 tools/parity.py 5000` | 800,143 state comparisons across 5,008 sessions, using seed `0xc0ed17`. Checks buffer text, cursor, selection, modified and overwrite flags, both history depths, internal clipboard and preferred display column. |
| `python3 tools/parity.py 1000 --clipboard` | 160,161 state comparisons in 1,010 sessions with extra whole-line and selection cut, copy, undo and redo cases. IO effects are excluded. The PTY tests exercise the system helpers. |
| `make parity-csv` then `python3 tools/csv_parity.py 10000` | Cross-checks every field, ragged record, row height and column width in 10,032 inputs. Uses generated CSV, TSV, pipe and semicolon files plus parser edge cases. |
| `make upstream` | Imports selected original PTY assertions. [The adapter](../../tools/upstream.py) redirects the executable and disposable configuration paths. Coverage includes menus, reload, journals, session restore, bulk saves, tables, search, paging, document bookmarks, PDF and Kitty/sixel mode changes. |
| `make soak soak-long` | 60,000 and 600,000 scripted operations. Compares first and last quarter memory and operation costs under the original growth thresholds. |
| `make verify` | The standard Rust checks, standard-size differential tests, upstream PTY subset and both soak lengths. Run `make parity-extended` for all larger replay sets. |

The Haskell test binary in the reference checkout reported **10,396 passed,
zero failed** at both `-O1` and `-O0` in a disposable copy. Its optional DOCX corpus was
unavailable. This count belongs to Haskell. Rust has no claim to all those
assertions. The replay tests compare specified fields and selected workflows.
They do not check every effect, screen cell, input protocol, format or menu
path. Terminal graphics tests use emulated replies and actual PTY bytes.
Native Windows, macOS, Wayland, X11, Kitty and sixel desktop sessions still
need direct testing.

## Continuing the port

1. Expand shared fixtures for key variants, disk formats, conflicting saves,
   clipboard errors and CSV mutations. Keep the first failing replay as a
   regression case. A key mismatch writes `target/divergence.keys`.
2. Prioritise missing terminal interactions, full search and lint workflows,
   and moving expensive loads off the input thread. Measure responsiveness
   while work is active and during cancellation.
3. Bring richer readers, image operations and folder workflows across in
   testable slices. For each format, preserve resource limits and fallbacks
   before enabling its write or export action.
4. Treat the embedded terminal, transfers and GUI as independent milestones.
   Run their original PTY and platform-specific checks before claiming parity.
5. Repeat the [release measurements](../benchmarks/README.md) after each
   feature group. Include regressions and unsupported paths in the report.
