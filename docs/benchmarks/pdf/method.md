# Reproducing the PDF display checks

Run this on an otherwise idle Linux host with a checkout of CMeDit's
Haskell reference at `1e53628`. The input generator reads the reference
fixtures without modifying them. From the Rust checkout, run

```sh
REFERENCE=../cmedit-haskell bash tools/pdf_display/run.sh \
  /tmp/cmedit-pdf-results --cpus 2,3,4,5 --rounds 18 --ssh-rounds 8
```

Choose a new output directory and four available logical CPUs on different
physical cores. The first CPU is also used for the single-CPU runs.
The driver creates a disposable home, document directory, configuration,
cache, state and runtime directories. It builds the earlier source from
a Git archive of `b67ebbaf40eb3278d277ed06481765ddcec4654b` and the
current working tree with Cargo offline, locked and optimized. Each child
gets a separate working directory. Tests and builds finish before timing
begins. No two timing trials run concurrently.

The measurements use the Rust standard library, a C compiler, Python,
NumPy, Pillow, Poppler tools, DejaVu Sans and the Noto Sans and Serif CJK
collections. Four additional installed documents come from shared-mime-info
and CUPS. The script skips these if absent. Check the [input and program
hashes](inputs.json) before comparing a rerun. The SSH test needs OpenSSH
client and server binaries, `bwrap`, and permission for an ordinary user
to create an isolated network namespace. Omit `--ssh-rounds` to skip it.
No SSH server listens for connections. The harness creates its own keys,
uses an isolated local account and never contacts a remote host.

## What each clock includes

* **Terminal display** starts immediately before launching the PTY child
  and ends at the end-of-frame marker following the first complete Kitty
  picture. The grid is 120 × 40 with 8 × 16 pixel cells. The terminal
  acknowledges Kitty and zlib. The configuration selects page view and
  fits one page. The clock stops before verifying the upload. It excludes
  the physical terminal's decoding and painting time.
* **OpenSSH** uses the same document and viewport. The clock starts with
  command submission on an authenticated session. The relay shapes the
  encrypted traffic to 10 Mbit/s and 40 ms round trip with SSH compression
  off. This measures the effects of the link, editor and transport together.
  Process CPU and memory exclude the SSH client, relay and server.
* **Page rendering** measures a new process from fork through exit,
  including input, page construction, drawing, RGB conversion and writing
  an uncompressed PPM file. The [small Rust adapter](../../../tools/pdf_display/raster.rs)
  and Poppler's `pdftoppm -f 1 -l 1 -singlefile -cropbox -r 144` each
  produce the complete first page. This measures rendering to a file.
  It cannot establish how quickly a particular PDF viewer displays a page.

The [launcher](../../../tools/decoder_rss.c) reads combined user and kernel
CPU time and process peak resident set size with Linux `wait4`. The
editor is allowed to exit normally after the frame. CPU time can exceed
elapsed time when helper threads run. The separate [40 MiB launcher](../../../tools/picture_bench/limited.c)
sets and verifies both the hard and soft `RLIMIT_AS` before forking the
editor. This limits a process's virtual address space, including shared
libraries and thread stack reservations. A VM with 40 MiB of total RAM
has additional demands from the kernel and other services.

## Samples and validation

Each fresh process sees a warm filesystem cache. A preflight checks the
entire decompressed RGBA frame and the complete PPM output of each
CMeDit build. Blank output, changed files, warnings from CMeDit's
renderer, skipped layers and missing transfers fail the run. Each timed
result must match its own preflight hash. Poppler's output, diagnostics
and differences from CMeDit are recorded separately. A pixel counts as
different when any RGB component differs by more than 38 out of 255.
This diagnostic is stricter than the project's RGB root-mean-square
threshold. It is insufficient on its own to judge text legibility.

The leading document rotates each round. The two editors alternate
order within a pair. The three rendering programs rotate order in each
triple. The [CSV](medians.csv) includes each per-file median, the reduction
relative to the reference, and the number of paired trials where the
updated build was lower. A consistent improvement requires at least 10%
lower median and a lower result in at least five sixths of pairs. The
same test applies to increases. Group percentages are medians of
per-file reductions. They may differ from the percentage obtained by
dividing the two group medians.

