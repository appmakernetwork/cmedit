# Memory and responsiveness in a running editor

The PDF investigation exposed a broader problem. After a document closed,
the editor could still have megabytes of free heap pages resident in RAM.
Some tasks also kept obsolete editor state or built temporary copies large
enough to abort an operation. Those problems require different fixes.

The [method](method.md) explains the controls, disposable directories,
fixture generation and output checks. The original PDF-fix executable
starts with SHA-256 `97f651668eb1`. It is the baseline for the additional
work described here. A third build switches off the earlier allocator
change while keeping the same PDF decoder and filter.

## Findings

In the [four-CPU study](artwork.json.gz) the biggest gains were in
text, CSV and editor actions. The previous PDF fix had already brought
most image formats close to their current idle memory. See the
[interactive results](comparison.html) or the [per-file medians](medians.csv).
The study checked 4,356 opens and closes. Each ordinary case had six
sessions per build, with four opens per session.

| Workload | Idle anonymous MiB, earlier → updated | Peak RSS MiB, earlier → updated |
| --- | ---: | ---: |
| 432,000-row CSV | 17.07 → 1.06 | 44.86 → 39.21 |
| Ten-column CSV | 11.84 → 0.95 | 26.72 → 24.88 |
| Short-line text | 16.94 → 1.04 | 24.93 → 25.63 |
| 8 MiB log | 9.59 → 1.04 | 17.58 → 18.30 |
| EPUB | 5.50 → 1.87 | 15.45 → 15.83 |
| 30,000-file ZIP | 3.35 → 1.14 | 15.89 → 16.59 |
| JPEG | 1.33 → 1.33 | 17.94 → 17.41 |
| Photo PNG | 0.99 → 1.00 | 17.67 → 16.92 |
| Animated GIF, raw Kitty | 0.89 → 0.95 | 59.39 → 39.02 |
| Noisy PPM, Sixel | 2.00 → 1.99 | 60.17 → 50.33 |

Replacing the entire 8 MiB log reduced peak RSS from 137.12 to
25.81 MiB. Replace All fell from 129.09 to 25.71 MiB. Undo restored
the original text. Typing after undoing a large paste discarded Redo
and left 1.04 MiB of anonymous memory, down from 8.90 MiB. Dismissing
an 18,000-entry picker left 1.35 MiB, down from 7.42 MiB.

**Speed was mixed.** Across 41 cases, the median of the per-case
percentage changes was 1.0% faster for the first open, 1.1% slower
for all opens and 3.0% more editor CPU per open and close. The ZIP
took 43.36 ms versus 36.25 ms, slower in all six paired rounds.
The 432,000-row CSV took 83.29 ms versus 98.86 ms. Background load
varied substantially. These timings are unsuitable for a general
speed claim. The [OpenSSH run](artwork-ssh.json.gz) matched all 64
displays at 10 Mbit/s and 40 ms round-trip latency. The JPEG took
807 ms versus 812 ms and the PNG took 766 ms versus 763 ms.

## What happens after hundreds of opens

The [long run](longevity.json.gz) used six Linux processes. Each kept
one memo open for 64 laps. The silent terminal rotated through ten
files per lap. The graphical one used sixteen, including a large log,
CSV, ODS, ZIP, source code, EPUB, JPEG, WebP, animation, SVG, PDF,
BMP and PNG. Each frame matched its reference. The harness took an
idle sample 50 ms after the memo reappeared following each close.

| Terminal | Build and limit | Closes | Highest idle anonymous | Final anonymous | Highest idle RSS | Final RSS |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Silent | PDF follow-up | 640 | 18.04 | 2.57 | 27.25 | 11.79 |
| Silent | Updated | 640 | 2.49 | 2.38 | 11.93 | 11.82 |
| Silent | Updated, 64 MiB | 640 | 2.01 | 1.98 | 11.41 | 11.39 |
| Kitty | PDF follow-up | 1,024 | 19.39 | 3.67 | 29.89 | 14.17 |
| Kitty | Updated | 1,024 | 4.04 | 3.69 | 14.63 | 14.27 |
| Kitty | Updated, 64 MiB | 1,024 | 3.45 | 3.23 | 13.79 | 13.57 |

Memory columns are in MiB. The earlier editor repeatedly left the most
memory resident after the CSV, then released much of it during later
opens. Comparing only the last sample misses this effect. The last
unrestricted graphical readings were nearly identical, even slightly
higher on the updated build. Each row here is one long-lived process
and the same filenames recur.

