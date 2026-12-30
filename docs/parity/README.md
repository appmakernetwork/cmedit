# Port coverage and verification

The reference is the Haskell editor, CMeDit 0.17.0, at
[378ba67](reference.txt). `make reference` checks it out beside this
repository as `../cmedit-haskell` and builds it. Commit names of the port
recorded before 0.18.0, here and in the benchmarks, are those of its
original repository; [commits.tsv](commits.tsv) maps them to this one. The [source inventory](inventory.tsv) records
SHA-256 hashes and direct CMeDit imports for the source and test inputs.
[checks.tsv](checks.tsv) indexes 7,711 statically named assertions. It omits
generated cases, and a label alone conveys no result. Run `make inventory`
only when deliberately updating the baseline.

## Original test results

The [module report](results.md) covers all 10,412 checks executed in a
Linux reference run with the Word corpus. Rust passes every ID in both
normal and strict modes. [assertions.tsv](assertions.tsv) preserves the original
order, including repeated labels and generated cases.
Use these IDs when comparing tests. The older static index is useful for
looking up source lines but misses generated cases.

`make test-original` runs the Rust counterparts offline and produces
`target/original.tsv`. Each reported location identifies a file under
[tests/original](../../tests/original/README.md) and its assertion line.
The [exception list](../../tests/original/known.tsv) is empty.
`make test-original-strict` requires every ID to pass. Standalone PTY and
differential tests retain their own denominators. The percentages here
measure assertion coverage and do not measure feature completion.