The [additional checks](../../../tools/pdf_display/checks.py) render the
complete installed documents at 72 and 144 dpi and check every RGBA
byte against the earlier build. For the three synthetic scans the test
integrates the original uncompressed source samples over each destination
pixel with integer arithmetic, rounding only once after both axes. This
measures fidelity to a box average. Different PDF rasterizers can use
different interpolation filters. The metric does not apply to general
PDF graphics or text.

Rebuild the table and chart from the archived data with
`python3 -B tools/pdf_display/report.py docs/benchmarks/pdf`.

## Repeated opens and tab closes

After running the main benchmark, the following optional command opens
six pages in a repeating sequence from a text memo. The order is Noto
Serif, grayscale scan, both large fonts, RGB inset, RGB spread and
embedded Latin text. It checks the full picture, closes the active tab
with Ctrl+W, waits for the memo and reads Linux process status after
each close. The process remains alive for 48 opens.

```sh
REFERENCE=../cmedit-haskell python3 -B tools/pdf_display/reopen.py \
  /tmp/cmedit-pdf-results --repeats 8
```

For the older build's uncapped control, supply
`--before /path/to/saved/b67ebba/cmedit`. The script checks binary and
input hashes before using the saved expectations. Each process starts
with a disposable configuration, documents and home. The measurements
record virtual and resident high-water marks and current usage in KiB.
Memory can remain resident for reuse by the allocator after a tab closes.
The editor's glibc startup policy also differs under a tight address-space
limit. Compare processes running under the same limit.

## Allocator follow-up

The [separate run](retention.json.gz) compares three editors. Its
`before` is the editor labelled `current` in [inputs.json](inputs.json).
`allocator` changes the glibc policy alone. `current` also reuses
grayscale filter coefficients within each row. The three executable
hashes, source digest of the checkout, glibc version and CPU set are in
the new file. The [driver](../../../tools/pdf_display/retention.py)
checks the original executable and input hashes and writes a new file.

Start in the project root. The [session study](../session/README.md)
made further changes to the editor. Its [control script](../session/control.sh)
restores the source of the PDF follow-up in a disposable directory.
Apply the [earlier filter](restore-study-filter.patch) in a second copy.
The original control also uses the two allocator startup files from
`b67ebba`. A later revision or another compiler can change the hash.

```sh
work=$(mktemp -d)
sh docs/benchmarks/session/control.sh "$work/followup"
cp -R "$work/followup" "$work/allocator"
patch="$PWD/docs/benchmarks/pdf/restore-study-filter.patch"
(cd "$work/allocator" && git apply "$patch")
cp -R "$work/allocator" "$work/before"
git archive b67ebbaf40eb3278d277ed06481765ddcec4654b -- \
  src/main.rs src/platform/posix.c | tar -xf - -C "$work/before"
for editor in before allocator followup; do
  (cd "$work/$editor" && cargo build --offline --locked --release --lib --bin cmedit)
done
REFERENCE=../cmedit-haskell python3 -B tools/pdf_display/retention.py \
  "$work/retention.json.gz" --before "$work/before/target/release/cmedit" \
  --allocator-only "$work/allocator/target/release/cmedit" \
  --current "$work/followup/target/release/cmedit"
```

The fresh-process portion reuses the 24 recorded frame hashes, 18 rounds
per CPU configuration, 26 limited page and grid combinations and eight
zoom sequences. That gives 2,592 timed terminal launches. The three
editors rotate within each round. OpenSSH and Poppler timings remain
those from the original study.