The editor uses more memory while displaying the file. In the capped
graphical run, the reported peak RSS was 53.97 MiB. Peak address space
came within 48 KiB of the 64 MiB limit while opening the large PNG.
The [method](method.md#memory-accounting) explains why the two measurements
differ. This is a stress case with little room for other open documents.

## What was still in memory

A small memo stayed open throughout each session. A document-only
[allocation probe](../../../examples/format_memory.rs) counted bytes
requested on a single thread. For each file, it warmed up once and then
opened and dropped the document three times. The before and updated
builds agreed on the document shapes. The net count after every drop
was zero. The PTY measurement answers a different question. It includes
allocator pages, worker stacks, terminal buffers, search state and the
memo still held by the running editor.

Three mechanisms mattered.

* **Allocator pages.** An editor process can retain free pages while its
  workers and their heaps exist. The PDF policy already helped several
  raster and spreadsheet files. Small allocations from text and archive
  readers could still keep large areas resident. CMeDit now groups large
  file reads into independently releasable blocks. On 64-bit glibc it
  also adapts the treatment of small allocations. See the
  [settings and controls](method.md).
* **Editor state.** Discarding a tab, throwing away Redo or dismissing a
  large list can release a lot of data. The editor coalesces these events
  and asks glibc for unused pages after repaint. A tab switch does not
  retire the tab. A switch followed by a close in the same input batch
  still counts. An unsuccessful open or cancellation can drop the last
  reference on the loader thread, so that path also requests cleanup.
  Large search drafts and spare screen grids have separate retention
  limits. Undo, Redo and the current clipboard still own their useful data.
* **Temporary copies.** A large peak can make an operation fail even when
  little memory remains after close. The CSV index stores short records
  inline. ZIP directory construction avoids doubling the whole array for
  a few implicit directories. GIF input streams from the file. The editor
  can upload frames one at a time, compress large pictures in bands, and
  send Sixel output in batches. These changes preserve the decoded frames.
  Some large operations still require the whole image or document.

## What happens near a limit

A Linux address-space limit counts the reserved ranges for worker stacks,
including pages that the program has never touched. CMeDit reserves
smaller stacks for bounded image row helpers and keeps the normal stack
for recursive decoders and file loaders.
It checks headroom before committing a large editable text buffer on
Linux under a small address-space limit.

The [file checks](limits.csv) opened the 32 ordinary cases once under
each of two limits. On both runs, the earlier editor aborted while
allocating the table index for a 432,000-row CSV, an animation frame
for a 24-frame GIF or a 40 MiB pixel array for one of four rasters.
The updated build kept every previous success and opened a second file
in all 64 processes. Median anonymous memory after the second close was
920 KiB. The maximum was 1,892 KiB.

| Limit | Build | Matched unrestricted display | CSV as text | Warning without opening | Allocation abort |
| --- | --- | ---: | ---: | ---: | ---: |
| 40 MiB | PDF follow-up | 26 | 0 | 0 | 6 |
| 40 MiB | Updated | 26 | 1 | 5 | 0 |
| 48 MiB | PDF follow-up | 26 | 0 | 0 | 6 |
| 48 MiB | Updated | 28 | 0 | 4 | 0 |

At 48 MiB the CSV opened as a table. The GIF used 47.60 MiB of peak
address space and 39.48 MiB of peak RSS. Its 24 frames matched the
unrestricted display. The four rasters were a PNG, two BMPs and a PPM.
The [method](method.md#low-memory-file-opens) explains the checks and
the allocation sizes in the CSV.

The separate interactive tests cover recovery, edits and fallback.

* A 48 MiB log opened in the read-only pager at a 40 MiB limit. With
  paging disabled the editor reported an error and left the memo usable.
  A 900,000-row CSV that could not fit its table index stayed editable
  as text, with a visible warning.
* At 40 MiB, a 12 MiB bracketed paste succeeded and survived Undo and
  Redo. A paste too large to receive left the selection intact. Embedded
  command bytes in the discarded input had no effect. A failed Cut and
  Copy of a 16 MiB selection left the document and previous clipboard
  intact. A replacement over 1 MiB is used for one command only.
* With journalling enabled, a 12 MiB paste was checkpointed before
  SIGTERM. The restarted editor recovered the draft under a 40 MiB
  address-space limit and saved the exact expected file. A separate
  48 MiB journal was left intact for a later recovery.
* A 40 MiB RGBA raster could not fit alongside the editor under the same
  40 MiB limit. A second file opened normally after the error. Under
  64 MiB the same raster displayed twice, each time after an 8 MiB log
  had been opened and closed in that process.

The optional cancellation test interrupts the GIF and CSV readers after
at least 6 MiB of additional anonymous memory is resident. A new text
file must open and close immediately afterward. The old worker must
never replace the new file or the memo.

These are specific regression cases. A different file, terminal geometry,
allocator, machine or set of open tabs can change the limit. The
address-space checks cannot predict every allocation or prevent the
kernel from killing a process under system-wide memory pressure.

## ZIP listings on small hosts

The [archive run](archives.csv) targeted the limits of the directory
reader. It used 16 generated archives and 96 combinations of file and
address-space limit. The earlier editor opened 26 listings and aborted
on allocation failures in 70 cases. The updated editor kept all 26
successes and opened another 25. It reported insufficient memory in the
remaining 45 cases. All 96 updated processes went on to open and close a
second file. Median anonymous memory at that point was 990 KiB, with a
maximum of 1,100 KiB. These deliberately difficult inputs measure failure
handling. The counts do not estimate failure rates for typical archives.

| Archive | Process limit | Peak address space | Peak RSS | Outcome |
| --- | ---: | ---: | ---: | --- |
| 30,000 files under inferred folders | 24 MiB | 23.99 MiB | 16.14 MiB | Opened |
| 50,000 long names | 28 MiB | 27.93 MiB | 19.11 MiB | Memory warning |
| 60,000 Unicode names | 32 MiB | 29.48 MiB | 21.61 MiB | Opened |
| 30,000 files with one very wide name | 52 MiB | 51.75 MiB | 43.82 MiB | Opened |
| 150,000 files under inferred folders | 56 MiB | 52.90 MiB | 44.93 MiB | Opened |
| 48,000 long uppercase Greek names | 80 MiB | 72.54 MiB | 64.22 MiB | Opened |

The 24 MiB case left only 12 KiB of virtual headroom on this build.
A small change in executable size can move that boundary. The wide-name
case is especially useful because column padding makes the listing much
larger than the archive. The reader now sorts the directory before
allocating its output, walks the ordered links without a second list of
pending rows and releases the listing string as it builds the editor
buffer. The [method](method.md#zip-directory-limits) explains how to
rerun just these cases.

## Regression coverage and remaining differences

The Linux checks used the release build, fresh homes and real
pseudo-terminals. The suite exercised a silent terminal, simulated
Kitty and Sixel replies, Undo, Redo, interrupted file operations, a
restart after SIGTERM and 16 cancellations of active CSV and GIF
workers. After each cancellation a second file opened and closed
without a late result replacing the memo.

* `make verify parity-extended` passed. The debug and release test suites
  each reported 934 passed and 13 ignored. The extended reference
  checks included 960,326 editor and clipboard transitions, 194,170
  viewport and editing states, and 509 ZIPs with 2,200,379 matching
  listing bytes. Of 10,032 CSV and TSV sessions, 252 stopped at the
  known difference where Undo restores a short row exactly.
* `make pty-jpeg jpeg-parity` checked 141 JPEG files at four scales
  and raw output, plus 17 strip decodes at four scales. The PNG suite
  matched 356 RGBA hashes on one and multiple cores. All 139 JPEG XL
  fixtures were within tolerance. Of those, 133 exactly matched Haskell
  and 99 exactly matched `djxl`. JPEG XL reference tools were used only
  to generate and check test inputs.
* `make verify-rendering` checked 2,404 SVG icons. Of those, 2,401 were
  within 1% of the Haskell reference and three differences passed
  independent checks. All 69 PDF image planes were within two channel
  levels of Haskell. The Poppler comparison passed 64 of 66, with
  known differences for calibrated grayscale and 16-bit RGB. See the
  [rendering notes](../../parity/rendering.md) for the separate font
  metric differences and the limits of these comparisons.
* `make fuzz FUZZ_START=5401` completed 105,600 format mutations,
  including 15,000 PDF cases, 400 editor sessions of 500 steps each,
  and 40,000 text cases. `make image-fuzz` ran 26,400 image mutations
  with overflow checks. Invalid inputs can be rejected.
* The Windows GNU target passed `make windows-check`. The measurements
  cover Linux with glibc. They do not establish memory behaviour on
  native Windows, macOS or musl, or latency on a physical terminal.
