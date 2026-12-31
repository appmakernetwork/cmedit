# Reproducing the SVG follow-up

The starting point is CMeDit `d716243f34c0fb4d1bb33242d12c9a258d1d5269`.
The [earlier picture study](../pictures/README.md) has a different baseline.
Use this tree's tools for both builds. The Rust reader, editor and export
adapter build with Cargo offline, without external crates. Python, Pillow,
NumPy, the other renderers and the programs that measure the children are
test tools.

## Test environment

The measurements use Linux on one logical CPU or on four logical CPUs
from different physical cores. Each run uses local files, a disposable
home and separate configuration, state, cache and temporary directories.
The installed fonts and artwork are part of the test environment. Inputs
are warm in the OS file cache following preflight. Each measured process
starts afresh. Run timing commands one at a time with no other builds,
test suites or benchmarks on the machine.

The [host load log](load.csv) covers 15 sequential jobs on 30 December
2026 UTC. An exclusive lock prevented builds and test suites from running
alongside them. Each job was pinned to CPU 2 or CPUs 2–5, with sibling
threads 12 or 12–15 respectively. Across these jobs the busiest relevant
sibling averaged at most 1.73% busy over a whole job. Short spikes remain
possible. The log comes from subtracting the first eight CPU counters in
`/proc/stat` at the beginning of each job from the counters at the end.
It counts all time except idle and I/O wait as busy. Start times have
one-second resolution and durations include the harness and validation.

The two timed CLI renderers were resvg 0.45.1 and rsvg-convert 2.60.0.
The preflight also checked ten images with ImageMagick 7.1.1-43.
For the additional visual comparisons we used Firefox ESR 140.10.0 as a
third renderer. The terminal viewers were Chafa 1.14.5 and timg 1.6.0.
Their executable digests match the previous study. The [original
instructions](../pictures/method.md) list the Linux packages for the
standard drawings, the desktop illustrations and the isolated OpenSSH
test. Install the Noto CJK regular and bold collections under
`/usr/share/fonts/opentype/noto`. The editor does its own family selection. The independent
missing-font check consults Fontconfig. Other viewers may also use
Fontconfig. The Firefox experiment needs the Debian Firefox ESR binary
and an unprivileged bubblewrap network namespace.

```sh
# From the project root, with Cargo and rustc already on PATH.
set -eu
root=$PWD
ref=$(git rev-parse d716243)
work=$(mktemp -d)
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
export CARGO_NET_OFFLINE=true OPENBLAS_NUM_THREADS=1 PYTHONDONTWRITEBYTECODE=1
export LC_ALL=C.UTF-8 TZ=UTC
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SSH_AUTH_SOCK
unset TMUX ZELLIJ WEZTERM_PANE KITTY_WINDOW_ID KITTY_LISTEN_ON CMEDIT_SOCKET
for k in HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME XDG_CACHE_HOME XDG_RUNTIME_DIR TMPDIR
do
    mkdir -m700 "$work/$k"
    export "$k=$work/$k"
done
out="$work/results"
mkdir "$out" "$work/base" "$work/reference" "$work/drawings"
git archive "$ref" | tar -xf - -C "$work/base"
git archive 1e53628578340a36313523f6e1e412bd35679c7b | tar -xf - -C "$work/reference"
export REFERENCE="$work/reference"
for dir in "$work/base" "$root"
do
    (cd "$dir" && cargo build --offline --locked --release --lib --bin cmedit \
         --example svgcheck --example format_io)
done
old="$work/base/target/release"
new="$root/target/release"
a="$old/examples/svgcheck"
b="$new/examples/svgcheck"
p=tools/picture_bench
f=tools/svg_fidelity
```

This reference archive supplies the original SVG source fixtures. Running
the broader editor and Haskell parity suites also needs a built reference
editor and its normal fixture prerequisites. See the [rendering test
instructions](../../parity/rendering.md).

## Accuracy

Treat the visual comparisons as diagnostics. A small missing detail can
occupy less than 1% of a large image. A different fallback font may
change more pixels even when both renderers lay it out accurately.

