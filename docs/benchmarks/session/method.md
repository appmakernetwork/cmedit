# Reproducing the session memory checks

The three executables share the PDF decoder and grayscale filter from the
[PDF follow-up](../pdf/README.md#memory-after-closing). This isolates the
effect of the interactive allocator policy from the subsequent editor and
codec changes. We rebuilt the PDF follow-up and compared every byte with
the archived executable used here.

| Label in the data | Source |
| --- | --- |
| `adaptive` | PDF follow-up with the two startup files from `b67ebba`. The interactive process uses glibc's adaptive mapping threshold when unrestricted. |
| `before` | PDF follow-up, including the 128 KiB mapping threshold. Executable SHA-256 starts with `97f651668eb1`. |
| `current` | Updated editor. The result file records its source and executable hashes. |
| `limited` | The same updated editor with a Linux address-space limit, used in the mixed sessions. |

The unrestricted Linux editor keeps the PDF follow-up's mapping threshold.
On 64-bit glibc the new build also requests `M_MXFAST=96` before starting
workers. The intent is to let the allocator combine the blocks used for
text nodes with adjacent free space. The size choice came from repeated
text opens on this build. Different allocators or object layouts can
behave differently. The editor respects explicit arena and mapping
settings and skips the fastbin change when it detects glibc malloc
tunables. At an address-space limit of 256 MiB or less it keeps the
existing single-arena policy. See [mallopt(3)](https://man7.org/linux/man-pages/man3/mallopt.3.html),
[glibc's allocator](https://github.com/bminor/glibc/blob/release/2.41/master/malloc/malloc.c#L4779-L4828)
and [malloc_trim(3)](https://man7.org/linux/man-pages/man3/malloc_trim.3.html).

## Commands

Run from the repository root on Linux with glibc, Python, Pillow, Git,
Cargo, `taskset` and `prlimit`. Use four available logical CPUs on different
physical cores. Run builds and tests separately from the measurements.
The runners create disposable home, document, runtime, cache and configuration
directories. They never use the desktop clipboard or the user's editor socket.

```sh
work=$(mktemp -d)
sh docs/benchmarks/session/control.sh "$work/before"
cp -R "$work/before" "$work/adaptive"
git archive b67ebbaf40eb3278d277ed06481765ddcec4654b -- \
  src/main.rs src/platform/posix.c | tar -xf - -C "$work/adaptive"
(cd "$work/adaptive" && cargo build --release --locked --offline --bin cmedit)
(cd "$work/before" && cargo build --release --locked --offline --bin cmedit --example format_memory)
cargo build --release --locked --offline --bin cmedit --example format_memory

photo=assets/workshop.png
taskset -c 2-5 python3 -B tools/session_bench.py \
  --adaptive "$work/adaptive/target/release/cmedit" \
  --before "$work/before/target/release/cmedit" \
  --editor target/release/cmedit \
  --heap-before "$work/before/target/release/examples/format_memory" \
  --heap-current target/release/examples/format_memory \
  --photo "$photo" --rounds 6 --repeats 4 --laps 10 --limit-mib 64 \
  --output "$work/session.json.gz"
python3 -B tools/session_report.py "$work/session.json.gz" \
  --csv "$work/medians.csv" --chart "$work/comparison.html"
```

The [reference painting](../pictures/method.md) has SHA-256
`a2759458dbc9cf1150ddc8b5d16453aba4790ed6fe826c29f4cf59471d07e629`.
The main comparison and OpenSSH run use the bundled artwork. The
long run and 40 and 48 MiB checks use the reference painting.
The generator makes new JPEG, PNG, BMP, WebP, PPM and GIF files from
the chosen source. Image content affects both compression and decoding.
The benchmark records the SHA-256 of each generated input. Pillow and
system font versions can change these hashes.

To check the saved results and regenerate the chart and CSV without
building an editor or obtaining the painting, run the following commands
from the project root. The link check uses the local trial data
and requires no running SSH server.

```sh
results=docs/benchmarks/session
out=$(mktemp -d)
python3 -B tools/session_report.py "$results/artwork.json.gz" \
  --ssh "$results/artwork-ssh.json.gz" \
  --chart "$out/comparison.html" --csv "$out/medians.csv"
cmp "$out/comparison.html" "$results/comparison.html"
cmp "$out/medians.csv" "$results/medians.csv"
python3 -B tools/session_report.py "$results/longevity.json.gz"
```

For an optional one-CPU control, use `taskset -c 2` and choose a new output
name such as `"$work/single.json.gz"`. To compare the two runs use

```sh
python3 -B tools/session_report.py "$work/session.json.gz" \
  --single "$work/single.json.gz" --chart "$work/comparison.html"
```

The reporter checks the source, binaries, input hashes and each display
digest across CPU counts. With one CPU the editor uses the serial text and
image paths. The four-CPU editor can read ahead by one queued block while
it indexes text files of at least 8 MiB. It skips that helper when it
detects a Linux address-space limit of 256 MiB or less.

The longer mixed run uses the same four logical CPUs and the reference painting.
It takes one reference frame for each case, then runs 64 laps in each
of six processes. Each terminal mode gets an earlier editor, an updated
editor and an updated editor under a 64 MiB limit. The silent terminal
opens 640 files per process. The graphical terminal opens 1,024.

```sh
taskset -c 2-5 python3 -B tools/session_bench.py \
  --before "$work/before/target/release/cmedit" --editor target/release/cmedit \
  --photo Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg --rounds 1 --repeats 1 --laps 64 --limit-mib 64 \
  --output "$work/longevity.json.gz"
python3 -B tools/session_report.py "$work/longevity.json.gz"
```

The chart shows the ten passes of the four-CPU artwork run. It
groups idle readings by pass, showing either the highest or the last
value. The 64-pass run above provides an independent stability check.

For the fast regression cases alone, run `make pty`. On Linux with glibc
the memory checks use `/proc`. If `prlimit` is available, they also exercise
selection replacement, Undo, paging enabled and disabled, CSV fallback,
oversized image recovery, a large Sixel frame and switching between text
and pictures. Paste tests cover a 12 MiB edit with Undo and Redo. They
check that an allocation failure leaves the selection and clipboard
intact and that command bytes in a rejected paste stay inert.
The recovery case enables normal journalling, waits for a checkpoint,
terminates the disposable editor and restarts it in the same private home.
It compares the saved bytes and checks that an oversized draft stays
on disk unchanged. The separate paste and replacement measurements use
`--no-journal` to keep the checkpoint timer out of the timings.

For the additional cancellation check run
`python3 -B tools/pty_session_memory.py --cancel` after `make`. The harness
waits for a 6 MiB increase in resident anonymous memory during a CSV or
GIF open before it sends Escape. It immediately opens another document,
checks that the memo reappears after closing, then repeats the sequence
four times per input with and without a 64 MiB address-space limit.

## ZIP directory limits

```sh
taskset -c 2-5 python3 -B tools/session_archives.py \
  --editor target/release/cmedit --before "$work/before/target/release/cmedit" \
  --csv "$work/archives.csv"
```

This separate stress test generates 16 archives with fixed timestamps
and applies 96 combinations of input and address-space limit. Only the
editor is subject to the limit. The cases vary directory depth, entry
count, character encoding, case conversion, filename length and column
padding. In the three `pad` cases one long name widens the listing for
all the short names that follow. No members are extracted.

The test requires either the expected file count or an explicit memory
warning. Each process must then open and close a second file, return to
the memo and exit cleanly. The CSV records peak memory through the first
open attempt and anonymous memory after closing the second file. The
quick subset in `make pty` exercises three of the previous aborts. Exact
success boundaries can move with executable size and allocator settings.

Omit `--before` to test the current build alone. With that option, the
runner also opens each archive under the matching limit in the earlier
editor. It records an abort only when the process died with `SIGABRT` and
reported the failed allocation size. The `before_failed_bytes` column
gives the size of that single request, which can be much smaller than
the working set. The harness disables core dumps. A timeout, any other
unexpected exit, or any abort in the updated build fails the test.

## Low-memory file opens

```sh
taskset -c 2-5 python3 -B tools/session_limits.py \
  --before "$work/before/target/release/cmedit" --editor target/release/cmedit \
  --photo Van_Gogh_-_Starry_Night_-_Google_Art_Project.jpg --csv "$work/limits.csv"
```

The file check uses the same 32 ordinary text, table, reader and Kitty
cases as the main run, excluding the nine protocol variants. It opens
each file once in the unrestricted updated editor to obtain a reference.
Both builds then run under 40 and 48 MiB address-space limits. As in
the ZIP test, each surviving editor has to open a second file.
An `opened` outcome requires a matching digest of the displayed rows
or decoded pixels. A `text` outcome means that the CSV opened with
its contents visible and a warning about the table index. A `refused`
outcome requires a memory warning. The `reference_frame` column records
the unrestricted digest even for a refusal. None of the trials in this
check are used for speed comparisons.

## OpenSSH companion run

Run this after the local study with the same source, files, executables
and CPU affinity. The runner checks their hashes. It uses the project's
[isolated link](../../../tools/picture_bench/ssh_link.py) and needs
OpenSSH client and server tools, user namespaces, Bubblewrap and a C compiler.

```sh
taskset -c 2-5 python3 -B tools/session_ssh.py \
  --study "$work/session.json.gz" --before "$work/before/target/release/cmedit" \
  --editor target/release/cmedit --photo "$photo" --rounds 4 \
  --output "$work/ssh.json.gz"
python3 -B tools/session_report.py "$work/session.json.gz" --ssh "$work/ssh.json.gz"
```

The harness starts a local `sshd -i` on a private pipe with disposable
keys and a synthetic login. It shapes the encrypted stream to 10 Mbit/s
in each direction with 40 ms round-trip latency. SSH compression is off.
Kitty compression is negotiated separately. Each trial starts with the
memo visible on an authenticated connection. Timing starts on Ctrl+O and
ends when the complete picture frame arrives. The GIF check includes all
24 frames. The PNG at 300 × 100 and GIF at 120 × 40 also run with address
space capped at 64 and 48 MiB respectively. All decoded results must match
their local checksums. The byte count is the terminal payload. CPU and
peak RSS come from `wait4` for the editor's lifetime. The link excludes
WAN jitter, competing traffic and the time a terminal GPU takes to draw.

## What the numbers measure

Every timed session starts a release editor under a real pseudo-terminal
with a small memo. The harness sends Ctrl+O, Ctrl+L, the file name and
Enter. It times through a complete synchronized terminal frame containing
the requested text or picture. For the first open the editor is already
running. Reopen measures subsequent opens in the same process. All files
are local and can be in the filesystem cache. Terminal emulation, hashing,
zlib inflation and pixel comparison run outside the open timer.

* The cell runs give no replies to probes. A visible marker and a digest
  of the text rows between the menu and status area check the result.
* The Kitty runs simulate 8 × 16 pixel cells. The default
  window is 120 × 40. Each check decodes the terminal packets, verifies
  dimensions and hashes the RGBA bytes. For the animation it checks all
  24 frames and the playback command. The raw PNG and GIF runs also have
  to match the compressed runs. Frame bytes include terminal commands.
* Sixel uses the same cell size. The PNG runs at 120 × 40. The 4096 × 2560
  PPM uses deterministic random bytes and a 224 × 74 terminal to produce
  a large, poorly compressible output. The harness hashes the full Sixel
  device control string, including the palette, bands and terminator.
  The comparison checks byte equivalence with the previous encoder.
* Close time runs from Ctrl+W to the frame showing the memo again.
  The editor can release memory after that write. The harness gives it
  another 50 ms before sampling the idle process. It verifies a clean exit
  and checks the source file again.
* Each ordinary round uses a new editor per input and build. Six rounds
  rotate through all six orders of three builds. The CSV reports the median
  of all opens and closes, and separate medians of first opens and reopens.
  CPU per cycle includes startup, idle work, reclamation and shutdown,
  divided by the number of opens. Parent-side wall-clock waits do not
  consume editor CPU. The raw `host_cpu_pressure_avg10` field samples
  the host's `/proc/pressure/cpu` before each round and after the last.
  It records background conditions outside the timers. No samples are
  discarded based on host load.
* Each mixed run keeps one process for the entire sequence. The silent
  terminal rotates through ten files. The graphical terminal uses sixteen,
  including the log, spreadsheets, ZIP, source, EPUB, photos, animation,
  SVG and PDF before the large BMP and PNG. Each frame must match its
  single-file test.
* The action runs cover a full 8 MiB selection, an unsuccessful Find,
  Replace and Replace All with Undo, discarding Redo by typing after an
  undone paste, shrinking a 480 × 180 window and dismissing file lists
  in a directory of 18,000 entries. The typing controls send 32 separate
  keystrokes, save and compare every byte for six text fixtures. Two
  additional sessions per build and round open the EPUB and ZIP, switch
  back to the memo, then send Alt+2 and Ctrl+W in one write. This catches
  cleanup that depends on the closed tab being visible at the last repaint.

## Memory accounting

All process samples in the raw files are in KiB. The tables use MiB.

* **Anonymous memory** is the whole editor's resident anonymous memory
  from `/proc/PID/smaps_rollup`, with `RssAnon` as a fallback. The reported
  value after closing includes the memo, stacks, live caches and any
  resident free heap pages. The initial value is available separately.
* **RSS** also includes resident file mappings, such as the executable and
  libraries. For the session peak, take the highest observed RSS or Linux
  `VmHWM` across the open and close samples, then the median across sessions.
  These kernel counters are approximate. Temporary peaks can fall between
  samples.
* **Address space** uses `VmSize` and `VmPeak`. A limit set with
  `prlimit --as` counts mappings even when their pages are not resident.
  This tests a different constraint from a container's resident memory
  budget. The 64 MiB sweeps count only the editor.
* **Allocated bytes** come from a separate, single-CPU run of
  [format_memory](../../../examples/format_memory.rs). The probe warms up
  once, then measures three opens and drops. Its thread-local allocator
  counts requested bytes, net live bytes and the balance immediately after
  dropping the document. It checks that both builds agree on document
  shape. This isolates document ownership from the UI, terminal, allocator
  metadata and memory the OS still counts as resident.

The setup used an Intel Core i9-10850K, Linux x86-64, glibc 2.41, Rust
1.99.0, Python 3.13.5 and Pillow 11.1.0. Other activity on a shared host
can affect small timings. The runs compare CMeDit builds on the same
machine. They do not establish a minimum RAM requirement or a speed
ranking against other products.