The long-running portion uses six groups of three editors per limit.
Each session opens and closes the six documents above eight times.
All six possible build orders occur once per limit. The 36 sessions
give 1,728 checked opens and closes. No two trials overlap.
The reopen clock starts just before sending the Open keys and filename
and stops at the first complete terminal frame. The script then verifies
the RGBA hash, closes the tab and waits for the original memo to reappear.
It allows 50 ms for the display driver to finish the close before reading
Linux `VmRSS`, `VmHWM` and `Anonymous` from `/proc`. On systems without
access to `smaps_rollup` the anonymous counter falls back to `RssAnon`.
CPU per cycle includes the child's startup, opening, closing and exit.
It uses the change in `getrusage(RUSAGE_CHILDREN)` divided by 48. The
table reports the median of each session statistic. The peak is the
largest `VmHWM` across all open and closed readings in that session.
The mean includes all 48 open times. Final memory is the last reading
with the memo still open.

The separate [long session](stability.json.gz) uses one unrestricted
release process and the same terminal size, CPU set and six input
hashes. Make ten copies of each PDF with distinct names. Open the six
in order for copy 0, repeat through copy 9, then repeat that 60-file
sequence for 17 passes. That crosses the editor's 50-entry recent-file
limit. Each picture must match its recorded frame. Sample
`smaps_rollup` 10 ms after the synchronized frame returning to the
memo. At selected closes also total the `smaps` entries by permissions
and backing file. The long session checks retention only and contributes
no timings to the paired comparisons. The `instrumented` section records
a second process replaying those 1,020 opens with the allocation counter
described below. Compare each entry after close 300 with the entry 60
positions earlier to account for differences between documents.

The [short regression](../../../tools/pty_pdf_memory.py) in `make pty-pdf`
needs no saved binary. It generates one 2,400 × 1,800 RGB scan, verifies
three nonblank, identical terminal pictures and requires post-close
anonymous memory to stay within half a decoded scan of the starting
text tab. This allows for caches, stacks and allocator metadata. On the
study machine the old default crossed the bound on the second close.

To reduce the CPU cost of re-opening scans, the
[grayscale filter](../../../src/vector/raster/bitmap/rows.rs) reuses
the reciprocal and alpha for columns of the same weight. The three
common weights use a small table on the stack and other weights use
the original formula. For this filter each axis covers up to three
samples, with weights up to 256. A weighted intensity fits in 32 bits.
The last multiplication by 255 uses double precision to keep the
full product exact. Unit tests compare against RGBA samples at
fractional reductions and at maximum brightness.

For diagnosis only, a separate Rust global allocator forwarded all
requests to `System` and counted outstanding layout sizes across threads,
including successful reallocations. A linker wrapper around `malloc_trim`
recorded glibc `mallinfo2` and `malloc_info` before and after each call.
We estimated free space at worker heap ends by subtracting the listed
free block sizes from each secondary heap's free total after consolidation.
The trim-only control held `MALLOC_MMAP_THRESHOLD_=33554432` fixed and
compared `MALLOC_TRIM_THRESHOLD_=67108864` with `131072`. None of these
instrumented processes contributed timings or the release RSS figures.
The [diagnostic data](heap.json.gz) also records a separate three-open
run of just the RGB spread. For each 12,960,000-byte allocation it
samples the allocator immediately after allocation, before freeing and
after freeing. Subtract the last two readings to distinguish a released
mapping from a block moved into the allocator's free space.

## Auditing a run

Run `python3 -B tools/pdf_display/audit.py docs/benchmarks/pdf` to check the
saved study, or pass a new results directory. This uses only Python's
standard library. The audit checks sample counts, raster hashes, bounded
opens on both CPU configurations, zoom and reset, the additional page
renders, and the optional SSH and tab-close results. It also checks
the follow-up control hash, pairs and frames and prints the session
table when `retention.json.gz` is present. It fails if a
limited run of the updated editor produces different pixels, an empty
picture or an incomplete transfer.

The main results use 18 rounds in each configuration. Across both CPU
settings that gives 1,728 timed PTY launches and 2,592 timed PPM renders.
The OpenSSH test adds 128 timed launches. Preflight, memory-limited runs,
zoom and reopen tests are separate from these timings. The machine was
a Linux desktop with an Intel Core i9-10850K. The CPU sets were 2 and
2–5. The experiment simulates relevant constraints on a small server.
Physical terminal paint time, network contention and VM host scheduling
remain unmeasured.

