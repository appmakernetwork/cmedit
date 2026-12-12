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
| Term, Input, Caps, Render | [platform](../../src/platform/mod.rs), [input](../../src/input.rs), [caps](../../src/caps.rs), [screen](../../src/render/screen.rs), [links](../../src/link.rs) | Raw mode, batching, resize, SGR mouse with pixel-mode fences, bracketed paste, extended keys, cell diffs, Unicode continuations, themes, REP after the cursor probe, regional scrolling verified against actual cells, OSC 8 and clickable HTTP(S) links. Some terminal capability and theme probes remain open. |
| App, Clipboard, FileOps | [app](../../src/app.rs), [stream](../../src/file/stream.rs), [loader](../../src/app/loader.rs), [file operations](../../src/file_ops.rs) | Streaming UTF-8 with split BOM, CRLF and scalar handling. Ordered cancellable loads for large files, table indexing and selected decoders. Disk-change checks and staged saves. Some file operations still run synchronously. Windows has a compile check only. |
| ConfigFile, Journal, sessions | [settings](../../src/settings.rs), [store](../../src/app/store.rs), [journal](../../src/app/journal.rs) | Live preview, atomic config writing, per-workspace sessions, changed-file snapshots, search history and crash recovery. Separate cmedit-rs state paths. No automatic migration of existing CMeDit settings. |
| Syntax, Definition, Lint | [syntax](../../src/syntax/mod.rs), [definition](../../src/definition.rs), [diagnostics](../../src/lint/mod.rs), [worker](../../src/app/lint.rs) | Lexical highlighting, bounded context, definition picker, F8 navigation, six external linter adapters and terminal diagnostics. Highlighting and declaration rules are heuristic. Tool availability, versions and project configuration can affect output. |
| EditorFind, Search, QuickOpen | [local search](../../src/search.rs), [workspace](../../src/app/search.rs), [regex](../../src/regex.rs), [picker](../../src/picker.rs) | Literal and multiline local searches, fuzzy file and command lookup, workspace globs, regular expressions, captures and staged replacement. Workspace search is line-oriented and skips binary formats on disk. |
| Explorer, folder views | [tree](../../src/editor/tree.rs), [folder](../../src/editor/folder.rs), [thumbnails](../../src/app/folder.rs) | Keyboard and mouse explorer, file grid and details, previews, linked selection, breadcrumbs, history, multi-select, drags, recursive copy, duplicate and move, collision prompts and cancellation. Folder UI graphics, badges and previews still differ from the reference. |
| Csv | [table](../../src/csv/mod.rs), [actions](../../src/editor/table.rs) | Ragged records, quoted newlines, transient editing, rectangles, resizing, sort, undo and text toggle. The rope stays current. Existing quoting can be preserved where Haskell normalises it. Column and bulk changes can still rebuild a grid. |
| Pager | [pager](../../src/pager.rs) | Sparse index, bounded line windows, scrolling, limited copy and restart. Very long lines have a display limit. |
| Rtf, Zip, Inflate, Docx, Xlsx, Odf, Epub | [formats](../../src/formats/mod.rs), [office](../../src/formats/office.rs) | ZIP listing and bounded member reads, text projection, some RTF emphasis, chapters and sheets. Unsupported projections can fall back to an archive listing. No full typesetting, embedded object rendering or document editing. |
| Pdf | [PDF](../../src/formats/pdf.rs), [thumbnail](../../src/render/pdf.rs) | Basic page trees, ordinary and Flate streams, text operators and approximate run locations. Encryption, object streams, font mapping, scanned pages, vector rendering and full layout are outside this subset. |
| Image, Gfx | [codecs](../../src/formats/image/mod.rs), [overlays](../../src/render/graphics.rs) | PNG including Adam7, GIF first frame, BMP subset, Netpbm, baseline and progressive Huffman JPEG, EXIF orientation, Kitty and sixel. Display scaling uses nearest samples and sixel uses 64 colours. Animation, WebP, JPEG XL and SVG rendering remain open. |
| ImageEdit, ImageRetouch | [model](../../src/picture/mod.rs), [operations](../../src/picture/transform.rs), [tools](../../src/editor/picture.rs), [output](../../src/app/picture.rs) | Editable annotations and text, floating palette, crop and straighten, resize, turns, flips, blur, pixelate, clone, heal, PNG and JPEG export, cancellation and mixed undo. Healing approximates the reference solver with a nearby colour sample or a source point. Fonts, outlines and compositing can give different pixels. Flattened exports omit source metadata. |
| Vt and integrated terminal | [VT](../../src/vt/mod.rs), [terminal](../../src/terminal.rs), [child processes](../../src/app/terminal.rs), [control socket](../../src/platform/control.rs) | POSIX PTYs, tabs, scrollback, command marks, search, selection, activity, signals, filters, shell hooks, editor clients, piped documents and Rerun on Save. Linux is the tested host. No ConPTY backend, full reflow on resize or complete nested graphics forwarding. |
| File transfer | [protocol](../../src/transfer.rs), [driver](../../src/app/transfer/mod.rs), [DEFLATE](../../src/formats/deflate.rs) | Consent-gated Kitty uploads and downloads, directory trees, drop offers, progress, cancellation, no-clobber publication and bounded compressed input. Exercised with a protocol peer on a PTY. Live remote use remains unverified. |
| Graphical text and GUI | [row cache](../../src/render/strips.rs), [font reader](../../src/picture/font.rs), [metrics](../../src/editor/graphics.rs) | Optional Kitty text rows, status and menu bars, dropdowns, pixel scrolling and zoom. Embedded faces and a conservative cell fallback. Full graphical parity, system fallback families, proportional prose, native windows and desktop integration remain open. |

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
- The picture base and layers stay immutable while a worker reads them.
  Publish a new raster only for the original document ID and edit state.
  A prepared export is disposable until its destination is checked again.
  Pictures retain a read-only text buffer and skip the text journal.