* The pixel score is the percentage of pixels whose RGB root-mean-square
  channel difference exceeds 15% of full scale after compositing on white
  or black. A paired pass requires no more than 1% on **each** background.
  A group median uses the larger of the two scores for each drawing.
  Blank reference images are recorded. In particular, librsvg omitted the
  two isolated curved labels, so it is unsuitable as a placement reference.
* The SVG fixture tests keep the Haskell utility's original uniform
  scaling. The second icon run maps the full view to the rounded width
  **and** height of the output. This parallels how the editor fits a
  rectangle of terminal cells. Differences between the two jobs measure
  the effect of viewport choice with the renderer held constant.
* The position probe reads the first glyph transform before rasterisation.
  It compares the centre of its advance and the direction of its baseline
  with an independent double-precision curve calculation. The 13 fixed
  cubics use 131,072 chords each. An additional 400 seeded curves use
  32,768 chords each. The latter include lines, stationary points and
  two closely spaced reversals. Position errors are in SVG user units and
  angles in degrees. Both builds use the same bundled font.
* The colour checks sample solid rectangles at integer boundaries and
  require exact eight-bit RGBA, including alpha. The numeric cases use
  Python's HLS and HSV conversions and explicit channel arithmetic.
  The 8,192 round trips start with 512 sRGB colours and encode each 16
  ways. The test derives primary matrices and changes the white point in
  the opposite direction to the reader. These swatches are in gamut.
  They do not test perceptual gamut mapping or embedded ICC profiles.
  For the browser comparison, Firefox draws the same swatches over white
  and black. We compare each composited RGB channel with the value from
  CMeDit's recorded RGBA rounded to the nearest integer. Exact agreement
  requires equality on both backgrounds. This is separate from the 15%
  threshold used for complete pictures.
* The 154 visual controls include text fitted to explicit lengths, four
  font families, decoration, filter paints and grids of separate effects.
  Nine additional drawings repeat the font memory inputs at intrinsic
  size. Ten diagnostic copies isolate the ICC fallback, shorthand colours,
  a missing filter and nested lengths. For a substitution check, compare
  the two hashes from the same renderer on the original and the copy.
  Each Firefox run uses a fresh offline session with a private profile.
  Generated sheets put each drawing over both backgrounds.
  The grid check also samples the centre and a pixel outside the right
  edge of each rectangle. Skipping a shadow fails even if its source
  rectangle is intact.

```sh
for build in before current
do
    lib=$old
    if [ "$build" = current ]; then lib=$new; fi
    rustc --edition=2024 -O "$f/positions.rs" --extern cmedit="$lib/libcmedit.rlib" \
        -L "dependency=$lib/deps" -o "$work/positions-$build"
done
python3 -B "$f/coordinates.py" "$work/positions-before" "$work/positions-current" >"$out/normal.tsv"
python3 -B "$f/coordinates.py" "$work/positions-before" "$work/positions-current" --stress >"$out/stress.tsv"
python3 -B "$f/colours.py" "$a" "$b" --firefox-table "$out/swatches.tsv" >"$out/colours.tsv"
taskset -c 5 python3 -B "$f/visual.py" "$a" "$b" >"$out/visual.tsv"
for fit in legacy pixels
do
    flag=
    if [ "$fit" = pixels ]; then flag=--fit-pixels; fi
    taskset -c 5 python3 -B tools/svg_external.py --svgcheck "$b" $flag --output "$out/$fit-256.tsv"
    taskset -c 5 python3 -B tools/svg_external.py --svgcheck "$b" $flag --icons-only 64 --output "$out/$fit-64.tsv"
done
cp docs/benchmarks/svg/sample.svg "$work/drawings/"
(cd "$work/drawings" && "$old/examples/format_io" svg sample.svg >"$out/before.png")
(cd "$work/drawings" && "$new/examples/format_io" svg sample.svg >"$out/current.png")
```

The [example](sample.svg) is an illustration. Its two PNGs are direct
exports from the two release binaries. It is outside the timed corpus.

For an additional Linux PTY check of the new features, run the
[viewport test](../../../tools/svg_fidelity/viewport.py) on one CPU
after building the release editor and adapter.

```sh
taskset -c 2 python3 -B "$f/viewport.py" --editor "$new/cmedit" --svgcheck "$b"
```