Run `make audit-original` to check the generated inputs and compare this
inventory against a fresh Haskell execution. Both the optimized and
unoptimized reference runs passed all 10,412 checks. The two builds can
write different numeric timings or memory use in assertion names. The
[comparison](../../tools/original_summary.py) identifies these fields by ID
and still checks the surrounding text, thresholds and input sizes.
The audit writes `target/haskell-assertions.tsv` with the actual Haskell
call sites and `target/original.html` with a searchable comparison.
Select a module or search for an assertion number or source location.
The unnumbered conditional font and shared-memory checks are described
in the [test notes](../../tests/original/README.md#conditional-cases-outside-the-recorded-ids).

### Recent changes and remaining differences

Rust revision `460a387` passed 9,656 checks and recorded 756 differences.
All 756 now pass. The 9,656 previous passes still pass. The inventory,
original labels and ordering are unchanged. A single change can resolve
several assertions. Some changes correct how a test exercises the Rust
implementation. See the [adapter notes](../../tests/original/README.md#adaptations-and-limits).

- **Image editing** covers 55 previously failing checks in `ImageEditSpec`.
  Drawing during a JPEG refinement preserves shape geometry, text size
  and undo state when sharper pixels arrive. Recovered pictures require
  Save As. A cancelled result cannot replace the displayed pixels.
- **Word** covers 37 clean documents and checks the model on hostile
  and mutated inputs (10409, 10411, 10412). VML, SmartArt, equations,
  charts, line breaking, table flow and continued footnotes are included.
  The separate visual and copy replays still have their own tolerances.
- **Files and folders** cover changes to inactive tabs (266), stale
  recovery snapshots, folder navigation, retaining Quick Look across
  refreshes, handling two input files with the same basename (9336–9337)
  and confirming destructive operations. A newly staged CSV keeps its
  journal across an empty Undo (3168–3169).
- **Graphics and terminal** cover virtual SVG coordinates, fine coverage
  on thin strokes, non-isolated PDF groups, wide glyphs and combining
  marks, terminal underline colours, popup layering and file transfers.
- **Reader recovery** covers PNGs and ZIPs with all-zero checksums, PDF
  page content with an uninitialised Adler trailer and JPEG scans with
  single-symbol tables. Read-only views report the integrity issue.
  Regular decoding and resource limits have separate negative tests.

### Behaviour changes made during the assertion port

The editor now defaults to Cancel when Save As or export would overwrite a
different existing file. Exporting back onto a reader's own source is
blocked. A stale save to the same document keeps its existing confirmation.
Other fixes cover pager selection beyond EOF, the CSV join-lines shortcut,
caret position on reload, VT control strings, picture annotations, terminal
filter cancellation, hint-bar hit testing and folder naming. Journal delay
uses the size-based write budget. Restoring an unnamed active tab favours
the preceding named document. A recovered crash draft uses the original
disk timestamp for conflict checks. A user choosing **As You Left Them**
after a clean exit reviews a particular disk version. Save accepts that
version and still reports a conflict if it changes again.

The final batches fixed clipped wide characters, stale sixel dropdowns,
image brush and filled-shape edges, and cancellation of a drag after the
button is released. File copies preserve modification times and refuse
a source that has become a symlink. Word changes include line breaking,
table pagination, embedded picture fallback, chart styles and shape
geometry. Copy on a folder's parent tile now supplies its path (8986).

Keep two user choices when comparing output. Cancelling or undoing a CSV
edit beyond the end of a short row restores the original field count.
Word scripts and footnote markers stay with the text they belong to.
The separate table and Word replays document these differences.

## Where to work

| Reference area | Rust entry points | Scope reached and important gaps |
| --- | --- | --- |
| TextBuffer, Width, History | [buffer](../../src/buffer/mod.rs), [geometry](../../src/buffer/geometry.rs), [width](../../src/width.rs), [document](../../src/document.rs) | Persistent UTF-8 rope, Unicode cell widths, bounded undo, navigation, wrap and selection. Cursor units are Unicode scalars. Complex grapheme clusters still depend on terminal behavior. |
| EditorState, EditorEdit, EditorDoc, Editor | [editor](../../src/editor.rs), [lifecycle](../../src/editor/lifecycle.rs), [batch](../../src/editor/batch.rs) | Modeless editing, documents, menus, wrapping dialogs, live theme previews, F1 help and manual, Save All, navigation history, bookmarks, completion and common line operations. Some menu items and keyboard variants remain to be mapped. |
| Term, Input, Caps, Render | [platform](../../src/platform/mod.rs), [input](../../src/input.rs), [caps](../../src/caps.rs), [screen](../../src/render/screen.rs), [links](../../src/link.rs) | Raw mode, batching, resize, SGR mouse with pixel-mode fences, bracketed paste, extended keys, cell diffs, Unicode continuations, themes, REP after the cursor probe, regional scrolling verified against actual cells, OSC 8 and clickable HTTP(S) links. Some terminal capability and theme probes remain open. |
| App, Clipboard, FileOps | [app](../../src/app.rs), [stream](../../src/file/stream.rs), [loader](../../src/app/loader.rs), [file operations](../../src/file_ops.rs) | Streaming UTF-8 with split BOM, CRLF and scalar handling. Ordered cancellable loads for large files, table indexing and selected decoders. Disk-change checks and staged saves. Some file operations still run synchronously. Windows has a compile check only. |
| ConfigFile, Journal, sessions | [settings](../../src/settings.rs), [store](../../src/app/store.rs), [journal](../../src/app/journal.rs) | Live preview, atomic config writing, per-workspace sessions, changed-file snapshots, search history and crash recovery. Separate cmedit state paths. No automatic migration of existing CMeDit settings. |
| Syntax, Definition, Lint | [syntax](../../src/syntax/mod.rs), [definition](../../src/definition.rs), [diagnostics](../../src/lint/mod.rs), [worker](../../src/app/lint.rs) | Lexical highlighting, bounded context, definition picker, F8 navigation, six external linter adapters and terminal diagnostics. Highlighting and declaration rules are heuristic. Tool availability, versions and project configuration can affect output. |
| EditorFind, Search, QuickOpen | [local search](../../src/search.rs), [workspace](../../src/app/search.rs), [regex](../../src/regex.rs), [picker](../../src/picker.rs) | Literal and multiline local searches, fuzzy file and command lookup, workspace globs, regular expressions, captures and staged replacement. [Alt+D](../../src/search_panel/documents.rs) includes seven reader formats with selection by section, paragraph or sheet cell. Read-only document hits cannot be staged. Plain files are searched line by line. |
| Explorer and folder views | [tree](../../src/editor/tree.rs), [folder](../../src/editor/folder.rs), [navigation](../../src/app/location.rs), [naming](../../src/folder/naming.rs) | Grid and details layouts, sort, totals, marks, history, path completion, linked selection, drags, in-place rename and creation, collision handling and cancellable copies. The explorer uses dialogs. Inline [folder search](../../src/folder/search.rs) shares the Quick Open walker and relevance scores. It shows up to 256 files with their parent folders. Nested renames use a dialog. Deleting a folder and its contents requires explicit confirmation. |
| Folder graphics and background work | [original artwork](../../assets/README.md), [catalogue](../../src/icons.rs), [tiles](../../src/render/tiles.rs), [Quick Look](../../src/app/preview.rs), [Git](../../src/app/git.rs), [terminal following](../../src/app/follow.rs) | Fine labels and popup menus, Kitty and sixel overlays, image and document thumbnails, PDF pages, DOCX first page, book covers and highlighted text. Git status has a five-second deadline and skips submodules and unsupported filter names. Local OSC 7 reports can move the folder view. Automatic Git status needs the POSIX process adapter. |
| Csv | [table](../../src/csv/mod.rs), [actions](../../src/editor/table.rs) | Ragged records, quoted newlines, transient editing, rectangles, resizing, sort, undo and text toggle. The rope stays current. Existing quoting can be preserved where Haskell normalises it. Column and bulk changes can still rebuild a grid. |
| Pager | [pager](../../src/pager.rs) | Sparse index, bounded line windows, scrolling, limited copy and restart. Very long lines have a display limit. |
| Formula | [evaluator](../../src/formats/office/formula/mod.rs), [functions](../../src/formats/office/formula/functions.rs), [sheet views](../../src/csv/sheets.rs) | Missing-answer calculation, saved values, cross-sheet dependencies and 58 functions. [Workbook checks](#workbook-calculation) cover the evaluator, CSV export and per-sheet view state. |
| Rtf, Zip, Xlsx, Odf, Epub | [formats](../../src/formats/mod.rs), [office](../../src/formats/office.rs), [covers](../../src/formats/office/cover.rs) | Bounded ZIP listing and member reads, text projection, RTF emphasis and source editing, chapters, cover art and sheets. Unsupported projections can fall back to a listing. |
| Docx | [package and layout](../../src/formats/docx/mod.rs), [pagination](../../src/app/pagination.rs), [pages](../../src/editor/pages.rs) | Reflow and background pagination with resumable checkpoints, numbered lists, sections, headers, footers, notes, tables, images, DrawingML, charts and Office Math. Complex scripts can default to reflow. Layout remains approximate and editing the document model is unsupported. |
| Pdf | [object reader](../../src/formats/pdf/object.rs), [interpreter](../../src/formats/pdf/engine.rs), [reflow](../../src/formats/pdf/engine/reflow.rs), [page bands](../../src/vector/strip.rs) | Page and object streams, vector paths, images, colour spaces, gradients, forms, fonts, masks, transparency, reading order and selection. PDF and DOCX share page navigation, zoom, drag selection, fit-width scrolling and reflow switching. Encrypted documents, JPEG 2000 and JBIG2 are unsupported. |
| Svg and vector rendering | [SVG](../../src/formats/svg/mod.rs), [rasterizer](../../src/vector/raster.rs), [driver](../../src/app/vector.rs) | Static SVG and SVGZ, paths and arcs, strokes, gradients, clip paths, masks, groups, filters, embedded images, text and text paths. UTF-8 source edits invalidate the picture. No scripting or external downloads. Some CSS, effects and text shaping differ. |
| Fonts | [readers](../../src/vector/font/mod.rs), [hinting](../../src/vector/font/hint/mod.rs), [discovery](../../src/platform/fonts.rs) | TrueType, collections, CFF, Type 1, CID mappings, pair positioning and bounded TrueType hints. Fonts are loaded on demand. Bitmap-only colour emoji and full complex-script shaping are gaps. |
| Image, Gfx | [codecs](../../src/formats/image/mod.rs), [photo jobs](../../src/app/photo.rs), [overlays](../../src/render/graphics.rs) | [Image comparisons](images.md) cover PNG including Adam7, animated GIF, BMP, Netpbm, WebP, JPEG XL, baseline and progressive Huffman JPEG, EXIF and zoom refinement. Kitty, sixel, cells and native windows support GIF playback. Animated WebP and JPEG XL stop at the first displayed frame. Display scaling uses nearest samples and sixel uses 64 colours. |
| Jxl, JxlBits, JxlEntropy, JxlModular, JxlVarDct | [decoder](../../src/formats/image/jxl/mod.rs), [entropy codes](../../src/formats/image/jxl/entropy.rs), [layers](../../src/formats/image/jxl/layers.rs) | Bare streams, boxes and fragments, modular and VarDCT, progressive frames, XYB conversion, filters, patches, splines and noise. Limited colour management. Six reversible colour transform cases deliberately follow the original source pixels and djxl. |
| ImageEdit, ImageRetouch | [model](../../src/picture/mod.rs), [operations](../../src/picture/transform.rs), [tools](../../src/editor/picture.rs), [output](../../src/app/picture.rs) | Editable annotations and text, [Workshop palette](../../src/picture/palette/workshop.rs), crop and straighten, resize, turns, flips, blur, pixelate, clone, heal, PNG and JPEG export, cancellation and mixed undo. [Retouching](../../src/picture/retouch/mod.rs) uses aligned sampling, a bounded spot search and a multigrid Poisson solve. Fonts, outlines and compositing can give different pixels. Flattened exports omit source metadata. |
| Vt and integrated terminal | [VT](../../src/vt/mod.rs), [terminal](../../src/terminal.rs), [child processes](../../src/app/terminal.rs), [control socket](../../src/platform/control.rs) | POSIX PTYs, tabs, scrollback, command marks, search, selection, activity, signals, filters, shell hooks, editor clients, piped documents and Rerun on Save. [Nested Kitty and sixel](../../src/vt/graphics/mod.rs) support direct image data, scrollback and cell fallback. The native panel does not advertise graphics. No ConPTY backend or full reflow on resize. |
| File transfer | [protocol](../../src/transfer.rs), [driver](../../src/app/transfer/mod.rs), [DEFLATE](../../src/formats/deflate.rs) | Consent-gated Kitty uploads and downloads, directory trees, drop offers, progress, cancellation, no-clobber publication and bounded compressed input. Exercised with a protocol peer on a PTY. Live remote use remains unverified. |
| Graphical text and prose | [strips](../../src/render/strips.rs), [menus and labels](../../src/render/strips/chrome.rs), [prose](../../src/prose/viewport.rs), [editor controls](../../src/editor/prose.rs) | Graphical bars, popups, settings, file views, zoom, proportional text and Markdown preview with source positions. Long lines and unsupported glyphs have fallbacks. Bidirectional shaping and full Markdown coverage remain open. |
| Native window | [display](../../src/app/display.rs), [damage tracking](../../src/render/gui.rs), [window](../../src/platform/gui.rs), [protocol clients](../../src/platform/gui.c) | Linux Wayland and X11, including X11 with and without shared memory. Tests use private Xvfb and nested Weston. Physical displays, input methods and desktop-specific interactions still need coverage. |

## Quick Open

`make parity-quick` checks scores, matching character indices, ordering,
total counts and pinned selection after each streamed batch or edit.
`python3 -B tools/quick_parity.py 400` runs 5,621 states containing
185,352 ranked rows. Results stop at 256. Narrowing reuses a full
matching subset of up to 4,096 paths. The picker stores a single byte
per character of prepared ASCII paths up to 256 bytes. Longer names
and non-ASCII text use the scalar matcher. Ctrl+Tab and Alt+0 use a
100-entry history. Back and Forward include the direction of text
selections and the current cell and anchor of rectangular selections.

The [picker benchmark](../../examples/picker_bench.rs) creates 50,000
synthetic paths in 200 batches. It runs a fixed query sequence 15 times
and checks a hash of the match counts between builds. The table shows
medians over five alternating release runs on x86-64 Linux.

| Rust picker | Build index | Extend selective query | Other query edits | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Before, `8ee757e` | 22.244 ms | 14.4647 ms | 13.4903 ms | 19.38 MiB |
| Prepared paths and narrowing | 30.450 ms | 0.2315 ms | 1.7799 ms | 14.99 MiB |

The extra 8.2 ms of preparation at the cap is spread across arrivals.
Times exclude filesystem enumeration and display. To reproduce, use the
same example source with both revisions, build each with
`cargo build --release --example picker_bench` and keep the first binary.
Run `python3 -B tools/picker_compare.py /path/to/first-binary` with the
second build present. The Linux RSS wrapper measures the child alone.

## Workspace search scope

`make parity-scope` compares four decisions for each test input with
`Cmedit.Search`. They cover individual glob matches, file inclusion,
directory pruning and the binary extension list. The longer command
`python3 -B tools/scope_parity.py 50000` checks 50,303 cases. The
[filter](../../src/search_panel/scope.rs) compiles the lists once per scan.
Only a whole `**/` segment can match zero directories. The matcher
uses one row of boolean states per candidate and folds each scalar
individually. Slash-free patterns apply to the basename.

The PTY tests stage and save a replacement with files open in sibling
directories and inside a default-excluded directory. They also check F7
after opening a nested result, then change the search root and verify
that stale results cannot be staged. File traversal reports a partial
search at its limits. An open document still needs a path inside the
root and must pass the filters. The Rust reader treats RTF like the
other document formats. Searching it requires Alt+D. The Haskell disk
walker can search raw RTF markup when that option is off.

## Definition lookup

`make parity-definition` checks the language of each path and the first
declaration column on each line, using the same rule as the reference
picker. `python3 -B tools/definition_parity.py 35000` compared 35,035
cases for all eight reference languages, including repeated names,
Unicode SQL identifiers and whitespace. The Rust-specific declaration
patterns are tested locally. A PTY test opens the last of 2,048 results,
filters and clears the filter, and exercises Home and End. Another
changes a file under a pending jump and then verifies a fresh jump by
copying and pasting the selected non-ASCII identifier.

The worker searches open snapshots before walking disk. It limits
identifiers to 512 UTF-8 bytes and skips declaration lines exceeding
65,536 bytes. The list retains at most 2,048 entries with 160-character
previews. Typing filters results as in the earlier Rust picker. The
reference list only navigates.

`cargo run --release --example scan_bench` compares [indexed and
streaming scans](../../examples/scan_bench.rs) of the same 6,302,844-byte
buffer. Seven alternating passes after warm-up check both counts and
position checksums. The measurements exclude disk IO, decoding, buffer
construction and rendering.

| In-memory scan, 300,001 logical lines | Indexed median | Streaming median | Hits |
| --- | ---: | ---: | ---: |
| Python declarations | 75.776 ms | 12.353 ms | 1,422 |
| Whole-word literal | 97.946 ms | 34.370 ms | 2,844 |

Complete lines are borrowed directly from the rope. Only lines split
between leaves need scratch storage. Literal workspace searches stream
rows over 64 KiB directly from the rope, retaining a short excerpt.
Cancellable literal replacement rejects any partial result.

## Syntax highlighting

`make parity-syntax` compares the end position and class of every compact
run and the state carried to the next line against `Cmedit.Syntax`.
The 2,212-line set covers 17 modes and 23 additional extension aliases.
Only 478 lines agreed before the scanner changes. The expanded set
`python3 -B tools/syntax_parity.py 16000` contains 56,844 lines.
These are deterministic examples and randomized fragments, including
malformed syntax. They check agreement with the reference heuristics,
not a compiler's interpretation. Rust-specific and C-family modes are
outside this comparison.

The syntax target also checks 108 combinations of the 18 logical token
classes and six terminal themes against `Cmedit.Render.thTokens`.
The comparison covers foreground colours, bold, italic and underline
before applying the page background. The PTY and native renderers use
the same paint values. Pixel-level font appearance depends on the display.

The same target compares 28 interface styles per theme with the original
menu, status, gutter, selection, dialog, diagnostic and scrollbar colours
and attributes. To refresh [the embedded palettes](../../src/render/theme/palette.rs)
after a reference change, run `make oracle` and `python3 -B tools/theme_styles.py`.
The terminal themes resolve individual ANSI slots through OSC 4 and the
background through OSC 11. The live Kitty and Ghostty tests compare the
displayed colours to each terminal's replies.

The [highlight cache](../../src/render/highlight.rs) keeps visible runs
and at most 8,192 exact line-start checkpoints. After a distant jump,
the first frame can use nearby context. A single cancellable worker
streams from the nearest verified state and repairs the screen. A result
can be used only for the same language and a verified identical buffer
prefix. An estimate never seeds another checkpoint. A PTY test jumps
64,001 lines into a SQL comment and checks the actual SGR after changing
the opening delimiter and undoing the edit. The cache tests also compare
160 sequences of replacement, insertion and deletion with a full rescan.
After an edit, a row below the changed prefix cannot seed a jump until
its incoming state has been verified. The cached runs remain usable when
both the full line and the incoming state match. A regression test counts
rescans on a viewport of wide JavaScript lines and checks a later jump
into a newly opened block comment. The [paired release measurements](../benchmarks/editor-551034a/README.md#changes-within-rust)
include the regression and the cost after the fix.

## Archive listings

`make parity-archives` compares both release programs' complete UTF-8
listings. `python3 -B tools/archive_parity.py 2000` checks 2,009 archives
including empty files, implied folders, mixed case, wide text, CP437,
control characters, ZIP64, encryption flags and otherwise unreadable
payloads. The [tree](../../src/formats/zip/listing.rs) is built from the
directory and never recursively follows member paths. Member names
never become host paths. The existing 200,000-member limit is joined
by limits of 250,000 tree nodes including the root, 128 path components
and 32 MiB of listing text. A cut listing ends with a warning. Name
padding stops at 1,024 cells even when a longer path is displayed.
Workspace search skips listings. Quick Look and conversion of a
recognized document omit the unused second view.

## Workbook calculation

`make parity-formula` compares a generated XLSX through the original
`sheetGrid` and `resolveFormulas` against Rust `--convert`. It compares
every cell, the count of missing and computed answers and a deliberately
stale cached value. The harness checks that each of the 58 names in
`supportedFunctions` occurs in the inputs. Run
`python3 -B tools/formula_parity.py 25000` after that build for 25,109
formula rows and two dependencies on a second sheet. `make formats`
exercises opening, exporting, searching calculated cells and returning
to a sheet through the archive view on a PTY.

The reader never runs macros or resolves external resources. It retains
the file's stored values, including ODS display text. Unanswered formulas
share a 50,000-cell limit, 8 million evaluation steps and a 10,000-cell
dependency depth. The Rust parser also limits syntax nesting to 64 levels,
source length to 32,768 bytes, expression nodes to 8,192 per formula and
one million per workbook. Each generated string has a 32,767-character
limit. Text construction and insertion each have a 64 MiB budget.
An interrupted calculation never inserts a partial aggregate. An
unsupported function, including one inside an untaken branch, leaves
the formula blank. Uncached shared-formula followers are counted but
not reconstructed. Only the first cell of a repeated ODS formula is
evaluated. Formula results can differ from spreadsheet applications,
particularly for display formats, imported dates and floating point.

The existing CSV reader limits worksheets to 4,096 columns. Rows are
padded to equal width when the sheet and workbook budgets permit it.
A very sparse sheet may keep shorter rows. The active worksheet owns its
table index. One other index of up to 100,000 rows and 500,000 cells
may be retained. Other sheets keep lightweight view state and rebuild
the index when revisited.

### Workbook conversion measurements

`make bench-workbook` on Linux runs both release commands against the
same generated 10,000-row XLSX. Four missing results per order compute
the amount, running balance, size category and recovered unit price.
Every run must produce the independently generated 345,096 bytes of CSV,
including the absence of a final line break. The PTY export separately
checks a final LF, matching the original interactive writer.

| Binary | Elapsed time | Peak RSS |
| --- | ---: | ---: |
| Haskell | 414.280 ms | 101.61 MiB |
| Rust | 69.462 ms | 28.32 MiB |

These [samples](../benchmarks/editor-551034a/workbook-bench.json) use
Rust `551034a` and Haskell `378ba67`. The table gives medians of five
alternating runs after one warm-up per binary on the same x86-64 Linux
host. Times include startup, ZIP decoding, XML,
calculation and writing CSV to a pipe. A small C parent obtains peak RSS
with `wait4` to exclude the Python generator's memory. The inputs are
synthetic. This measures neither interactive latency nor other formats.
Use `python3 -B tools/workbook_bench.py --json result.json` to record
individual measurements, binary hashes and the CSV digest.

## Formatted text

`make parity-rtf` compares 536 layouts with `Cmedit.Rtf`. It checks
14,300 rows for alignment, first-line and hanging indents, rules, text,
colour and the rendered character attributes of 64,552 characters.
Fixtures include the original specification's colour table and hidden
groups, plus generated paragraphs with tabs, wide text, combining marks
and hard breaks. Widths range from 1 to 100 cells.

`cargo test --test rtf` exercises selection, navigation, saving the
source and recovery. `python3 -B tools/format_test.py -k rtf` checks
copy through OSC 52, resize and byte-preserving saves in a PTY with
silent and Kitty probes. Reading positions use the source paragraph,
so a soft wrap need not survive resizing. Copy uses the displayed line
breaks. Command-line conversion uses the unwrapped paragraphs.

The RTF reader accepts up to 8 MiB of markup and 256 nested groups.
It skips objects and binary payloads and combines UTF-16 surrogate pairs.
Images and embedded fonts are preserved in the source but are not
typeset in this view. Beyond a million laid-out rows the reader uses
the bounded plain wrapping cache without paragraph alignment or rules.

The same target checks 67 RTF text exports plus 29 Word exports and
232 Word reflow layouts against the Haskell mappers. The latter cover
2,516 rows and 9,784 styled characters. Word's page view keeps its own
paragraph numbering. A map to those numbers accounts for omitted empty
paragraphs, row boundaries and page breaks. `make pty-docx` exercises
the page and reflow toggle, including reopening page 12 in a 25-page
fixture. Stored reading positions still accept the old `unit:line` form.
Wrapped passages can store a source column and separator offset as well.

OpenDocument adds 33 exports and 264 layouts. EPUB adds 36 chapter
exports and 288 layouts. These exercise nested styles, note and ruby
suppression, preformatted blocks, headings, lists, alignment, units,
quoted passages, alternate text and tables. The EPUB editor combines
spine members into one view while search retains chapter-local offsets.
The PTY suite checks cross-chapter copying, an unreadable chapter,
UTF-16 package members, encoded paths and export. These readers do
not implement CSS or full word processor pagination.

## Terminal Activity

`make parity-activity` compares the Markdown report and CSV byte for byte
with the Haskell implementation for seven histories, from no terminal
through 203 commands. Shell marks supply the command boundaries. A
separate test exercises process accounting with synthetic times, including
PID reuse, stale observations and changing memory consumption. The
Linux worker follows the shell's process tree through `/proc`. If the
per-thread child lists are unavailable, descendant metrics may be missing.

`make pty-terminal` includes a private Bash session that finds and copies
a short command, saves a report, reruns a verified command, exports CSV,
and checks that later unsaved commands stay out of the journal and session
snapshots. The original shell scenarios also exercise fallback timing,
memory, signals, notifications, input flooding and process teardown.

## Terminal images and graphics transport

The integrated terminal decodes direct Kitty RGB, RGBA and PNG messages
and sixel data into its own bounded picture store. Placements use
scrollback coordinates. A child cannot supply a host file name or a
shared memory handle. The outer renderer assigns image IDs, clips visible
pieces, and can fall back to coloured cells. The [graphics traces](../../tools/vt_graphics.py)
compare terminal text, replies, placement geometry and pixel hashes at
three scrollback offsets. The larger command
`python3 -B tools/vt_graphics.py 10000` checked 10,068 traces.

The [outer transport](../../src/render/transport.rs) negotiates inline
compression and local resources independently. On Linux a successful
local probe enables private shared memory. A probe expires after two
seconds. Unsupported or oversized transfers fall back to compressed
or raw inline data. The editor reserves all frames of an animation before
creating its first local object. The outer object budget is independent
of the per-terminal picture store.

`make pty-transport` checks the identical 592 × 592 SVG raster on all
three paths. One placement used 1,873,296 terminal bytes as raw base64,
35,308 bytes with zlib and 84–88 bytes with a shared memory name, whose
length depends on the process ID. The last path also wrote all 1,401,856
pixel bytes to shared memory. These are protocol byte counts. They exclude
terminal paint time and do not measure network throughput. The tests also
check graphical text and PDF strips, a noisy image, animated frames,
negotiation, object limits, normal exit and SIGTERM cleanup.

## Retouch replays

`make parity-retouch` sends the same 301 operations to the Haskell image
module and the Rust editor's stroke queue and worker. The check compares
a 64-bit hash of every RGBA byte, including hidden colours and all pixels
outside the brush, or the returned error. Rust also checks exact undo
and a second hash after redo. `python3 -B tools/retouch_parity.py 3500`
extends this to 3,701 cases with a fixed seed. Fixtures cover subpixel
offsets, overlapping paths, odd-sized and one-pixel domains, clipping,
transparent texels, gradients, texture and a missing boundary ring.
These cases use the same base pixels and brush positions in both languages.
They exclude decoding, pointer mapping, vector drawing and export.

The 250 px size ladder bounds the editor's diameter. Clone, blur and pixelate
are capped at 4,194,304 pixels. A heal, including its boundary, is capped at
1,600,000. The solver reuses its grids for all three colour channels and
runs at most 64 cycles per channel. The worker checks cancellation during
mask construction, source selection, smoothing and final blending.

`make pty-picture` also reconstructs the last live Kitty Clone preview
on an opaque 480×240 image and compares it with the PNG saved after
release. The [preview](../../src/picture/retouch/live.rs) keeps the
latest stroke in 32×32 tiles. An aligned Heal shows the sampled texture
until the solver finishes. A translucent Kitty layer cannot erase opacity
underneath it, so fully transparent source pixels can look different
until release. See [worker benchmarks](images.md#retouching-pictures-with-drawings)
for memory, undo depth and elapsed time with and without drawings.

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
| Definition results | 2,048 hits, 512 bytes per query, 64 KiB per line |
| Workspace disk inputs and results | 8 MiB per file, 2,000 matches per file, 20,000 total, 5,000 matching files |
| Workspace document search | 64 MiB disk input, 200,000 paragraphs or non-empty cells and 16 Mi characters per document |
| Bulk replacement | Stage up to 50 files. Above 50, confirm writes for closed files. Both paths share a 128 MiB preparation budget |
| Table | 1 million records, 4,096 columns, 12 million cells, records under 16 MiB |
| Session snapshots | 50 named files per session, up to 4 MiB per eligible clean file |
| Ordinary image | 64 MiB encoded, 16,777,216 pixels, 65,536 per axis. GIF stores up to 4,096 frames and 256 MiB of frame pixels. |
| JPEG | 160 million input pixels for sequential and 40 million for progressive. At most 40 million displayed pixels and 20,000 per axis. Separate scan and coefficient limits. |
| PNG | Up to 192 MiB encoded on disk. Accepts ordinary image dimensions and JPEG display dimensions. Streams files of 8 MiB or more. |
| Picture undo | 2,500 steps, at most three full snapshots, 64 MiB accounting budget for patches and layer pointers |
| Image drawing | 1,024 layers, 16,384 points per drawing or 100,000 per retouch, 2,000 characters per label, 8 queued strokes |
| Graphical text | Up to 512 cached strips and a 24 MiB pixel budget, 512 glyph masks, 2,097,152 display pixels |
| Terminal | Nine tabs, 10,000 scrollback lines by default, 16 MiB history budget per tab, 200 command blocks |
| Nested graphics per terminal | 16,777,216 pixels per picture, 96 MiB stored image bytes, 1,024 images and 1,024 placements |
| Host graphics objects | 256 pending local objects, 64 MiB total |
| Control socket | Up to 16 MiB piped text, 4 KiB name |
| Lint | 16 MiB input, 500 ms debounce, two-second rate floor, ten-second tool and twenty-second pass deadlines |
| Terminal file transfers | 10,000 entries, 8 MiB of names, 100 dropped paths, 256 explicit upload paths, 64 KiB protocol payloads |
| ZIP | 64 MiB central directory, 16 MiB per decoded member, 128 MiB cumulative decoded data |
| OpenDocument and Word reading views | 400,000 paragraphs, 8 Mi characters, a million hard lines. OpenDocument styles have a 16-level parent lookup. |
| EPUB | 5,000 spine entries, 64 MiB chapter markup and 16 Mi characters checked between chapters, one million source lines and 400,000 styled spans |
| PDF | 128 MiB input, 2,000 pages, 16 MiB extracted text |
| SVG | 16 MiB source or expanded SVGZ, local resources restricted to the document tree |
| DOCX | 256 XML parts with a 64 MiB XML budget, 96 MiB of page display lists |
| Page rendering | 16 Mi pixels per vector raster. Three float RGBA canvases of layer allowance including the destination, clamped to 16–512 MiB. Physical RGBA8 layers use four bytes per pixel. 256 × 1,024 pixel bands and a 16-page fit-width window |
| Prose | Fallback above 8,192 characters per line or 32,768 per viewport. Cache bounded at 512 lines and 65,536 characters |
| Folder | 20,000 entries, 128 visible thumbnail requests, one active reader per queue. Up to 64 icon and badge rasters within 4 MiB per display, plus up to 4 MiB of alternate visible label states in Kitty |
| Quick Look | 4,096 px per side and 12 million pixels total. Four cached answers with at most 16 MiB of images, 64 KiB text sample |
| Git | 16 MiB status output, 64 filter names, five-second deadline, 1 GiB child address space where supported |

These are individual limits. They do not constitute a whole-process memory
ceiling. Editing a large amount of data across many undo steps, opening many
documents, or reading complex files can still consume significant memory.

## What the tests establish

Run these commands in the Rust checkout. The default `REFERENCE` is
`../cmedit-haskell`. For a different checkout export `REFERENCE` before running
the reference-dependent commands. Linux is the tested host.

| Command | Evidence |
| --- | --- |
| `make lint windows-check test-full` | Formatting, Clippy with warnings denied, Windows cross-target type check, then 673 Rust tests in both debug and release. One test runs the 10,412 original assertions. The parity and artwork targets run 13 additional tests that need reference tools and fixtures. |
| `make pty` | 72 editor tests using a real pseudo-terminal. Includes signals, terminal restoration, screen reconstruction, mouse, clipboard stubs, config, recovery, concurrent instances, undo, workspace changes, mixed text/CSV session restart and a giant wrapped line. |
| `make pty-desktop` | Eleven sessions: window title and its restoration, control characters in a file name, OSC 9 notes only while unfocused, scrollback as a document, PDF page keys, host splits with a stand-in tmux and Yarn PnP linting with and without `lint-local`. |
| `make formats images` | 22 file and conversion workflows, plus 86 lossless raster, 88 JPEG and 330 WebP comparisons with Pillow and 28 rejected truncated inputs. |
| `make png-parity` | 356 synthetic PNGs from the original stress generator, compared with Haskell and on a single core. |
| `make pty-jpeg jpeg-parity` | Six original large-photo scenarios, three additional PTY tests, 705 pixel checks from the upstream generator and 68 additional checks covering independent strips and turns. Run these targets serially as they share a photo fixture. |
| `make jxl-parity jxl-large image-fuzz` | [JPEG XL fixtures and mutation tests](images.md) with an independent decoder and the reference editor. |
| `make format-fuzz` | Deterministic mutations of PDF, DOCX, XLSX, ODT, ODS, EPUB, ZIP, SVG, font, RTF, XML, VT, DEFLATE, GIF, BMP and PPM seeds with overflow checks and debug assertions, a 6 GB address-space limit and a per-case watchdog. Package members are mutated and stored again with valid checksums. Half the PDF cases inflate one content, font or object stream, mutate its operators and numbers, and compress it again. Ghostscript-made seeds add CFF subsets, Type 3 fonts, shadings, annotations and object streams. On 16 December 2026 about 1.3 million cases produced no panic, timeout or allocation failure. They included 20,000 for each generated ODT, ODS, EPUB and XLSX seed and 222,000 PDF cases over the repository, CUPS and shared-mime-info PDFs. The stream mutations found that a Flate stream with a wrong `/Length` failed its checksum, because the range then ends with the EOL before `endstream`. The reference never reads the trailer. The reader now retries without that EOL (`tests/pdf.rs`). The [harness](../../examples/format_fuzz.rs) is not coverage-guided. |
| `make editor-fuzz` | Seeded sessions of keys, SGR and X10 mouse reports, pastes, Kitty keyboard reports, probe replies, raw bytes and resizes through `input::Decoder` and `Editor::update`, from 1×1 terminals upwards, over code, CSV, Markdown, wide, hostile and picture documents. Raster jobs finish a few batches late, as on the worker. Each frame is replayed on the integrated VT and compared with a full redraw. The checks cover document control sequences reaching the output, cursors outside the buffer, unbounded undo and picture size mismatches. 110,000 sessions of 500 to 1,000 steps passed on 16 December 2026. They included 1.29 million picture-editing steps and 43,000 raster jobs. Rows holding a lone joiner or variation selector are skipped because they keep a cell of their own, as in the reference. The VT folds them into the previous glyph. |
| `make text-fuzz` | Grammar-generated regex patterns and subjects, syntax lines in every language, CSV tables, Markdown spans, URLs, wrapping, config lines, session and journal round trips, XLSX formulas and VT control sequences (CSI, OSC, sixel, DECRQSS and Kitty graphics), split at arbitrary bytes. Six million cases passed on 16 December 2026. Collecting every regex match restarts the scan after each one, so it can be quadratic in the line for a large greedy program. The workspace search polls for cancellation meanwhile. |
| `make parity` | Builds [the Haskell driver](../../tools/Oracle.hs) against the reference sources, then replays identical raw key sessions through the two input decoders and pure editors. |
| `make parity-activity` | Seven Markdown and CSV comparisons covering empty, in-progress and closed terminal histories, with up to 203 commands. |
| `make parity-rtf` | [Formatted text](#formatted-text) from RTF, DOCX, ODT and EPUB. All 165 exports and 1,320 layouts match the original across 23,153 rows. |
| `make parity-inflate` | 38 complete streams compared with the original and zlib, plus 22,161 comparisons with the single-symbol path at input and output boundaries and after mutations. |
| `make parity-menu` | Compares 60 menu snapshots for labels, shortcuts, mnemonics, separators and geometry across ten editor states, plus 41 Settings rows. See [menu coverage](#menu-coverage) for intentionally hidden CSV actions. |
| `python3 -B tools/input_parity.py` | 9,959 physical input events, including modified keys, extended keypads, every SGR button byte, focus, paste and terminal replies. Rust also decodes each packet one byte at a time. The check compares the event type for terminal replies, leaving the payload to the capability tests. |
| `python3 tools/parity.py 5000` | 800,143 state comparisons across 5,008 sessions, using seed `0xc0ed17`. Checks buffer text, cursor, selection, modified and overwrite flags, both history depths, internal clipboard and preferred display column. |
| `python3 tools/parity.py 1000 --clipboard` | 160,183 state comparisons in 1,012 sessions with extra whole-line and selection cut, copy, undo and redo cases. IO effects are excluded. The PTY tests exercise the system helpers. |
| `python3 -B tools/viewport_parity.py 4000` | 194,170 comparisons across 4,005 sessions. Varies viewport size, tab stops, indentation, wrapping, gutters, scrollbars and comment syntax. Checks the top line, horizontal offset and viewport dimensions as well as the ordinary editing state. |
| `make parity-csv` then `python3 tools/csv_parity.py 10000` | Cross-checks every field, ragged record, row height and column width in 10,032 inputs. Uses generated CSV, TSV, pipe and semicolon files plus parser edge cases. |
| `make parity-scope parity-definition parity-quick` | [Workspace file filters](#workspace-search-scope), [declaration locations](#definition-lookup) and [ranked path lists](#quick-open). |
| `make parity-archives parity-formula parity-syntax` | ZIP listing bytes, workbook formula results, per-line token runs, end states and six theme palettes. |
| `make parity-retouch parity-about` | Full image byte hashes after five retouch tools and 896 animation snapshots across seven window widths. |
| `make parity-vt` and `make parity-lint` | Extended runs compare 10,050 VT traces, including prefixes of five recorded programs, and 10,007 diagnostic inputs against Haskell. Another 5,068 traces exercise nested pictures. |
| `make parity-width` | Compares eight width properties for every Unicode scalar against [Cmedit.Width](../../tools/WidthOracle.hs). The extended run checks 10,125 lines for clipping, cursor windows, display columns, inverse mapping and word wrap. The Rust side also checks the rope against the linear column functions. |
| `make parity-characters` | Checks character classes, simple case mappings and full text case folding for all 1,112,064 Unicode scalars against GHC `Data.Char` and `Data.Text`. Regenerate with `make target/hs-chars` then `python3 tools/character_tables.py` when updating the pinned compiler. |
| `make parity-regex` | Leftmost matches, empty matches, greedy and lazy repeats, case-sensitive and folded character classes and capture substitutions. The extended run compares 10,084 examples to `Cmedit.Regex`. |
| `make parity-links` | The extended run checks 10,011 paths and URL-bearing lines for escaped URIs, character offsets and stable OSC 8 IDs. |
| `make pty-terminal` | 20 panel, shell and editor-client cases and five nested graphics, cursor and mouse scenarios. The teardown check follows only the PID it started. |
| `make check-artwork` | Original SVG and PNG bytes, embedded fonts, 433 filename results and 231 premultiplied RGBA comparisons across square and rectangular boxes. The badge check uses full SVG bounds as explained in the [asset notes](../../assets/README.md). |
| `make terminal-artwork` | Live Kitty and Ghostty in private X11 sessions. Checks shared folder icons, both axes of scrolling in text and tables, grid changes and resize, tool palette visibility, popup stacking and real mouse report encoding. |
| `make parity-sixel terminal-sixel` | [36 byte streams](rendering.md#editor-artwork-and-graphical-menus) compared to Haskell, then folder icons, labels, dropdowns, focus and scrolling in a private XTerm. |
| `make terminal-sizes` | The 9–13 point sweep checks 15 combinations of terminal and font size for folder clipping and 10 for mixed-script scrolling, cursor placement and saving. |
| `make pty-folders` and `make pty-transfer` | 57 original folder scenarios, two recursive folder searches, two header zoom and layout tests and ten transfer scenarios with isolated file trees and the original Kitty protocol peer. Transfer fixtures use the work volume because a RAM-backed temporary directory can finish the 4 GiB copy before the simulated cancellation. A separate Rust test cancels immediately after the last chunk. |
| `make pty-picture` | All 32 standard upstream image editor scenarios plus comparisons between live Clone and export and a mouse protocol round trip across picture editing and text. This adapter removes desktop display variables to protect the host clipboard. `make picture-memory` runs both optional large-image measurements on both executables. |
| `make pty-transport` | Eight original transport scenarios plus [exact RGBA comparisons](#terminal-images-and-graphics-transport) for images and overlays. |
| `make pty-strips` | Ten original text overlay scenarios, two original continuous PDF mode tests and one grid-to-text round trip covering graphical bars, placement ownership and mouse coordinate changes. |
| `make pty-svg pty-pdf pty-docx` | Original reader and page-strip scenarios, plus SVG source edit/save and fallback tests and a DOCX page/reflow round trip. The Rust close-cycle test samples Linux RSS and idle CPU in place of the GHC collection log. |
| `make docx-parity` | [Word layout and selection](rendering.md) compares printed words, selectable glyphs, equation rectangles, clipboard text, highlight bounds and rendered pixels. Scripts and footnote markers stay on their line in Rust. |
| `make docx-charts` | [49 embedded charts](rendering.md#word-charts), 294 copy regions and both ordinary and reversed axis labels. |
| `make gui-test gui-wayland` | In private displays, exercises editing, saves, clicks, dirty quit, dialogs, Markdown, SVG, GIF playback, WebP, PDF navigation, Word reflow, folder thumbnails, Quick Look and inline rename. X11 shared memory, X11 image uploads and nested Wayland all passed. |
| `make verify-rendering` | Direct comparisons of [rendered documents and fonts](rendering.md) with the Haskell implementation. Includes malformed documents, installed fonts and icon corpus checks. |
| `make upstream` | Imports selected original PTY assertions. [The adapter](../../tools/upstream.py) redirects the executable and disposable configuration paths. Coverage includes menus, reload, journals, session restore, bulk saves, tables, search, paging, document bookmarks, PDF and Kitty/sixel mode changes. |
| `make soak soak-long` | 60,000 and 600,000 scripted operations. Compares first and last quarter memory and operation costs under the original growth thresholds. |
| `make verify` | The standard Rust checks, standard-size differential tests, upstream PTY subset and both soak lengths. Run `make parity-extended` for all larger replay sets. |

The three editing replays above compare 1,154,496 editor states. Many are
successive keys in a single session. Parser inputs, glyphs, pixels and
editing states have different units, so these counts cannot establish a
percentage of overall feature parity. The separate [table replays](#table-replays)
report where the editors diverge.

The [PTY check](../../tools/pty_test.py) also drives Unicode cursor and
mouse positioning through a file save, a positive REP response,
a regional scroll in both directions and a URL click against an isolated
opener. This checks the actual output stream on a Linux pseudo-terminal.
One test splits legacy and SGR mouse reports across 80 ms delays and
interrupts them with fresh reports. It checks the raw terminal flags,
the saved file after a deliberate click and edit, and restoration of
echo on exit. The input driver uses a separate deadline for partial
packets so short polling intervals cannot expire a key early.
If those bytes can still denote Esc, completed image and load jobs wait
for the key decision. This keeps a prepared replacement image in its
temporary file when the user has already pressed Esc to cancel it.
Other cases exercise a pixel report preceding a mode acknowledgement,
two clicks at different pixels in the same cell and an old X10 packet
arriving while the editor expects pixels. They also check focus return
in a silent terminal and one that acknowledges graphical mouse modes.
With no ioctl pixel dimensions the PTY can also answer XTWINOPS 14 alone.
The test checks the uploaded strip dimensions after resizing and verifies
that a direct cell measurement overrides a later text-area estimate.

The folder, transfer, terminal, text overlay and upstream test launchers
remove inherited desktop display variables. A disposable HOME alone
allows concurrent tests to exchange paths through X11. The path-field
scenario caught this during parallel verification. All 61 folder
scenarios passed after isolation, including Ctrl+C and Ctrl+V in that
field. Clipboard-specific tests use stub helpers or private displays.

The [width check](../../tools/width_parity.py) separately compares all
1,112,064 Unicode scalars. CMeDit 0.17.0 stops scanning its width ranges
as soon as a lower bound exceeds the character. Three ranges occur out of
order at the end of the zero-width list. Sorting the source table activates
192 entries that Haskell never reaches. The [generator](../../tools/width_tables.py)
preserves the observed rule, including one cell for U+1AB0–1AFF,
U+1DC0–1DFF and U+20D0–20FF. This tests compatibility with the reference.
Terminal emulators can still cluster glyphs differently.

In a temporary copy of the reference commit, GHC 9.6.6 built the two
suites. `make test` and `make test-full` each reported **10,412 passed and
zero failed**. The generated DOCX corpus was present for both test builds.
`make windows-check` also passed there. Those 10,412 assertions exercise
Haskell. The [Linux results for the Rust counterparts](results.md)
give the Rust pass and failure counts for the same set of IDs.

One upstream test has an incompatible expectation. The older
`pty_folderview.full_graphics` forbids graphical chrome on the folder view.
The newer `pty_textoverlay.folder_chrome` requires it. Both the reference
binary and this port draw graphical bars. The folder runner leaves the old
case out and runs the newer one through `make pty-strips`. Its additional
[round-trip test](../../tools/pty_strips.py) verifies that graphical bars
remain separate from text rows, stale images go away, and changing
documents restores the correct mouse protocol.

A clean archive of `23024f7` with an empty Cargo cache and no adjacent
reference checkout passed all 673 standalone tests in both profiles
with `--frozen --offline`. Its optimized executable and strict assertion
report were byte-identical to their in-tree counterparts. With the
reference tools and generated DEFLATE corpus available, all 686 Rust
tests also passed together in release mode.

The Linux PTY checks use silent and simulated capability replies. The
private-display runs additionally used the real Kitty, Ghostty and XTerm
emulators. Kitty and Ghostty each ran 50 cycles in cell mode and 50 in
full graphics mode (`--mouse-cycles 50`). Across 200 cycles of switching
between picture editing, menus, documents and Find, the capture recorded
3,797 SGR mouse reports and 600 restores with no legacy mouse reports.
The number of motion reports varies with event coalescing.
Native X11 shared memory, X11 image uploads and nested Wayland also passed.

The `x86_64-pc-windows-gnu` release build and all 26 test executables
linked with MinGW-w64 on Linux. Reproduce with a Windows GNU linker
on `PATH` and the corresponding Rust target installed.

```sh
cargo build --release --offline --frozen --target x86_64-pc-windows-gnu --bin cmedit
cargo test --release --offline --frozen --target x86_64-pc-windows-gnu --no-run
```

Physical displays, native Windows and macOS remain untested.

## Menu coverage

The [menu tests](../../tests/menus.rs) compare all six menus in a new
document, a file, a modified file, a selection, a second document, an
editable and a read-only table, a graphics-capable terminal, the folder
grid and Details. Of 60 dropdowns, 56 match directly. The other four
compare every field after removing specific Haskell rows and reducing
the height accordingly.

- In the two CSV Find menus, Rust hides Go to Definition and Go to Bracket.
  Their source-text cursor is inactive while the grid owns editing.
- For read-only CSV, File omits in-place Save and View omits Line Endings
  and UTF-8 BOM. Save As remains available.

Other tests check narrow menus, scrolling, file clipboard actions, the
optional Terminal menu, closed-file and session entries, and looking
up bookmark and completion commands through Ctrl+P followed by `>`.

The [Settings tests](../../tests/settings.rs) compare all 41 original
section and row labels, values, defaults and their order with
`Cmedit.EditorEdit.settingsSpec`. Rust also provides seven Advanced controls
for large files, local linters, graphical text, prose and live statistics. Enter cycles a
choice, Alt+Down opens a list, and Ctrl+S saves. The list and switches use
the same [geometry](../../src/settings/layout.rs) for drawing and clicks.
Cell mode keeps the value visible between chevrons. Graphical surfaces
show switches for on/off choices. A metadata scan reports availability. With lint enabled, a separate worker
can query versions for PATH tools outside the workspace. Local packages
and known package-runner shims stay unchecked. Changes to recovery, automatic
reload, terminal following and local linter execution wait for Save.

## Wrapped text, scrolling and selection

The viewport replay uses a fresh document for each series of keys and
answers Ctrl+V with that editor's own internal clipboard. The command
`make parity` runs a smaller sample. If a mismatch occurs, feed
`target/viewport-divergence.keys` to `target/hs-oracle viewport` and
`target/release/examples/trace viewport`. The session header records the
geometry, tab and indentation settings, wrap, line numbers, both scrollbars
and filename. Subsequent lines contain the raw bytes of each key.

The [six-key case](../../tests/fixtures/cut-after-outdent.keys) found with
`python3 -B tools/parity.py 4000 --clipboard --seed 0x551034a` now matches,
including the selection after Ctrl+K. Both Ctrl+K and Ctrl+X are exercised
with subsequent typing, undo and redo. On the last line of a multiline
document the reference whole-line cut copies the line and moves to its
start while leaving the line in place.

Two safeguards remain intentional. When a deletion actually removes
text, Rust clears a collapsed anchor. The original can leave the anchor
outside the shorter buffer or select part of a different line. For example,
in a new Python file press Ctrl+A, Ctrl+/ and Backspace. Both leave `#`,
but Haskell can still report an anchor one column past the end. Additional
random clipboard seeds can therefore differ. Rust also supports a viewport
starting partway through a single line taller than the whole screen.

## Table replays

`make parity-csv` includes interactive grid comparisons in addition to the
parser tests. `python3 -B tools/table_parity.py 4000 --sorts 6000` runs the extended set.
It drives real key decoders and the clipboard callback. Each state includes
the cell cursor, selection anchor, editing position, dirty flag, undo and
redo depth, copied data, widths, row heights and all field values.

The extended run includes 6,000 shuffled columns with row IDs to check
stable ordering under repeated sorts, undo and redo. It covers numbers,
dates, times, currencies, percentages, mixed inputs and Unicode case folding.
In total 9,780 of 10,032 sessions matched throughout, with 134,714 matching
states. In 252 sessions Haskell added trailing empty
fields when cancelling or undoing an edit in a missing cell. Rust keeps
the original short row. The replay checks that the previous bytes were
restored and that the only extra fields were empty. It stops counting
that session at the first difference. Pass `--strict` to fail on those
as well. The first failing sequence goes to `target/table-divergence.keys`.

Returning to the saved values now restores optional quotes, including on
rows after a multiline field. A changed dirty flag on its own fails the
comparison. The spelling baseline shares the saved rope and only needs a
line offset array for quoted tables with embedded newlines. Save All uses
the positions at dispatch even if editing continues during the write.

Single-field edits update the rope slice, width histogram, following field
offsets and line counts. The [cell index](../../src/csv/cell.rs) in history
contains a fixed number of integers. If a missing field was materialised
or another field's quotes were restored, undo rebuilds the affected record.
For unusually wide records, [the renderer](../../src/csv/view.rs) seeks
to the start of each displayed line and limits the number of bytes decoded
to the available columns plus room for combining marks. Live highlighting
and F3 still match against all characters in each searched field.

`python3 -B tools/table_bench.py --wide --output target/wide-table.json`
measures a short cell next to an 8 MiB quoted value with embedded quotes,
wide glyphs and a newline. It checks all saved values independently with
Python's CSV reader. Pass `--previous PATH` to compare two optimized Rust
executables. The normal 32 MiB CSV benchmark accepts that flag too.

The soak driver now sends the table operations through the editor so it
exercises the same history checkpoints and error handling as interactive
use. Compare memory trends within a run. Older soak timings used lower-level
table operations.

## Reproducing the Haskell test count

The reference suite picks up extra checks when its generated Word fixtures
are present. The following commands use a disposable checkout, configuration
and cache. Run them in Bash from the root of the Rust repository with the
reference in `../cmedit-haskell`. Both builds can take several minutes.

```bash
(
    set -eo pipefail
    work=$(mktemp -d)
    trap 'rm -rf -- "$work"' EXIT
    mkdir -p "$work/src" "$work/home" "$work/tmp" "$work/runtime"
    chmod 700 "$work/runtime"
    git -C ../cmedit-haskell archive "$(cat docs/parity/reference.txt)" | tar -xC "$work/src"
    export HOME="$work/home" TMPDIR="$work/tmp" XDG_RUNTIME_DIR="$work/runtime"
    export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache"
    unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS XAUTHORITY SSH_AUTH_SOCK
    cd "$work/src"
    dest="$XDG_CACHE_HOME/cmedit-work/p43/docx"
    mkdir -p "$dest"
    python3 -B docs/plans/bench/docx/gen_docx.py "$dest/fixtures"
    python3 -B docs/plans/bench/docx/gen_hostile.py "$dest/hostile"
    python3 -B docs/plans/bench/docx/fuzz_docx.py "$dest/fixtures" "$dest/fuzz"
    make JOBS=4 test
    make JOBS=4 test-full
    make JOBS=4 windows-check
)
```

## Continuing the port

1. Expand shared fixtures for key variants, disk formats, conflicting saves,
   clipboard errors and CSV mutations. Keep the first failing replay as a
   regression case. A key mismatch writes `target/divergence.keys`.
2. Extend the 9–13 point zoom, fractional scrolling, clipped dropdown and
   mouse alignment tests to more fonts and terminal emulators. Add
   complex-script shaping and joined emoji without losing source positions.
3. Broaden Word pagination and chart fixtures beyond the current corpus.
   Check the remaining PDF pattern, mesh and colour differences and SVG
   text paths at additional scales. Profile 16-bit grey and indexed PNGs
   with the same work and memory limits.
4. Continue platform work with a native Windows test run, ConPTY, macOS
   process accounting and desktop clipboard checks.
5. Repeat the [release measurements](../benchmarks/README.md) after each
   feature group. Include regressions and unsupported paths in the report.

## Regular expression measurements

The [microbenchmark](../../examples/regex_bench.rs) runs a compiled
expression over fixed inputs in memory. Timing excludes file I/O, pattern
compilation and rendering. The table shows median milliseconds across
five runs of each optimized binary in alternating order. Each process
reports its median of five passes and verifies the match count. The
baseline is Rust `b3f2cb7`. Copy the example to an export of the baseline
and run `cargo run --offline --release --example regex_bench` in each.

| One pass | Earlier Rust | Updated Rust |
| --- | ---: | ---: |
| 25,000 source lines with identifiers | 58.848 | 48.787 |
| 50,000 source lines without a required literal | 50.949 | 9.435 |
| 25,000 multilingual lines | 59.679 | 36.881 |
| Nested repetition, no match in 500,000 characters | 47.267 | 30.981 |
| Two scans of a 999,995-character ASCII line | 22.653 | 1.167 |

The largest improvement applies to a required ASCII literal at the start
of an expression. When matching without case sensitivity, non-ASCII
candidates still reach the full matcher. Only replacement retains the
capture slots for groups 1–9. Search uses two slots and reads ASCII input
as bytes. The workspace worker checks for cancellation inside long lines.