- The coordinate decoder switches units at the DECRQM reply. Reports ahead
  of that reply still use the old units. A rejected or silent probe must
  leave cell-based editing and rendering available.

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
| Picture undo | 2,500 steps, at most three full snapshots, 64 MiB accounting budget for patches and layer pointers |
| Image drawing | 1,024 layers, 16,384 points per stroke, 2,048 characters per label, 64 queued strokes |
| Graphical text | Up to 512 cached strips and a 24 MiB pixel budget, 512 glyph masks, 2,097,152 display pixels |
| Terminal | Nine tabs, 10,000 scrollback lines by default, 16 MiB history budget per tab, 200 command blocks |
| Control socket | Up to 16 MiB piped text, 4 KiB name |
| Lint | 16 MiB input, 500 ms debounce, two-second rate floor, ten-second tool and twenty-second pass deadlines |
| Terminal file transfers | 10,000 entries, 8 MiB of names, 256 dropped paths, 64 KiB protocol payloads |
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
| `make lint windows-check test-full` | Formatting, Clippy with warnings denied, Windows cross-target type check, then 109 Rust tests in debug and release. |
| `make pty` | 37 editor tests using a real pseudo-terminal. Includes signals, terminal restoration, screen reconstruction, mouse, clipboard stubs, config, recovery, concurrent instances, undo, workspace changes, mixed text/CSV session restart and a giant wrapped line. |
| `make formats images` | Eight file and conversion workflows, plus 76 lossless raster and 88 JPEG comparisons with Pillow and 28 rejected truncated inputs. |
| `make parity` | Builds [the Haskell driver](../../tools/Oracle.hs) against the reference sources, then replays identical raw key sessions through the two input decoders and pure editors. |
| `python3 tools/parity.py 5000` | 800,143 state comparisons across 5,008 sessions, using seed `0xc0ed17`. Checks buffer text, cursor, selection, modified and overwrite flags, both history depths, internal clipboard and preferred display column. |
| `python3 tools/parity.py 1000 --clipboard` | 160,161 state comparisons in 1,010 sessions with extra whole-line and selection cut, copy, undo and redo cases. IO effects are excluded. The PTY tests exercise the system helpers. |
| `make parity-csv` then `python3 tools/csv_parity.py 10000` | Cross-checks every field, ragged record, row height and column width in 10,032 inputs. Uses generated CSV, TSV, pipe and semicolon files plus parser edge cases. |
| `make parity-vt` and `make parity-lint` | Extended runs compare 10,050 VT traces, including prefixes of five recorded programs, and 10,007 diagnostic inputs against Haskell. |
| `make parity-links` | The extended run checks 10,011 paths and URL-bearing lines for escaped URIs, character offsets and stable OSC 8 IDs. |
| `make pty-terminal` | 19 panel, shell and editor-client cases. The teardown check follows only the PID it started. |
| `make pty-folders` and `make pty-transfer` | 22 folder scenarios and ten transfer scenarios with isolated file trees and the original Kitty protocol peer. Transfer fixtures use the work volume because a RAM-backed temporary directory can finish the 4 GiB copy before the simulated cancellation. A separate Rust test cancels immediately after the last chunk. |
| `make pty-picture` | All 32 standard upstream image editor scenarios. This adapter removes desktop display variables to protect the host clipboard. `make picture-memory` runs both optional large-image measurements on both executables. |
| `make pty-strips` | Four original graphics scenarios covering silent fallback, toggling, typing, scrolling, zoom, menus and integration with pictures. |
| `make upstream` | Imports selected original PTY assertions. [The adapter](../../tools/upstream.py) redirects the executable and disposable configuration paths. Coverage includes menus, reload, journals, session restore, bulk saves, tables, search, paging, document bookmarks, PDF and Kitty/sixel mode changes. |
| `make soak soak-long` | 60,000 and 600,000 scripted operations. Compares first and last quarter memory and operation costs under the original growth thresholds. |
| `make verify` | The standard Rust checks, standard-size differential tests, upstream PTY subset and both soak lengths. Run `make parity-extended` for all larger replay sets. |

The extended replay counts sum to **1,000,404 comparisons**. This includes
960,304 editor states, 10,032 table inputs, 10,050 VT traces, 10,007
diagnostic samples and 10,011 path and URL inputs. Many states come from
successive keys in one session. They have a different scope from unit tests.
The [PTY check](../../tools/pty_test.py) also drives a positive REP response,
a regional scroll in both directions and a URL click against an isolated
opener. This checks the actual output stream on a Linux pseudo-terminal.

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
2. Improve rendering and editing on large, mixed-script and wrapped files.
   Check sub-cell scrolling, graphical fallback lines, and mouse alignment
   with real Kitty and sixel terminals at multiple font sizes.
3. Expand rich readers and document projections, especially PDF and SVG.
   Keep size, work and depth limits explicit before adding new formats.
4. Continue platform work with a native Windows test run, ConPTY, macOS
   process accounting and desktop clipboard checks. Keep GUI and prose
   rendering as independent projects.
5. Repeat the [release measurements](../benchmarks/README.md) after each
   feature group. Include regressions and unsupported paths in the report.