The test covers 80 short labels, 24 text lengths, 16 decorations,
six effect grids and the example. It checks a fresh editor with
all graphics queries ignored for each input. It also cycles through
all 127 in a single editor, requiring every full graphic to match the
uncapped reference exactly. Both editor paths have a 40 MiB
address-space limit. No speed ratios come from these checks.

## Timing and process memory

Timing uses the [same helper](../../../tools/decoder_rss.c) and process
boundaries as the earlier study. After one warm-up, the order of programs
rotates each round. We report the median per program per file. An advantage
in the paired counts requires a reduction of at least 10% in the median
and a lower result in at least five sixths of the rounds. Medians across
files give equal weight to each drawing. A median of per-file ratios need
not equal the ratio of two group medians.

* SVG to PNG includes program start, reading, parsing, drawing and writing
  the complete PNG. Each timed output must have the same hash as preflight.
  The standard 35 drawings and 11 extra filter drawings are separate sets.
  For a CMeDit time to qualify, the output must pass against both renderers
  on both backgrounds. Missing work, warnings and incomplete images cannot
  support a speed claim.
* The text experiment times the same 20 straight and 60 path labels
  scored by the visual test. It checks the full decoded RGBA hash of
  each preflight against that test. Firefox and resvg supply the two
  visual comparisons. We time the CMeDit builds and resvg, keeping the
  two types of label separate. librsvg omitted the 60 path labels.
* Terminal display starts immediately before spawning a real PTY session.
  It ends at the completed frame, before decoding the captured stream in
  the harness. This excludes monitor refresh and the terminal emulator's
  own drawing time. The grid is 120 × 40 cells, with 8 × 16 pixels per cell.
  The editor is offered compressed Kitty graphics. The ordinary viewer
  comparison uses inputs which pass against **both** Chafa and timg after
  fitting the visible picture to a 128-pixel thumbnail. That diagnostic
  cannot establish full-resolution identity. The silent test requires
  visible half-block rows and rejects any unsolicited pixel upload.
* OpenSSH uses a private, already authenticated link, a synthetic login and
  no TCP listener. The clock starts at command submission. The encrypted
  stream is paced to 10 Mbit/s with a simulated 40 ms round trip. Runs
  with and without SSH compression are kept separate. The named viewer
  comparisons and the uncapped before-and-after remote labels use eight
  timed rounds per drawing. The local and capped label runs use 12. For CPU and high-water RSS we measure the program in the remote
  PTY through exit. The SSH daemon, relay, local client and verification
  tools are outside those counters. The initial grid run showed higher
  editor CPU time than the previous build without SSH compression.
  We repeated that single drawing in a separate 16-round experiment.
  All initial samples remain in the results. The repeat is excluded
  from the original seven-drawing comparison.
* Linux `RLIMIT_AS` caps the virtual address space of the editor. It is a
  different quantity from peak resident memory, collected by `wait4`.
  Reopen trials also read VmPeak, VmSize, VmHWM and VmRSS from `/proc`.
  The limit excludes other processes on a real server. These are tests
  of a process budget. The operating system and other services need
  additional memory. The standard reopen test cycles through four files
  25 times with and without a 48 MiB limit. The label test cycles through
  five files 20 times with a 40 MiB limit. We record readings while the
  image is open and 50 ms after returning to the text buffer. A retained
  RSS figure includes the editor, its allocators and the text buffer.
* In the nine label cases, the old and new uncapped **full-font** adapters
  must agree exactly before measuring the editor. The actual editor's
  selective reader, including every capped and SSH frame, must match that
  same RGBA hash. One untimed attempt records the previous build's result
  under the cap. A blank or different image is a failed control. Uncapped
  timings of identical complete pictures are the basis for speed ratios.
* A separate collection sweep opens and closes 164 drawings in one
  40 MiB process. They cover U+4E00 through U+9FEF, a common range in
  these Noto collections. Groups contain 512 characters except for the
  final 496. Each group appears in Noto Sans CJK JP and Noto Serif CJK JP,
  both regular and bold. The full-font adapter must issue no warnings,
  and the editor's fitted RGBA frame must match it exactly each time.
  These checks compare two paths through CMeDit's own rasteriser. They
  cannot prove the fonts or shaping are correct for every language.

