# CMeDit improvement plans

> These plans were written for the Haskell editor (CMeDit 0.17.0 and
> earlier) and name its modules. The code, the architecture notes and the
> `bench/` harnesses they link to are on the `haskell` branch. The plans
> under `incomplete/` are still open ideas for CMeDit.

Work-plan proposals for performance, long-session stability and capability.
Each file is self-contained: problem, evidence, design, implementation steps,
test plan, risks.

Written 2026-07-25 after a read of the driver (`Cmedit.App`), the pure model
(`EditorState` → `EditorEdit` → `EditorDoc` → `EditorFind` → `Editor`), the
renderer, `TextBuffer`, `Syntax`, `Csv` and `Search`, together with a
purpose-built benchmark harness compiled against `src/` at `-O2`
([`bench/Bench.hs`](bench/Bench.hs) — see [`bench/README.md`](bench/README.md)
for how to build it, which mode produced which number, and the two
laziness traps that make naive measurements of this codebase wrong in
*both* directions).

## Status — 19 of 20 closed

**Every confirmed defect is fixed**, every non-capability plan is closed —
either implemented, or closed on a measurement showing it was unnecessary —
and the huge-file paged view (`0012`) and the crash-safe journal (`0011`) have
landed. One capability plan from the original set remains (`0015`); the
renderer plan (`0003`) is now fully resolved.

| | Before | After |
|---|---|---|
| Live heap after 200 000 edits | 51 MB, growing linearly | **flat** |
| Per keystroke, 3 000-char `.js` lines | 452 ms | **3.8 ms** |
| Per keystroke, 3 000-char plain lines | 7.9 ms | **2.2 ms** |
| RSS after opening *and closing* a 32 MB CSV | 2 507 MB, permanent | **33 MB** |
| Heap held by copying one line out of a 49 MB file | 49 MB | **~0** |
| Saving a 49 MB file | 117 ms, 440 MB allocated | **35 ms, 67 MB** |
| One keystroke in a 300 001-row CSV cell | 7.4 ms, 22 MB | **~0** |
| Opening that CSV | 4 340 ms, 8.8 GB allocated | **794 ms, 852 MB** (`0016` then `0026`) |
| A 4 MiB paste | 592 ms, 1 142 MB | **8 ms, 22 MB** |
| `scaleRGBA` per image placement | 66 ms, 63 MB | **17 ms, 21 MB** |
| Concurrent linter processes while typing | 5 | **1** |
| Opening a 281 MB log (4 M lines) | refused | **opens, 32 MB RSS** |
| Opening a 120 MB single-line file | refused | **opens, 30 MB RSS** |

Verification: `make test` 1 138 → **2 214 passing**, `make soak` (new) flat on
all three axes, `make windows-check` clean. Every guard was checked to *fail*
when its fix is reverted.

Three plans were closed **without** implementing them, because measurement said
not to: `0009` (undo memory is flat, so an edit log buys nothing), `0008`
(grid snapshots cost ~0 thanks to `Seq` sharing) and `0019` (both proposed
search optimisations measured *worse*). Those write-ups are the most useful
thing in this directory for anyone tempted to retry them.

## Read this first: what the measurements actually showed

Six things are genuinely broken (four now fixed), several things that looked
broken are fine, and the rest is design work. Everything below was measured,
not inferred.

**Broken 1 (✅ fixed — `0001`) — history stacks never release memory.** Every bounded history
(`edUndo`, `edRedo`, `csvUndo`, `csvRedo`, nav stops, find history) is bounded
with a *lazy* `take`, which retains everything it promises to drop. Measured
live heap after N snapshot-pushing edits on a small file: 2 MB (5k edits),
5 MB (20k), 21 MB (80k), 51 MB (200k) — linear, where the cap should have made
it flat. → **`0001`**, and **`0008`** for the CSV variant where each entry is a
whole grid.

**Broken 2 (✅ fixed — `0002`) — the syntax lexer is quadratic in line length.** `lexWith` calls
`length` on the remaining line once per token. `lexLine` on 8 000 characters:
81 ms. A full frame over 3 000-character lines: **819 ms**. A three-line fix
(prototyped and measured) takes that frame to 56 ms and the 8 000-char lex to
2 ms. → **`0002`**.

**Broken 3 (found later, same class as 1) — saving allocates 9× the file
size**, because the whole file is materialised as a `Text`, then a
`ByteString`, then copied again for the BOM: 440 MB of allocation to write a
49 MB file. → **`0013`**.

**Broken 4 (✅ fixed — `0014`) — a `Text` slice pins the array it was cut from.** Ten lines
(680 characters) retained out of a 49 MB file keep **49 MB** live. The
clipboard, the find/replace terms and the persisted search history all hold
uncopied slices, so copying one line out of a big file and closing it retains
the file for the session. `Cmedit.Search` already guards against exactly this
for snippets — the guard just is not applied at the other boundaries.
→ **`0014`**.

**Broken 5 (✅ memory half fixed — `0007`; the CSV parse/edit cost remains — `0016`) — opening a 32 MB CSV takes 2.5 GB of RSS, permanently — even after
you close it.** Measured on the real binary through a PTY: RSS climbs to
2 504 MB, and is still 2 504 MB after Ctrl+W closes the document and 2 511 MB
ten seconds later. An idle editor never allocates, so it never collects, so the
RTS never hands the pages back. **A long session's RSS is therefore the
high-water mark of everything it has ever opened, and only ratchets upward.** The cause is `csvParse` running
on a `String` (4.3 s and 8.8 GB of allocation for the parse); the reason it is
*permanent* — and survives closing the file — is the missing idle collection
(`0007` §2b: one `performMajorGC` after 30 s of no input). Also, one keystroke in a large CSV
cell costs 7.4 ms and 22 MB:
`syncWidths` walks every row of the table on every cell edit to *discover*
which cell changed, when the caller already knows.
→ **`0016`** for both, and **`0007` §2b** for the memory-return half.

