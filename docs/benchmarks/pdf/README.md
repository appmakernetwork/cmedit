# PDF opening, rendering and memory

[Interactive results](comparison.html) · [Per-file medians](medians.csv) ·
[Method and reproduction](method.md) · [Inputs and environment](inputs.json)

This test compares CMeDit with build `b67ebba` on 24 first pages. It
measures how long a terminal user waits for the first complete picture,
how much CPU the editor uses and its peak resident memory. A separate
test renders the same pages to RGB files with CMeDit and Poppler.
All editor and document code still builds offline with the Rust standard
library.

The [tab-close follow-up](#memory-after-closing) tests the Linux
allocator change and a subsequent grayscale scan optimization against
the exact editor measured here. The original local opening, OpenSSH
and rendering tables retain their original builds and samples.

**For release notes** · In a Linux test at 120 × 40 cells, CMeDit
displayed all 24 test PDFs under a 40 MiB process address-space limit
with exactly the same first-page pixels as the unrestricted build.
On one CPU the three synthetic scans opened in 25% less time and used
61% less peak resident memory by median per-file change. Across the
17 pages outside the scan and large-font groups, opening time
fell by 3.8% and peak resident memory was essentially unchanged.

## The 40 MiB regression

The [original size sweep](reproduction.json) used eleven characters
from a large Noto Serif CJK collection. The earlier build read the entire
collection. At 120 × 40 cells it then aborted on a 2,102,784-byte
allocation for the 888 × 592 canvas. At 80 × 24 and 96 × 30 it returned
a different image from its unrestricted run. The updated viewer matches
the unrestricted picture at all three sizes.

* A large substitute font can now use just the outlines referenced by
  the current page. The prediction follows form resources and Unicode
  mappings. It stops at 4,096 distinct characters. A missed outline
  causes one retry with full fonts. Embedded fonts follow the previous
  path.
* The decoder streams large, plain 8-bit Flate scans through bounded
  bands, retains opaque gray or RGB samples compactly and preserves any
  fractional alpha. It still checks the checksum before publishing the
  image. Masks, predictors and unusual filter combinations go through
  the existing general decoder.
* An isolated clip covering a white page can draw in the destination
  and reconstruct the white backdrop. That leaves space for the filter
  taps around a zoomed image. A failed canvas reservation returns an
  error or partial-render warning. The resampling workers reserve
  smaller stacks.

## Local terminal results

The [one-CPU](pty-1.json.gz) and [four-CPU](pty-4.json.gz) runs use
fresh processes on a warm filesystem cache. Each pair used the same
document and viewport. The three scans and four CJK
pages are synthetic stress tests. The other 17 pages include ten project
fixtures, four installed documents, two dense text pages and a drawing
of rectangles. These groups are not a forecast of real-world file mix.

| Median per-file reduction | First frame | CPU time | Peak RSS |
| --- | ---: | ---: | ---: |
| 17 other pages, one CPU | 3.8% | 5.8% | 0.0% |
| 17 other pages, four CPUs | 4.6% | 6.3% | 1.0% |
| Three scans, one CPU | 25.4% | 27.6% | 61.4% |
| Three scans, four CPUs | 26.2% | 26.9% | 61.9% |
| Four large-font pages, one CPU | 41.0% | 48.3% | 57.0% |
| Four large-font pages, four CPUs | 44.2% | 46.8% | 57.3% |

Treat the small differences in peak RSS on the 17 other pages as
essentially unchanged. Each local timing is a median of 18 observations.
Ten of 24 pages met the consistent improvement criterion for time to the
first frame on each CPU configuration. No page met the corresponding
regression criterion for terminal elapsed time, CPU time or peak RSS.

| One CPU, 120 × 40 | Earlier frame | Updated frame | Earlier peak RSS | Updated peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Noto Serif CJK | 19.09 ms | 10.45 ms | 38.00 MiB | 14.79 MiB |
| Both CJK families | 27.40 ms | 13.11 ms | 56.80 MiB | 17.14 MiB |
| Grayscale scan | 159.51 ms | 89.50 ms | 52.20 MiB | 20.15 MiB |
| RGB inset | 59.12 ms | 50.66 ms | 46.37 MiB | 12.92 MiB |
| RGB spread | 68.20 ms | 50.86 ms | 39.92 MiB | 26.25 MiB |

## Correctness under memory pressure

At 120 × 40 cells the updated build delivered the exact uncapped
picture in **144 of 144** limited launches. The previous build did so
in 114 of 144. Each of the 24 inputs had three launches with one CPU
and another three with four CPUs. The five recovered inputs were Noto
Serif, the page using both Noto faces and all three scans. Twelve
additional limited launches of Noto Serif at the two smaller grids
also matched. See the [one-CPU](limits-1.json.gz) and
[four-CPU](limits-4.json.gz) outcomes. The limit is on virtual address
space. Peak RSS in the timing tables was measured separately in
uncapped processes.

The [interactive zoom runs](zoom.json.gz) used default settings on
eight documents. Each received two zoom-in commands and a reset.
The earlier build gave an empty frame at the second zoom on the
grayscale scan and at both zooms on the RGB spread, even uncapped.
The updated frames were nonempty, matched the earlier rendering wherever
it had drawn content, and matched each other with and without the 40 MiB
limit. The reset restored the initial frame. A separate regression test
compares a zoomed, clipped scan against the same picture drawn directly.

The [page-turn check](navigation.json.gz) stepped from page 1 to page
19 of the MIME specification and back with Page Down and Page Up.
All 37 complete frames matched across the earlier build, the updated
build and the updated build under the 40 MiB cap on four CPUs.

## Memory after closing

**Median resident memory after 48 PDF closes fell from 28.4 to
12.1 MiB, a 57% reduction.** The [follow-up run](retention.json.gz)
compares the PDF study editor, the same editor with the glibc change
alone, and the final build with a faster grayscale filter. Each setting
ran six sessions on four CPUs. All 1,728 opens produced the expected
pixels. The table shows medians across sessions. Anonymous memory
excludes file-backed pages such as the executable and shared libraries.

| Editor and address-space limit | Peak RSS | Final RSS | Final anonymous | Mean reopen | CPU per cycle |
| --- | ---: | ---: | ---: | ---: | ---: |
| PDF study, unrestricted | 31.27 MiB | 28.39 MiB | 18.07 MiB | 20.60 ms | 32.31 ms |
| Allocator only, unrestricted | 27.58 MiB | 12.08 MiB | 1.90 MiB | 21.85 ms | 34.08 ms |
| Final, unrestricted | 27.80 MiB | 12.12 MiB | 1.91 MiB | 20.99 ms | 32.29 ms |
| PDF study, 40 MiB | 27.55 MiB | 11.83 MiB | 1.59 MiB | 20.87 ms | 33.06 ms |
| Allocator only, 40 MiB | 27.46 MiB | 11.67 MiB | 1.60 MiB | 21.48 ms | 33.62 ms |
| Final, 40 MiB | 27.47 MiB | 11.71 MiB | 1.60 MiB | 21.24 ms | 32.41 ms |

Returning pages has a cost when opening the next file. In unrestricted
sessions the final build averaged 0.39 ms longer per opening with
similar CPU per cycle. Reopening the page using both CJK families took
5.35 ms in the study build and 6.55 ms in the final build, taking the
median of each session's median. All six sessions showed a slowdown on
that page. At 40 MiB all three editors already used a fixed threshold.

In 2,592 separate fresh launches across 24 PDFs, the median per-file
change in time to the first frame was 0.7% slower on both one and four
CPUs for the final build against the study editor. On the grayscale
scan, opening improved from 90.05 to 82.97 ms on one CPU and from
48.00 to 44.33 ms on four. No page met the study's consistent
regression criterion for fresh elapsed time, CPU or peak RSS. All 468
limited launches matched the reference frames, as did the zoom checks.
See the [method](method.md#allocator-follow-up) for build identities and
timing boundaries.

A [longer session](stability.json.gz) cycled through 60 distinct filenames
in one unrestricted editor. RSS was 12.30 MiB after 300 closes and
12.34 MiB after 1,020 closes. The final reading included 2.07 MiB of
anonymous pages. Of the 340 MiB of virtual address space, about 318 MiB
was reserved with no access and **zero resident pages**. Linux can still
show these reservations in the virtual size column after RSS falls.
With the 40 MiB address-space limit, the final build in the six-session
comparison used 20.62 MiB of virtual space after closing.

In a separate instrumented replay, each of the last 720 closes had
exactly the same number of live Rust allocations and requested bytes
as the corresponding close 60 files earlier. Closes 300 and 1,020 both
had 2,017 live allocations totalling 798,391 bytes. The small change in
RSS did not track any growth in live Rust allocations in this workload.

### The original observation

The [original repeated opens](reopen.json.gz) used one editor per configuration
and 48 cycles of opening a PDF, checking the frame and returning to a
text memo. Both unrestricted builds completed every cycle. The updated
build also completed all 48 with a 40 MiB address-space limit.

| Four CPUs | Peak RSS | RSS after final close |
| --- | ---: | ---: |
| Earlier, unrestricted | 76.93 MiB | 14.12 MiB |
| Updated, unrestricted | 31.12 MiB | 28.12 MiB |
| Updated, 40 MiB limit | 27.41 MiB | 11.73 MiB |

A [diagnostic check](allocator.json.gz) used 24 opens per unrestricted
process with the updated build. Final RSS was 26.80 MiB with the host's
default glibc settings, 11.98 MiB with a fixed 128 KiB mapping threshold,
11.89 MiB with one allocation arena and 11.64 MiB with both.

### Why the pages stayed resident

In a [separate instrumented run](heap.json.gz) the editor called `malloc_trim(0)` after
all 24 closes. After the last close, Rust still owned 789,243 bytes of
heap allocations. The two large live buffers were both 230,400 bytes,
the size of a 120 × 40 terminal grid in this build. Meanwhile glibc
reported **17.63 MiB free inside the heaps**, including about 17.34 MiB
at the ends of worker heaps. Free space in an allocator can still count
toward the process's resident memory.

The older `b67ebba` renderer reached a higher peak but placed its free
space differently. In the same 24-close diagnostic, it also had about
0.75 MiB of live Rust allocations. Only 2.00 MiB of its free space was
at worker heap ends. Another 46.58 MiB was in free blocks whose interior
pages glibc could discard. Those blocks still count as free heap space
after their physical pages have been returned.

The RGB spread alone reproduces the jump on its second open. Freeing
the first 12,960,000-byte scan released a 12,963,840-byte mapping and
raised glibc's [mapping and trimming thresholds](https://github.com/bminor/glibc/blob/release/2.41/master/malloc/malloc.c#L3148-L3157).
The next scan went into a worker heap. The new trim threshold was
twice the mapping size, about 24.7 MiB. When that tab closed, the
free space at the [end of the worker heap](https://github.com/bminor/glibc/blob/release/2.41/master/malloc/arena.c#L542-L545)
was too small to trigger an automatic release. The explicit
[trim operation](https://github.com/bminor/glibc/blob/release/2.41/master/malloc/malloc.c#L4779-L4828)
can release pages inside free blocks, but only shrinks the end of the
main heap directly. Repeating the diagnostic with the mapping threshold
held at 32 MiB and changing just the trim threshold from 64 MiB to
128 KiB reduced final RSS from 26.80 to 11.87 MiB.

Interactive Linux builds using glibc now keep the
[initial 128 KiB mapping threshold](https://sourceware.org/glibc/manual/2.41/html_node/Malloc-Tunable-Parameters.html).
This lets glibc return large mappings on free while retaining parallel
arenas. Reopening the spread three times now released a 12,963,840-byte
mapping on each close. In the mixed run Rust still owned 789,243 bytes after
closing, and glibc reported 0.92 MiB free in its heaps. The existing
single-arena policy still applies at address-space limits of 256 MiB
or less. Explicit arena, mapping, trim and top-pad settings take
precedence. Unrestricted conversions and control clients keep their
usual allocator defaults.

## OpenSSH

The [eight-document OpenSSH test](ssh.json.gz) used eight rounds per
document and four logical CPUs. The authenticated local link was
shaped to 10 Mbit/s and 40 ms round trip. The editor used 20.6%
less CPU time and 47.8% less peak RSS
by median per-file change. Median per-file elapsed time was
0.1% higher. The amount of terminal data was the same for each build.
At this link speed the memory gain is much clearer than the timing
difference. Each document also matched its local frame in a separate
40 MiB SSH run.

| Over SSH | Earlier frame | Updated frame | Earlier CPU | Updated CPU | Earlier RSS | Updated RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Noto Serif | 131.06 ms | 132.21 ms | 16.95 ms | 8.87 ms | 37.81 MiB | 14.54 MiB |
| Both CJK fonts | 142.93 ms | 141.88 ms | 25.45 ms | 10.91 ms | 56.64 MiB | 16.97 MiB |
| Grayscale | 394.50 ms | 391.25 ms | 154.83 ms | 83.59 ms | 52.21 MiB | 20.05 MiB |
| RGB inset | 922.52 ms | 920.92 ms | 54.07 ms | 46.86 ms | 46.21 MiB | 12.74 MiB |
| RGB spread | 450.00 ms | 448.99 ms | 64.57 ms | 46.55 ms | 39.57 MiB | 26.10 MiB |

## Poppler comparison

The [one-CPU](ppm-1.json.gz) and [four-CPU](ppm-4.json.gz) runs timed
the complete first page to an uncompressed RGB PPM file at 144 dpi.
The command used Poppler's `pdftoppm` 25.03.0. The editor does additional
work to interact with a terminal, so these times should only be used
for a file-rendering comparison.

| Median per-file reduction against pdftoppm | Elapsed time | CPU time | Peak RSS |
| --- | ---: | ---: | ---: |
| Four installed documents, one CPU | 49.3% | 49.3% | 37.4% |
| Four installed documents, four CPUs | 49.9% | 48.1% | 37.6% |
| All 24, one CPU | 67.0% | 67.2% | 65.0% |
| All 24, four CPUs | 66.9% | 66.9% | 65.2% |

The installed documents were the shared-mime-info specification, CUPS
print test and English and Russian CUPS forms. Between 0.21% and 2.32%
of their pixels differed by more than 38 levels in at least one RGB
channel. Among the synthetic pages, the greatest differences were on
fine-lined scans and substituted Latin text. Poppler reported diagnostics
on seven fixtures, including the four unembedded Identity-H font cases.
The [input report](inputs.json) lists the diagnostics and error scores
for every document. Excluding all seven leaves 17 inputs with a median
four-CPU time reduction of 58.1% and a 49.4% reduction in peak RSS.

The grayscale scan is a counterexample to a general speed claim.
On one CPU it took CMeDit 136.97 ms and Poppler 88.31 ms. At four CPUs
the figures were 84.39 ms and 88.03 ms. On the RGB spread the four-CPU
peak was 20.50 MiB for CMeDit and 20.34 MiB for Poppler.

## Display quality

The [full-page checks](checks.json.gz) compare 42 pages at both 72 and
144 dpi. This includes all 19 pages of the installed MIME specification.
All 84 RGBA outputs were byte-for-byte identical to the previous build
with no rendering warnings. An independent check compares each scan
with the exact area average of its original samples, rounded once.
These numbers are mean absolute RGB channel errors on a 0–255 scale.

| Synthetic scan | CMeDit | pdftoppm | pdftocairo |
| --- | ---: | ---: | ---: |
| Grayscale | 1.340 | 29.284 | 0.063 |
| RGB inset | 2.846 | 10.656 | 16.628 |
| RGB spread | 0.015 | 28.560 | 0.066 |

The lines and bars in the scans were designed to expose resampling
differences. No CMeDit pixel on these scans differs from the one-step
average by more than 38 levels in any channel. The page reader can
reduce an image twice, first for the retained page and then to match
the viewport. An exact one-step box average is a useful reference for
these patterns. Other interpolation methods can be valid.

The [separate scan benchmark](haskell.json) also compared CMeDit with
the Haskell reference at 144 dpi. All three outputs matched every RGBA
byte. On four CPUs, the grayscale scan used 19.36 MiB peak RSS in the
updated Rust adapter, 46.61 MiB in the earlier Rust adapter and
372.34 MiB in the Haskell adapter.

The [project rendering checks](../../parity/rendering.md) kept all 13
PDF fixtures within the Haskell tolerance. Patterns had the largest
share of pixels above threshold at 0.133%. Selection checks covered
42 pages, 2,561 selectable glyphs and 474 copy and highlight
comparisons. Extracted
images met the channel tolerance on 69 of 69 comparisons with Haskell
and 64 of 66 with Poppler. The known calibrated-gray and 16-bit RGB
differences remain. Unsupported JPEG 2000 and JBIG2 streams can still
show placeholders. These tests do not cover every PDF producer or
physical terminal.