## Additional controls

The [initial size sweep](reproduction.json) ran the earlier binary
directly through `prlimit` with core dumps disabled. At each of 80 × 24,
96 × 30 and 120 × 40 cells it took one 256 MiB reference frame followed
by three trials at 40 MiB and three at 48 MiB. This captured the original
allocator error directly. The later measurements use the small C launcher
to record process statistics and to compare each capped frame to its
unrestricted reference.

The [navigation check](navigation.json.gz) starts the 19-page MIME
specification in the default view at 120 × 40 with the same cell size and
probe replies. It sends Page Down 18 times and Page Up 18 times, waiting
for each full upload before sending the next key. The recorded values
are SHA-256 hashes of decoded RGBA. The forward and reverse frames must
match page by page, with 19 distinct hashes per process.

For the [independent Haskell check](haskell.json), build the reference
with `make pdf-raster-bench`, then run the comparison with the saved
earlier release adapter. The example's internal clock covers page
construction and drawing. Its timing scope differs from the whole-process
PPM comparison.

```sh
REFERENCE=../cmedit-haskell taskset -c 2-5 python3 -B tools/pdf_raster_bench.py \
  --haskell target/pdf-raster/reference/driver \
  --previous /path/to/saved/b67ebba/pdfcheck --output /tmp/pdf-haskell.json
```

The [allocator diagnostic](allocator.json.gz) uses the same six-file
sequence as the close test with four repetitions instead of eight,
four logical CPUs, the updated binary, and no process limit. For each
row start a fresh editor using the call to `cycles` in
[reopen.py](../../../tools/pdf_display/reopen.py). Set the variables
in the child environment after isolating the home. An empty value in
this table means that the variable is absent.

| Trial | MALLOC_ARENA_MAX | MALLOC_MMAP_THRESHOLD_ |
| --- | ---: | ---: |
| Default | | |
| Fixed threshold | | 131072 |
| One arena | 1 | |
| Both | 1 | 131072 |

The diagnostic only compares memory in these four processes. It does
not measure the effects of those settings on other workloads.

## Project checks for the original study

On 31 December 2026 UTC, `make test` reported 892 passes, no failures
and 13 ignored tests. `make`, `make lint`, `make windows-check`,
`make pty-pdf`, `make verify-rendering` and `make pdf-raster-bench`
completed successfully. The PTY suite uses real Linux pseudo-terminals
and simulated replies, including a session that ignores all probes.
After the last canvas allocation change, the PDF rendering, image and
selection targets and the terminal suite passed again. Windows was
cross-checked without running a Windows terminal.

`make format-fuzz` used debug assertions and checked arithmetic with
`FUZZ_START=4801` and `FUZZ_COUNT=600`. It completed 105,600 inputs
without a panic or timeout, including 15,000 mutated PDFs. Deliberate
rejections of unsupported or damaged documents are expected.

## Project checks for the memory change

The follow-up added a grayscale rounding test and the three-open
PTY check. The Rust suite passed 893 tests with 13 ignored. The
Linux release and lint builds and Windows cross-check passed. The
terminal checks covered PDFs, SVGs, picture editing and DOCX. The
allocator tests used temporary homes without the user's live clipboard
or editor socket.

A separate startup check intercepted `mallopt` in 28 processes, including
interactive sessions, explicit conversions, redirected output and version
requests. It covered unrestricted processes and address-space limits of
40, 256 and 257 MiB, including explicit glibc tuning in unrestricted and
257 MiB sessions. The new mapping policy was confined to interactive
sessions above the existing 256 MiB boundary.

The [full-page checks](checks.json.gz) still matched the original PAM
hashes and warnings for all 84 page and resolution combinations. The
scan comparison against the Haskell reference at 144 dpi again matched
every RGBA byte. The PDF parity, image and selection targets also ran
again, including 474 copy and highlight checks on 42 pages. The two
existing Poppler image differences remain. No physical terminal, macOS,
native Windows or non-glibc allocator was measured in this follow-up.