```sh
# CPU IDs on this host. Substitute available logical CPUs on other machines.
for n in 1 4
do
    cpus=2
    if [ "$n" = 4 ]; then cpus=2-5; fi
    for set in render effects
    do
        flag=
        if [ "$set" = effects ]; then flag=--effects; fi
        taskset -c "$cpus" python3 -B "$p/render.py" --before "$old/examples/format_io" \
            --current "$new/examples/format_io" --baseline "$ref" --magick --runs 12 $flag --output "$out/$set-$n.json"
    done
    taskset -c "$cpus" python3 -B "$p/budget.py" --runs 3 --repeats 25 \
        --editor "$new/cmedit" --svgcheck "$b" --output "$out/pressure-$n.json"
done
taskset -c 2 python3 -B "$p/labels.py" --before "$old" --current "$new" --runs 12 \
    --repeats 20 --ssh --output "$out/labels.json"
taskset -c 2 python3 -B "$f/label_links.py" --before "$old/cmedit" --current "$new/cmedit" \
    --labels "$out/labels.json" --output "$out/label-links.json"
taskset -c 2 python3 -B "$f/collection.py" --editor "$new/cmedit" --svgcheck "$b" \
    --output "$out/collection.json"
taskset -c 2 python3 -B "$f/lettering.py" --before "$old/examples/format_io" \
    --current "$new/examples/format_io" --visual "$out/visual.tsv" --output "$out/lettering.json"
measure_viewers() {
    taskset -c 2 python3 -B "$p/terminal.py" --before "$old/cmedit" --current "$new/cmedit" \
        --baseline "$ref" --before-svgcheck "$a" --svgcheck "$b" "$@"
}
measure_viewers --output "$out/local-1.json" --runs 12 --only calculator graph chart curves vary waves radial grid \
    joy moonlight blur shadow applet rules shadows serbian
for mode in ssh ssh-c
do
    flag=
    if [ "$mode" = ssh-c ]; then flag=--ssh-compress; fi
    measure_viewers --output "$out/$mode-1.json" --runs 8 --mbps 10 --ssh-rtt-ms 40 $flag \
        --only calculator chart curves graph radial joy grid
done
measure_viewers --output "$out/grid-recheck-1.json" --runs 16 --mbps 10 --ssh-rtt-ms 40 --only grid
taskset -c 2 python3 -B "$p/limited_ssh.py" --output "$out" --editor "$new/cmedit"
python3 -B "$f/study.py" --collect "$out" --directory "$work/report"
```

The raw directory contains compressed JSON trials, tab-separated
accuracy results and the two example PNGs. `raw.sha256` records every
file. In `summary.csv`, `wins`, `losses` and `close` use the paired test
above. `ratio` divides the other program's median by CMeDit's for each
file, then takes the median across files. `reduction` is the median
percentage reduction, so a negative value indicates higher cost.
`medians.csv` includes individual results, even for images that failed
a visual check. Only comparable rows enter the paired counts. The
`eligible` field is per program. For viewer comparisons the named
tools must both qualify on the same file. Rows ending in `-cjk` group
the seven label cases that actually display East Asian characters.
The other two are Latin controls.

`make check-svg-fidelity` checks the recorded files and regenerates the
summaries in memory with Python, Pillow and NumPy. This offline check
does not run any renderer. With the measured source and release files present,
`python3 -B tools/svg_fidelity/study.py --check --live` also verifies the
source digest and all three current binaries. Add `--replay` to repeat
the 35 standard files, 11 filter drawings and 80 labels at each CPU
allowance from one to four. This uses the recorded CPU IDs, release
adapter, system artwork, fonts and Graphviz. It compares both the
complete PNG and the decoded RGBA with their preflight hashes and
restores the caller's CPU affinity.

A new machine may have different fonts or installed
artwork. The report generator checks the host-specific icon set against
the previous run before calculating changes. In the checked-in report
directory it also requires that the earlier CMeDit binaries, comparison
programs, standard drawings and decoded baseline pixels match the
[earlier study](../pictures/README.md).