**Broken 6 — bracketed paste allocates 279 bytes per pasted byte**, with no
size cap at all: a 4 MiB paste costs 592 ms and 1.1 GB. The payload is built
as a `[Word8]` with a six-element list comparison per byte. → **`0017`**.

**Broken 7 — opening a 603 KiB JPEG freezes the editor for over a second.**
The async-load threshold is 2 MiB of *file*, but an image's cost is its pixel
count: this one decodes in 697 ms and its first scale takes another 578 ms, all
on the main thread with no spinner. `scaleRGBA` also builds a cons cell per
output byte (63 MB, 66 ms per call) and runs on every resize, zoom and sixel
animation frame. → **`0018`**.

**And the two findings that are not defects but shape the priorities:**

**The pure editing model is fast and file-size independent.** `update` costs
6 µs per keystroke on a 1 000-line file and 46 µs on a 400 000-line one (that
is `Seq`'s O(log n), not a scan); the whole driver cycle is 2.23 ms/keystroke
on a 200 000-line file vs 2.21 ms on a 5 000-line one. The `Seq`-of-`Text`
buffer with its incremental `bufChars` and pointer-accelerated comparison is a
good design and is not the bottleneck.

**The renderer is essentially the entire per-keystroke cost** — 2.27 ms and
6 MB allocated per frame at 50×200 — and part of it is proportional to whole
line lengths rather than to the visible window. → **`0003`**.

**Status convention:** plans live in `incomplete/` until they are implemented,
tested and verified, then move to `completed/` with a "Resolved" header
recording what shipped and the before/after measurement.

## The plans

| # | Title | Theme | Effort | Priority |
|---|---|---|---|---|
| [0001](completed/0001-strict-bounded-history-stacks.md) | Strict bounded history stacks | memory leak | ✅ **DONE** | — |
| [0002](completed/0002-quadratic-lexer-line-cost.md) | Remove the quadratic in the lexer's step driver | latency | ✅ **DONE** | — |
| [0003](completed/0003-frame-cost-and-per-line-work.md) | Bound per-line frame work to the visible window | latency + allocation | ✅ **DONE** (token runs + bounded visible cache; large-file regression removed) | — |
| [0004](completed/0004-lint-single-flight-and-process-supervision.md) | Single-flight linting; stop process pile-up | resource stability | ✅ **DONE** (group-kill rejected) | — |
| [0005](completed/0005-long-session-soak-harness.md) | A long-session soak harness | proving stability | ✅ **DONE** (in-process; PTY soak deferred) | — |
| [0006](completed/0006-session-observability.md) | Session observability (`debug-stats`, `--stats-on-exit`) | diagnosis | ✅ **DONE** (log mode + Settings row dropped) | — |
| [0007](completed/0007-rts-and-gc-tuning.md) | Idle collection so memory returns to the OS; `-rtsopts`/`-T` | memory held | ✅ **DONE** (nursery tuning dropped; capabilities → `0005`) | — |
| [0008](completed/0008-csv-table-stability-at-scale.md) | CSV table memory and cost at spreadsheet scale | memory | ✅ **CLOSED** — retention fixed via `0001`; rest measured unnecessary | — |
| [0009](completed/0009-undo-as-edit-log.md) | Undo as an edit log instead of snapshots | memory (design change) | ⛔ **CLOSED** — its own gate not met (undo memory is flat) | — |
| [0010](completed/0010-background-work-supervision.md) | Supervising background threads and cancellation | resource stability | ✅ **DONE** (load-outcome gen → noted) | — |
| [0011](completed/0011-crash-safe-journal-and-session-restore.md) | Crash-safe edit journal and session restore | capability | ✅ **DONE** (session restore was deferred to `0025`, now also done) | — |
| [0012](completed/0012-huge-file-read-only-paging.md) | Huge files: paged read-only view | capability | ✅ **DONE** (in-file search deferred) | — |
| [0013](completed/0013-streaming-save-and-lower-copy-load.md) | Streaming save; lower-copy load | memory spike | ✅ **DONE** (per-line decode → `0005`) | — |
| [0014](completed/0014-text-slice-pinning.md) | Text slice pinning at escape boundaries | memory leak | ✅ **DONE** (§4.1; compaction deferred to `0005`) | — |
| [0015](incomplete/0015-incremental-workspace-index.md) | Incremental workspace index (quick open, definitions, symbols) | capability + amortised perf | 3–4 days | medium |
| [0016](completed/0016-csv-parse-and-edit-cost.md) | CSV: O(1) cell edits, Text-based parser | latency | ✅ **DONE** | — |
| [0017](completed/0017-bracketed-paste-throughput.md) | Bracketed paste: bulk reads and a cap | burst stability | ✅ **DONE** | — |
| [0018](completed/0018-image-pipeline-cost.md) | Image decode off the main thread; list-free scaler | UI stall | ✅ **DONE** (decoders left, §2.4) | — |
| [0019](completed/0019-case-insensitive-search-throughput.md) | Case-insensitive search: stop lowercasing every line | throughput | ⛔ **CLOSED** — both fixes measured worse; tests + notes kept | — |
| [0020](completed/0020-performance-invariants-in-the-docs.md) | Codify the performance invariants in the docs | recurrence prevention | ✅ **DONE** (+ `make lint-invariants`) | — |

## Capability proposals added 2026-07-26

Four feature plans, written after the 0.5.x view-mode work (RTF, PDF, ZIP)
proved out the derived-read-only-view pattern. They are separate from the
performance effort above (the "17 of 20" tally does not count them). The
first pair cashes in machinery that already exists; the second pair exploits
the pure-core architecture directly.

| # | Title | Theme | Effort | Notes |
|---|---|---|---|---|
| [0021](completed/0021-office-and-ebook-reading-views.md) | Office and e-book reading views (`.xlsx`, `.docx`, `.epub`) | capability | ✅ **DONE** | Shipped with all three views; the shared XML parser and ZIP member extraction are now available to `0022` |
| [0022](incomplete/0022-sqlite-database-browser.md) | SQLite database browser | capability | 4–6 days | Read-only, size-independent (pager-style windowing over b-trees); shares `0021`'s read-only grid |
| [0023](incomplete/0023-macro-recording-and-repeat.md) | Macro recording, playback, repeat-last-edit | capability | 2–3 days (+1) | Near-free because `Key` is pure data and `update` is deterministic; warm-up for `0024` |
| [0024](incomplete/0024-input-journal-and-deterministic-replay.md) | Input-stream journal and deterministic replay | capability + testing | 4–6 days | Bug repro, replay testing, behavioural diffing. Complements `0011` (now shipped — see its §2); build after `0023` |
| [0025](completed/0025-session-restore.md) | Full session restore (`--restore`, `restore-session`) | capability | ✅ **DONE** | `0011` §6 cashed in: a `session` file of folder + open paths + cursors, restored *before* journal recovery so crash content lands in the restored documents |
| [0030](completed/0030-per-workspace-sessions.md) | Per-workspace sessions, File-menu recent sessions, changed-files dialog | capability | ✅ **DONE** | Sessions keyed by workspace folder (`~/.config/cmedit/sessions/`), `--restore` cwd-scoped with a most-recent fallback; up to 4 restorable sessions in the File menu; "Files Changed Since This Session" offers *Latest on Disk* / *As You Left Them* via clean-exit snapshots (journal format, stamped against the session's `closed:` so a crashed or torn set is never offered, gated on `journal`) |

`0025` joined this table later: it is not one of the four, but `0011` §6's
follow-on, kept here so the capability work reads in one place.

## Performance follow-ups added 2026-07-27

Two optimisation plans written and shipped after `0011`/`0025` landed, in the
measure-first discipline of the original set:

| # | Title | Theme | Effort | Notes |
|---|---|---|---|---|
| [0026](completed/0026-csv-parse-allocation.md) | CSV open: parse off the buffer lines, strict width scan | allocation + latency | ✅ **DONE** | 32 MB CSV open: 1 090 ms / 3.7 GB alloc → **794 ms / 852 MB** (unquoted fast path 684 ms / 425 MB, RSS 587 → 240 MB). Also *found* the modified-table `isModified` cost (2.3 ms/keystroke) — recorded in its §, needs its own plan |
| [0027](completed/0027-adaptive-journal-write-behind.md) | Adaptive journal write-behind, off-thread writes | resource stability + latency | ✅ **DONE** | Steady-state journal traffic for a 40 MB buffer 10 → **2 MB/s** (rate floor, not a longer debounce — a debounce resets per keystroke and would journal *nothing*); write off the loop thread, worst keystroke 96 → 32 ms |
| [0028](completed/0028-csv-modified-flag-cost.md) | CSV modified flag in O(1) (`csvDirty`, the `csvWidths` discipline) | latency + allocation | ✅ **DONE** | `isModified` on a modified 223k-row table: 2.5 ms + 14 MB *per keystroke* → **0/0** (the unmodified case was never free either — 0016's 0.04 ms was a floated-out probe). Adversarial review confirmed the invariants and fixed two latent recovered/staged-CSV baselines that let one Ctrl+Z sweep the only journal copy. Found along the way: ~390 ms/keystroke at the *last row* of a huge CSV, driver-side — became `0029` |
| [0029](completed/0029-csv-last-row-keystroke-cost.md) | CSV last-row keystroke cost (session shape forced the cursor) | latency | ✅ **DONE** | The 390 ms was `sessionShape` (0025) forcing a strict cursor field it then discarded, which for a table is `cellTextPos` re-serialising every row above the cursor. Shape no longer asks documents for cursors (pinned with an error-bomb grid) + a sparse newline-count cache in the `csvWidths` discipline: last-row keystroke **386 → 1.7 ms**, position-independent. Costs recorded: table open +30 %, undo pair +9 %. Adversarially reviewed clean (~24 000 independent assertions). Found along the way, still open: Ctrl+G is dead in the CSV *table* view while its menu entry advertises it |
| [0031](completed/0031-compact-csv-rows.md) | Compact CSV rows without edit or save regressions | retained memory + latency | ✅ **DONE** | 32 MB / 223k-row table: live heap **192 → 146 MB**, real open path **1,045 → 697 ms**, save materialisation **339 → 273 ms**; source spans, packed widths, sparse edits, and bounded fallbacks preserve wide-row and dialect behaviour |
| [0032](completed/0032-image-decoders-round-2.md) | Every image decoder, second pass | decode latency + churn + peak | ✅ **DONE** | byte-identical output; WebP lossless **856 → 80 ms** (7.9 GB → 35 MB allocated), lossy **400 → 109 ms**; JPEG 4:2:0 **262 → 112 ms**, peak **32 → 19 MB**; PNG screenshot **148 → 26 ms**, photo **171 → 61 ms**; animated GIF **366 → 87 ms** (2.4 GB → 136 MB); BMP/PNM 3–19×; fixed two pre-existing hangs/crashes (truncated DEFLATE, cyclic GIF LZW) |
| [0033](completed/0033-jpeg-xl-decoder.md) | JPEG XL decoder, from scratch, then tuned to a stop | new format + decode latency + peak | ✅ **DONE** | every JXL feature for the first displayed frame (modular, VarDCT, patches, splines, noise, layers, LF frames, JPEG recompression); within 1 of libjxl on 137 generated files and all 31 GNOME wallpapers, lossless exact; five reviewer rounds to "no further reasonable gains": 4096² wallpaper **12.7 s → 2.4 s**, 27 GB → 431 MB allocated, peak **~480 → 233 MiB**; EPF-heavy photo **447 → 212 ms**; any-size background load (a 47 KB file can be 16 MP); then a Fable-vs-Astra strategy competition, combined: cancellation-safe parallel restoration/noise/render/lossless groups, wallpaper **2.3 s → 1.05 s** at 4 threads (−12 % at 1), lossless **−41 … −69 %** at 4 threads; output byte-identical |
| [0034](completed/0034-vector-rasteriser-svg-and-pdf-pages.md) | A vector rasteriser: SVG pictures and true PDF pages | new capability | ✅ **DONE** | from-scratch display list + anti-aliased rasteriser, TrueType/CFF/Type 1 fonts, SVG front-end, PDF page renderer (fonts, shadings, transparency, images incl. CMYK JPEG and CCITT) and an editor page view; kitty/sixel pixels re-rasterised sharply at any zoom, half-block floor. SVG: 2987/2997 system icons within 1 % of resvg. PDF: median **0.05 %** AE vs pdftocairo over 366 corpus pages (worst 3.6 %); prefetched page turn ≈ 55 ms, idle CPU 0 %; five Fable reviews, every hostile file bounded (a 10 KB form/Type 3 bomb, a 21 KB CID-width bomb 2.3 GB → 14 MB) |
| [0035](completed/0035-jpeg-libjpeg-exact.md) | JPEG, third pass: bit-exact with libjpeg-turbo, and fast | correctness + decode latency | ✅ **DONE** | max 0 against Pillow on 142 + 112 files, display and raw (HEAD differed by up to 255); fixed three bugs (first row/column of subsampled pictures, edges interpolating into MCU padding, RGB-coded files as YCbCr); integer LL&M IDCT, triangle upsampling, table colour, one register-state entropy decoder for every scan kind; 1 core big420 **2013 → 399 ms**, wallpaper **2250 → 444 ms**, progressive **1109 → 368 ms**; -N4 big420 **619 → 175 ms**, wallpaper **781 → 206 ms**; fuzz outcomes unchanged; written from T.81/JFIF/LL&M, IJG acknowledged |
| [0036](completed/0036-png-decode-in-place-parallel-streamed.md) | PNG, third pass: in place, from slices, in parallel and from a stream | decode latency + peak memory | ✅ **DONE** | byte-identical at every capability count, fuzz outcomes unchanged; harness **2845 → 414 ms** (−85.5%), peaks −12.7%; editor first picture −77/−82% (kitty/no replies) with peaks −18/−16%, every large file faster *and* smaller; 1.8× ImageMagick and 2× Pillow single-threaded; inflate on the caller with a pipelined wavefront unfilter, IDAT slices, a streamed open, placed workers + `-qm`, on-demand font discovery; `inflateDyn` (ZIP/PDF/`.svgz`) moved onto the fast loop, **460 → 96 ms**, exact against the original on ~260 000 fuzz checks |
| [0037](incomplete/0037-pictures-without-an-alpha-channel.md) | Pictures without an alpha channel (RGB storage for opaque images) | retained + peak memory | 4–6 days | Every decoder returns RGBA today, though JPEG, most PNGs (31 of 33 sampled) and most screenshots are opaque: a quarter of every such picture's pixels (ai4096 −16 MiB, about −14% of its editor peak), and kitty `f=24` payloads a quarter smaller. A channel count on `Image`, consumers first, then producers by construction, then opaque-by-scan |
| [0038](incomplete/0038-interactive-archive-browsing-and-tar-gzip.md) | Interactive archive browsing and `.tar` / `.gz` / `.tar.gz` support | capability | 4–6 days | `Enter` on an archive listing member extracts just that member in memory under `maxMemberBytes` and dispatches it through `classifyBytes True` (opening JSON, CSV, PNG, SVG, PDF natively, read-only); extracts reusable `Cmedit.Gzip` + adds `Cmedit.Tar` for `.tar`, `.tar.gz`, and standalone `.gz` logs |
| [0039](incomplete/0039-formatted-markdown-reading-view.md) | Formatted Markdown reading view (`Alt+T` toggle) | capability | 3–4 days | Lightweight `Cmedit.Markdown` → `RtfDoc` front-end reusing `Rtf`'s layout, selection, `Ctrl+F` find, `[`/`]` + `Ctrl+G` heading jumps, and live edit-counter staleness; buffer stays editable and authoritative; `markdown-view = source \| preview` config key |
| [0040](incomplete/0040-built-in-diff-view.md) | Built-in diff view (unsaved changes, disk changes, `--diff`, optional Git gutter) | capability | 4–6 days | Pure bounded Myers diff over `Seq Text` (with `ptrEq` prefix/suffix fast path) + `Lang = Diff` syntax highlighting; covers unsaved edits, staged Replace All review, disk-changed `◆` files, `DKSessionChanged` snapshots, `cmedit --diff a b`, and optional async `JGit` gutter marks |
| [0041](completed/0041-kitty-graphics-shm-and-compressed-transport.md) | Kitty graphics: local shared-memory (`t=s`) and compressed (`o=z`) transport | latency + wire bandwidth | ✅ **DONE** | Probe-gated local `t=s` POSIX shm / `t=t` Windows temp (`i=32`, only after `i=31;OK`; ~73–76 B wire vs 3.0 MB raw, masked teardown + batch-tagged 256-entry / 64 MiB ring + >256-frame fallback + 2 s probe sweep) and hand-rolled RFC 1950/1951 `Cmedit.Deflate` (`o=z`, probed via `i=33`; `cmedit-slides.pdf` p1 2.68 MB → **38.1 KB / 70.3×**, 10-page maxpay 3.01 MB → **86.0 KB / 35.0×**, SVG **49.4×**, noisy bailout, worker-side `ZlibCache`, zero peak-memory regression); 71 unit assertions + 8 PTY scenarios + `make static` + `make windows-check` |
| [0042](completed/0042-row-level-render-caching.md) | Row-level render caching in `Cmedit.Render` | latency + allocation | ✅ **DONE** | Driver-owned `RenderCache` (plain + word-wrap, bounded to visible viewport, re-anchored on `==` hit) + direct-write `expandLineCellsInto` + `Link.hs` `://` fast-reject + pre-remapped 24-bit theme rows + strict `ptrEq` / `unsafeFreeze`; 50×200 `-O2` typing `.js` 5k×120 **173 → 30 ms** (519 → 48 MB), `.js` 5k×600 **394 → 36 ms** (1 228 → 58 MB), `.js` 200k×120 **30 ms** (O(1)), 1-line scroll `.js` 5k×3000 **476 → 115 ms** (1 137 → 226 MB), wrap typing **408 → 47 ms**, all-miss worst-case ≤ +4.7%; differential + 250-case randomized + live-heap + remap-contract tests in `RenderCacheSpec` |
| [0043](completed/0043-docx-graphical-page-view.md) | Graphical DOCX page view (Tier 2.5) | capability | ✅ **DONE** | pure-Haskell OOXML typesetter: `DocModel` (integer `Twip64`), then checkpoint pagination (`PageStart`), then `Scene` + `PageGlyph` on `0034`'s raster, font and strip stack via `PageView`. Covers styles, themes and numbering, tables, floats, columns, notes, `.odttf`, DrawingML/VML/SmartArt, 2D charts and OMML. `docx-view` defaults to `auto` (pixels → pages; unshaped scripts stay reflow). Against LibreOffice: pages 37/37, line breaks **99.25%**, word displacement p95 **0.58 pt**, pixel AE **3.38%**. Against Word: `<Pages>` **50/59** real documents vs LibreOffice's 45/59. Page 1 in 15–21 ms, 190–300 pages/s. Four Fable reviews; hostile, fuzz and RASTER_SAFE sweeps clean (10 GB → 316 MB object amplification, 6.5 GB → 155 MB auto-fit tables) |
| [0044](incomplete/0044-printing-and-pdf-export.md) | Printing, print preview and PDF export (Linux, macOS, Windows) | capability | 15–22 days (P1+P3 cut: 8–10) | One `sheetScene` feeds a `PageView` print preview, a streaming pure `Scene` → PDF writer (Type 3 glyphs, identity-shared forms, rasterised fallback, invisible text layer) and a banded GDI raster; CUPS via `lp`/`lpstat`/`lpoptions`, Windows via hand-rolled `gdi32`/`winspool` FFI in a new `Cmedit.PrintSys` platform module; own TUI `DKPrint` dialog (duplex, n-up, ranges, paper, highlighting) with driver Printer Properties… (Windows) and generated PPD Advanced… (CUPS); manual duplex; Save as PDF, `--pdf`, `--print`; SSH printing deferred |
| [0045](completed/0045-memory-footprint-code-pages-and-nursery.md) | Memory footprint: resident code pages and the nursery | memory held | ✅ **DONE** | Idle RSS with a folder and one file open 49.8 → 30.9 MiB: `-A1m`; SpecConstr/LiberateCase off in 65 cold modules (`.text` 53.4 → 44.1 MiB); `make static` links twice and packs GC-read and startup sections (`packaging/link-order.py`). Cost: ~0.4 ms CPU per keystroke from `-A1m` |
| [0046](completed/0046-integrated-terminal-panel.md) | Integrated terminal panel and Terminal Activity | capability | ✅ **DONE** (stages 0–4) | Own pty driver and xterm-faithful emulator (`Vt`/`VtScreen`, ~90 MB/s, 10 000×120 scrollback in 1.17 MiB) under the document; several terminals, alternate screen, mouse/paste/kitty-key pass-through; nonce-authenticated bash/zsh/fish integration with command blocks, links, errors into problems, Filter/Send Selection/Open Output, Rerun on Save; control socket for `cmedit file`, `$EDITOR`, `cmd \| cmedit -`; live **Terminal Activity** document (running tree, per-command peak/average memory, CPU, history, per-program totals); non-blocking per-pty writer, sampling off the loop (typing ≤ 69 ms under a 1500-process tree). Closed-panel cost missed the 400 KiB target: `.text` +2.4 MB, idle RSS +1.9 MB. 8 363 tests at -O1/-O0, 18 PTY scenarios; stage 5 (re-wrap, ConPTY, macOS stats, vttest) open |
| [0047](completed/0047-graphical-folder-view.md) | Graphical folder view | capability | ✅ **DONE** | A folder as a document on kitty/sixel terminals: breadcrumbs, a grid of bundled SVG icons (36 kinds) and fast thumbnails (EXIF-embedded thumbnail when it fits, 6000x4000 camera JPEG in 2 ms; else 1/8 DCT scale, restart-banded in parallel (40 ms), progressive AC scans skipped; interlaced PNG first pass; sampled BMP/PNM), explorer-style context menu, Ctrl+P-matcher search, explorer follows navigation; opened at the DA1 fence for `cmedit DIR`. 8 843 tests, 5 PTY scenarios (kitty, sixel, dumb, context menu, explorer reveal) |
| [0048](incomplete/0048-cmedit-mono-font.md) | An original monospace TrueType font ("CMeDit Mono") | asset sub-project | in progress | Mono, Sans and Fine (627 glyphs each, hinted), generated from skeletons by an elliptical pen in `fontgen/` (Python stdlib, own TTF writer, resvg specimen sheets). The editor gained a TrueType hinting interpreter (`FontHint`, matches FreeType on 314/330 system fonts) used for all upright glyphs, and Fine is embedded as the folder view's label face |
| [0049](incomplete/0049-kitty-graphical-text-editing.md) | Optional kitty-based graphical text editing: Full Graphics Mode, Prose View, native `--gui` window | capability | in progress (Phases 1–3 implemented) | Text rows as content-addressed kitty strips (`TextStrip`, `TextOverlay`, z=0), graphical chrome and z=2 popups (`ChromeGfx`), smooth pixel scrolling, text zoom, SGR-Pixels mouse; Prose View (`ProseStrip`); a zero-dependency Wayland/X11 window (`GuiSurface`, `cbits/cmedit_gui.c`); CMeDit Fine/Mono Bold, Italic, Bold Italic. Off in the folder view (plan 0050), which keeps its own kitty/sixel pictures; under `--gui` the folder view draws as cells. |
| [0050](completed/0050-folder-view-flow.md) | Folder view flow | capability | ✅ **DONE** | Section 1, moving files: a global file clipboard (Ctrl+X/C/V, context menus, Edit menu, explorer too; cut tiles dimmed in cells and pictures), pure paste rules in `FileOps` (no move into itself, `-copy` duplicates, Keep Both / Replace / Skip clash dialog with apply-to-all, folders never merged), a cancellable background `JFileOp` run in `FileCopy` (rename, EXDEV copy-then-delete, part-file then rename, Replace via set-aside, progress in items and bytes, partial-failure report), open documents follow moves; drag and drop onto folder tiles, `..`, breadcrumbs and explorer rows with Ctrl to copy and auto-scroll; quitting mid-run stops it cleanly (a Replace in flight puts the original back). 11 new PTY scenarios. Section 3, navigation: folder moves in the nav history (Alt+Left/Right, header `[‹][›]`, mouse buttons 8/9; selection and scroll restored; refreshes and explorer sync add no steps), a Ctrl+L path field with Tab completion and a candidate list, `›` breadcrumb lists of subfolders (graphical on kitty/sixel, Alt+Down), Open Terminal Here and a one-way Follow Terminal Folder (`folder-follow-terminal`; local OSC 7 hosts only, held while the user is mid-gesture), reviewed and fixed (the path and search fields own Ctrl+V/C/X, vanished folders skipped by Back/Forward). 7 new PTY scenarios. Shares one Esc order, hint and quit rule with plan 0051's transfers (folder-view.md, "Esc and quit with background work"). Fixed after the merge: cancelling a large copy froze the editor for 20-25 s (unsafe foreign calls in `unix`/Handles, plus GHC's WriteMode truncate making ext4 flush the part on close); copies, deletes and transfers now use safe calls in `Cmedit.Term` (`RawFile`, `removeFileSafe`, `renamePathSafe`) and never truncate a part; PTY `slow_unlink` (an `LD_PRELOAD` shim slows unlink). Section 4a, Quick Look and document thumbnails: Space (context menu, hint button) previews the selected tile over the grid (`Cmedit.QuickLook` pure, `Cmedit.Preview` loaders as a keyed `JQuickLook` job): pictures at full panel resolution, PDF pages with PgUp/PgDn, DOCX first page, EPUB cover, document/sheet text, highlighted code, folder summaries, icon cards; arrows/wheel step, Enter opens, Esc closes before marks; own kitty ids, sixel damage, tiles occluded. Thumbnails for PDF/DOCX first pages, EPUB covers, ODF/OOXML embedded previews and text mini pages. GC stalls behind a scanned PDF's thumbnail fixed (`Raster.prescale*` yield per row, `PdfImage` `-fno-omit-yields`): 200-PDF folder keys 166 → 22 ms median. 4 new PTY scenarios Section 4b, sorting, details list and totals: per-view order (natural name, date, size, type; ascending/descending; folders first; `folder-sort`, `folder-sort-descending`, `folder-folders-first`) from View, the empty area's menu, Alt+S/Alt+Shift+S and clickable column headers, keeping selection and marks; a details list (Ctrl+1/Ctrl+2, `folder-layout`) that is the same `Grid` with one-row tiles, so every grid gesture works on it; one `stat` per entry in the listing (dates with their own UTC offset); status totals (one file's facts, marked totals, folder counts). 4 new PTY scenarios; the folder view's status drops the date rather than cut a long message (except its own path note). 4a and 4b merged: Quick Look over the details list (↑↓ step a row, headers and rows occluded), Ctrl+1/2 and Alt+S close it and act, the preview follows the selected path through re-sorts and re-lists, no document thumbnails in the list; 2 new PTY scenarios. Section 4 review fixes: the prescale's per-row `yield` (one row per competitor timeslice under contention: a scanned page 0.65 s → 244 s beside one busy thread) replaced by an allocation safe point (`Cmedit.RasterPrescale`; 1.2 s with a competitor, keys still 22 ms median over 200 scans); PDF thumbnails and Quick Look get their own byte, token and page-command budgets (a 400 000-stroke page: thumbnail 3.6 s/491 MB → 81 ms/70 MB, icon); Quick Look's cache and kept PDF parse go with the panel; marked totals maintained (20 000 marked: 158 → 93 ms a key); F10 keeps Quick Look; Alt+Shift+letter = Alt+letter everywhere but the folder view's Alt+Shift+S; ^1/^2 shown only under kitty keys. Section 5, polish: rename and New File/New Folder in place (`Cmedit.InlineEdit`; a field over the tile's label, stem selected, a placeholder tile created only on Enter, taken names refused, never replaced), git status badges (`Cmedit.GitStatus`: a bounded `JGit` run of `git status --porcelain=v1 -z`, keyed by folder and listing generation, re-run on saves and when the index moves; badges composited into the tile pictures on kitty/sixel, letters in cells, ignored tiles dimmed; `folder-git`), the type-ahead text shown in the counts line until a one-second pause. Review fixes after the merges: one Esc predicate for the hints, Esc and the Cancel rows; transfer receive through safe raw calls; a bounded transfer kill at exit; masked opens; `leafCopy` removes only what it created; `removeTreeSafe` reports the real error; Windows long-path normalisation and two error codes; 64-bit offsets in `cbits`; a per-run shim; a deterministic 128 KiB PTY test; pre-filled dialogs keep "first key replaces" after the opening click's release. 6 new PTY scenarios. After the section 5 review: git status hardened against repository-supplied commands (every repository filter switched off on the command line, submodules ignored, no fsmonitor, hooks or index writes; fail closed), inline renames never replace (identity check, `renameat2(RENAME_NOREPLACE)`/`MoveFileExW` in `Cmedit.Term`), unhandled keys and focus changes no longer commit a name, git output mapped as bytes (110k-file repository: 212 → 81 MB peak), process-group kill, worktree index polling. 5 new PTY scenarios. Sections 4 and 5 together: the new item's placeholder sorts by the view's order (name, date, size or type, either way, folders first or not); the name field in the details list is the row's Name column; git badges there are letters beside the icon on every terminal; Space in Quick Look continues a type-ahead; Alt+S and Ctrl+1/2 ignored while a name is typed; 2 new PTY scenarios. Final release review: filter names outside printable ASCII fail closed (a re-encoded `é` had named another filter), git stopped at exit, git's address space capped (1 GiB, `MALLOC_ARENA_MAX=2`), Quick Look's kept PDF private to its jobs, the placeholder uncounted and as cheap per key as a rename (20 000 entries: 120 → 62 ms), Esc ends a type-ahead alone, a mouse layout button without kitty keys, case-only renames between hard links refused; 2 new PTY scenarios |
| [0051](completed/0051-kitty-file-transfer.md) | File transfer over the terminal (kitty OSC 5113): Download to This Computer, Upload Here, drop to upload | capability | ✅ **DONE** (not yet run in a real kitty window) | Gated on XTVERSION kitty ≥ 0.30 (earlier kitty rejects unpadded base64) (a silent terminal never sees OSC 5113); `Cmedit.FileXfer` (bounded codec, path sanitising, dropped-path parsing, streamed zlib) and `Cmedit.XferEngine` (a `JXfer` job: name probing so nothing is overwritten, 4096-byte chunks under a 512 KiB window, exclusive temporary-then-rename uploads checked against the listed size, Esc cancel in the folder view/explorer, quit asks); replies read in bulk by `Input` and routed past the key queue; output written by the event loop between frames. Unit tests against a fake kitty, 10 PTY scenarios (`pty_transfer.py`; `work_both` runs a transfer beside a plan 0050 copy), all passing against kitty's own `file_transmission.py` (master, 0.30.0) too; no real kitty window yet |
| [0052](completed/0052-terminal-panel-pictures-and-kitty-keys.md) | Pictures and the kitty keyboard protocol in the terminal panel | capability | ✅ **DONE** (not yet run in a real kitty/sixel window) | Programs in the panel show kitty graphics and sixel pictures (`VtImage` bounded store, `Sixel` decoder; uploaded/placed or repainted on the real terminal by `termGfxOverlay`, half-blocks otherwise), get the kitty keyboard protocol, SGR-Pixels, OSC 22/12; host answers follow the real terminal. Built on 0.15.0 (left uncommitted), merged after 0047–0051: kitty ids moved to 2.8e9–3.0e9 (they overlapped the text overlay, folder menus, Quick Look and tiles; disjointness tested), no pictures offered in `--gui`. Review fixes: placements scroll while any row is in the region; region scrolls deferred and summed exactly (1024 placements + LF flood 19 s → 0.1 s per MiB); `z` clamped; id 0 deletes nothing; drag pixels clamped. 10275 tests at -O1/-O0 |

Suggested order within the set: `0023` → `0021` (DOCX stage first) → `0022`
→ `0024` after `0011`. `0021`/`0022` share the read-only grid mechanism —
`0021` landed first and built it (`Csv.mkCsvGrid` plus the `edSheets`
read-only wall), along with `Cmedit.Xml` and `Cmedit.Zip`'s member
extraction, so `0022` starts from those.

## Checked and found healthy (do not "fix" these)

Recording the negative results matters as much as the positive ones — each of
these looked like a problem when reading the code and was not one when
measured:

- **Editing cost is independent of file size.** 1 000 keystrokes through
  `update` cost 46 ms on a 400 000-line file and 6 ms on a 1 000-line one —
  and that difference is `Seq`'s O(log n), not a scan. The modified-flag
  comparison (`bufModified`) short-circuits on `bufChars` as designed.
- **`HlCache` sync is not O(file) per edit in practice.** `update +
  refreshHighlight` costs the same as `update` alone at every file size
  measured, up to 400 000 lines.
- **Word wrap is not a slow path.** Same content, wrap on vs off, over
  keystrokes and page-downs: within ~20% either way, and *faster* with wrap on
  for long lines (fewer buffer lines are visible). The `ensureVisibleWrap`
  backward-walk design holds up.
- **The frame diff is efficient on the wire.** ~400 bytes emitted per
  keystroke frame, ~300 for plain text. The scroll/REP/diff machinery is doing
  its job; the cost is in *building* the frame, not sending it.
- **Search snippets and definition snippets already `T.copy`.** The two places
  that needed slice detaching have it, with a comment explaining why —
  which is how `0014` was identified.
- **The regex engine is fast.** The from-scratch Thompson-NFA/Pike-VM matches a
  49 MB corpus in 16–35 ms — *faster* than the literal path. No change wanted.
  (The literal case-insensitive path is the slow one — `0019`, and it is a
  micro-optimisation, not a bottleneck.)
- **The search walker's structure is sound.** Bounded `TBQueue`, ≤4 grep
  workers, per-file and global caps, binary sniffing before the bulk read: the
  aggregate throughput is ~1 GB/s. The generation counter correctly discards
  superseded results (what it does *not* do is stop the work — `0010`).
- **The explorer tree is lazy in the right way.** `Br.visibleRows` flattens the
  whole expanded tree, but the renderer's `take vh (drop brTop …)` means only
  the visible slice is ever forced: frame cost is identical with 200 and with
  20 000 entries expanded (4.7 ms either way).
- **Nursery size and parallel GC are not levers here.** 4 MB to 32 MB, serial
  vs parallel, all within noise on the realistic typing workload (`0007` §2).
  An earlier contrary result came from a benchmark dominated by the lexer bug —
  a useful reminder to fix algorithms before tuning runtimes. (The *other* RTS
  question, returning memory to the OS, turned out to matter a great deal —
  `0007` §2b.)
- **The pixel-placement encoders are good.** The hand-rolled sixel encoder is
  2.8 ms and 542 KiB per 800×600 placement — faster *and* 4.6× more compact
  than the kitty base64 payload. Neither is the animation bottleneck (that is
  `scaleRGBA` — `0018`).
- **Startup is quick.** Measured on the real binary through a PTY:
  time-to-first-frame is 60 ms with no file, 404 ms for a 49 MB text file
  (163 MB RSS, stable), 735 ms for a 603 KiB JPEG (that one is `0018`).
- **`runToolCapture` does not leak processes or fds.** `withCreateProcess`
  reaps on every path including timeout; the stdin/stderr helper threads are
  the right design. (The *number of concurrent* runs is the problem — `0004`.)

## Suggested sequence

1. **`0001` + `0002` + `0014` + `0007` §2b** — one to two days for all four, all
   confirmed defects, none changing an interface. `0007` §2b (one
   `performMajorGC` after 30 s idle) is a handful of lines and is what stops any
   transient spike becoming permanent, so it belongs with the leak fixes rather
   than with the RTS tuning it sits next to.
2. **`0020`** — two hours, and it is what stops the three recurring idioms
   behind five of these seven defects from recurring again.
3. **`0005`** — the soak harness, so step 1 is *proven* rather than asserted,
   and every later change has a baseline.
4. **`0013` + `0016` + `0017`** — confirmed, a day or two each, each touching one
   module. They need their test matrices written first (the save round-trip, the
   `csvWidths` invariant, the paste-parser boundary cases), which is why they are
   not in step 1.
5. **`0004` + `0010`** — the resource-supervision pair; they share the
   cancellation machinery and are best done together.
6. **`0003`** — the biggest remaining latency/allocation win, staged.
7. **`0006`** (+ the rest of `0007`) — instrument the session, then revisit any
   remaining tuning with evidence rather than intuition.
8. **`0008`**, then **`0009`** only if the soak says undo memory still matters.
   **`0018`** and **`0019`** are independent and can be picked up at any point.
9. **`0011` / `0012` / `0015`** — capability work, independent of all the above.
   `0015` is the one that also pays back as performance (F12 currently reads the
   whole workspace on every press).

## Principles these plans try to honour

- **Measure before proposing.** Two of the ideas that looked obvious from
  reading the code (an O(n)-per-keystroke modified-flag comparison; an
  O(n)-per-edit highlight-cache sync) turned out to be false when measured, and
  are not in this directory. Two others turned out to be worse than they
  looked.
- **Keep the architecture.** No new dependencies (boot libraries only), no TUI
  framework, pure core / thin IO shell, effects as `Effect` constructors, no
  new import cycles. Every plan states where its code goes in the existing
  layering.
- **Fail gracefully.** Nothing here may regress a dumb terminal, and nothing
  may make data loss more likely.
- **Bound everything.** Any structure that grows with session length needs a
  *structural* bound, not a promise of one — that is the lesson of `0001` and
  it is worth applying to anything added later.
