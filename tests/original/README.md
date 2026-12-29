# Original CMeDit assertions

Run `make test-original` at the Rust repository root. The same checks
run in `cargo test` without GHC, the other checkout or a network connection.
This is one Cargo test that collects results for many original assertions.

[The inventory](../../docs/parity/assertions.tsv) has a row for each
successful call to the Haskell test suite's central `check` callback at
[the pinned revision](../../docs/parity/reference.txt), including generated
checks. IDs follow the original execution order on Linux with the Word
corpus available. All 10,412 IDs have a Rust module in this directory.
The audit also records the original Haskell call site for each ID. Loops
and helpers produce multiple results at the same source line. For example,
884 literal searches share `test/Spec.hs:5070`. Keep repeated labels separate. The [static index](../../docs/parity/checks.tsv)
lists literal check names and omits generated cases.

The Make target writes `target/original.tsv` with the most recent result,
the Rust test source line and any observed mismatch for each ID.
The [known-failure file](known.tsv) has no entries. If an exception is
added, it still executes and counts as a failure. Each entry pins the
observed difference and gives a reason. A new mismatch,
changed failure, unexpected pass, missing test or duplicate ID fails the
normal run. Checks requiring an unavailable OS or font have a separate
status. `make test-original-strict` exits unsuccessfully for any known
failure or unavailable test. `make map-original` requires a complete run.

## Updating the mapping

1. Find the original predicate using its ID, source file and label. Use
   the original inputs and expected outputs. Preserve differences in data
   representation at the test boundary. For example, compare serialized
   line endings after decoding, replacing and encoding a document.
2. Exercise the Rust implementation and record the result with
   `t.eq(id, actual, expected)` or `t.ok(id, predicate)`. For a new module,
   add its declaration and call to [the runner](mod.rs).
3. Run `make map-original`, inspect each reported difference and fix test
   setup errors. Record a confirmed incompatibility in `known.tsv` with its
   reason and actual diagnostic. Never infer a result from a shared label,
   the existence of a feature, or another assertion in the same group.
4. Run `make map-original` to publish new mappings. The command refuses to
   drop existing checks. Review the inventory diff and verify with
   `make test-original` and the normal Cargo checks.

The [literal search data](literal.tsv) records the Haskell results of
`Spec.hs` lines 5050–5072. Each row contains the starting ID, term, input
(with tabs written as `\t`), and four lists of character positions and
match lengths. The case-sensitive flag varies fastest, then whole-word.

## Reading a result

The [module report](../../docs/parity/results.md) uses the Linux run.
Each ID has one result. A loop that generates four Haskell checks gets four
IDs, and a single check that runs thousands of mutations gets one. Keep the
Cargo test count and the external PTY and cross-language replays separate.
They can overlap these checks.

Run these commands from the Rust repository root to check the report
and locate differences. The final example looks up a particular ID.

```sh
make test-original
python3 -B tools/original_summary.py --check
awk -F '\t' '$4 != "pass" {print $1, $3, $4, $7}' target/original.tsv | head
awk -F '\t' '$1 == 7975' target/original.tsv
```

The [summary tool](../../tools/original_summary.py) checks every row against
the inventory and recorded diagnostics. After registering a new batch, run
`make test-original` and use `--write` in place of `--check` to refresh the
Markdown. The checker rejects missing or reordered IDs, changed labels,
invalid source locations and drift in an expected failure.

### Checking against Haskell

`make audit-original` runs the Rust checks, verifies the [generated
inputs](../data/README.md) and builds the Haskell suite in a disposable
directory with private configuration, cache and runtime paths. Both
the fixtures and the trace come from a fresh archive of the commit in
[reference.txt](../../docs/parity/reference.txt). Local edits in the
`REFERENCE` repository stay outside the audit. It requires Git, GHC, Make,
Python 3 and the pinned reference sources. See the
[baseline instructions](../../docs/parity/README.md#reproducing-the-haskell-test-count)
for the Word corpus generators and ordinary reference runs.

Open `target/original.html` after the audit. It contains a searchable copy
of the results, with both source locations on every row. Select a module,
filter by result or type an ID such as `#7975`. A source query such as
`Spec.hs:5070` finds generated cases. The source links use the two local
checkouts. Search and filtering work offline without either tree.

[original_trace.py](../../tools/original_trace.py) checks the original
source hashes before instrumenting the shared callback. It publishes the
trace only after all the Haskell predicates have passed. It captures
the original file and line by passing the GHC call stack through the test
callbacks. The 10,412 calls come from 7,945 distinct sites. 7,709 of
the 7,711 literal labels in the older index execute in this environment.
The remaining two are conditional cases described below. Use
`--unoptimized` to repeat the comparison with the `test-full` build.

```sh
python3 -B tools/original_trace.py --unoptimized
python3 -B tools/original_summary.py --check --fresh-trace target/haskell-assertions.tsv
```

`--trace PATH` checks an archived trace exactly. `--fresh-trace PATH`
also accepts changing measurements at specific IDs, including times,
memory counts and a temporary shared-memory name. The check still
compares input sizes, time limits, test order and the rest of each label.
It does not change a Rust expected result.

### Conditional cases outside the recorded IDs

- [GfxTransportSpec](graphics_io.rs) has an alternative when a shared
  memory write fails (lines 550 and 576). A separate Cargo test runs the
  probe and both payload sizes in a subprocess with a zero file size
  limit. The parent keeps its normal limits. The successful path still
  runs under IDs 5462–5469.
- [TextShapeSpec](word_shape.rs) line 745 tests STIX Two Math when present.
  The pinned Linux run has no such face. To include this extra check
  without installing a font, set `CMEDIT_TEST_STIX_MATH` to the OTF file
  when running `make test-original`. Both readers pass the original
  predicate on [2.13 build 171](https://github.com/stipub/stixfonts/releases/tag/v2.13b171)
  and fail it on [2.12](https://ctan.org/pkg/stix2-otf). The latter file
  lacks the `USE_TYPO_METRICS` bit required by the predicate. Neither
  external font is shipped or installed by these tests.

### Investigating a failure

Read the original predicate as well as its label.
The Rust results file gives the location and a compact expected/observed
diagnostic. For a boolean predicate the diagnostic records the truth value.
The notes in `known.tsv` give the observed cause. A change that still
produces the same false predicate can require fresh investigation even
when the normal suite is green. Remove an entry when its assertion passes,
then rerun the normal and strict commands.

## Adaptations and limits

- Some original types have no exact Rust counterpart. Tests compare observable
  results at the corresponding boundary. For example, folder listings can be
  supplied to the editor as driver replies, queued actions are inspected as
  typed effects, and terminal replies include their OSC terminators until
  the transfer driver strips them.
- [Inflate](inflate.rs) uses the production fixed-size and prefix decoders
  for the matching Haskell operations. Archive members require the full
  decoded byte count. The [read-only ZIP tests](archive.rs) use `for_view`
  for packages that omit all checksums. Separate tests require strict
  decoding to reject the same bytes, and recovery to reject an incorrect
  non-zero checksum or size. [Crop](crop.rs) passes image
  coordinates and the specified minimum size to the geometry routines.
  The [editor checks](crop_editor.rs) also drive the normal input path.
- The [PNG](stream_png.rs) and [JPEG](jpeg.rs) display checks call the
  same warning-bearing decoder as the editor. Raw JPEG samples and the
  normal image reader remain strict. The shared-ID fixture also has an
  independent Haskell hash over every RGBA byte.
- A [reader](readers.rs) can display a laid-out projection without owning
  a text source. Check `Document::source_buffer` for the source, and
  `buffer` for the displayed text. The encoder rejects absent sources.
  [CSV](csv.rs) distinguishes canonical record coordinates from offsets
  in the preserved source. [Highlighting](syntax.rs) uses snapshot and
  live-cache entry points for the two original cache contracts.
- [Raster](raster.rs) checks the reference's fractional colours at the
  compositor and checks the RGBA8 scene separately after rounding its
  inputs. [Layer limits](raster_limits.rs) check the float-pixel allowance
  and physical allocation peaks independently. A finished [worker](svg_view.rs)
  can leave a result queued after its computation returns.
- [Mixed dialogs](lint_settings.rs) use the small three-value Theme and
  Tab width choices supplied by the fixture. The real Settings page has
  its own menu comparison. The [terminal checks](activity.rs) inspect
  menu definitions including the temporarily hidden Terminal menu.
- [Word](word.rs) runs the short placeholder namespace from the original
  fixture and the standard Word URI. [PDF](pdf.rs) also checks corrected
  checksums alongside the original dummy trailers. A corrected fixture
  succeeding does not erase the original failure. Invalid input handling,
  wording and intentional data-preservation choices can all produce
  differences.
- The [Word corpus](word_corpus.rs) exercises 37 clean and 34 hostile
  packages, 222 file mutations and 420 individual part mutations. Set
  `CMEDIT_ORIGINAL_VERBOSE=1` to print each discrepancy. The diagnostic
  contains a count, a checksum over the ordered differences and the first
  failing input. XML validation errors remain differences even when Rust
  safely refuses the document.
- The Word reader reduces shapes and equations to paths and positioned
  text during layout. Checks inspect the resulting geometry and use
  test-only observations for intermediate values such as section starts,
  font declarations and chart axes. The VML tests pass real Word packages
  through the reader. Missing VML, SmartArt and WordArt objects are visible
  as failures. The declaration check covers font metadata that the reader
  visits and makes no claim about installed substitutes.
- The [render cache](row_oracle.rs) checks use the original styles, links
  and combining marks. ID 7975 compares 250 seeded rows as one assertion.
  The separate cache tests also compare cold and incremental Rust frames.
- [RTF scrolling](rtf.rs) uses a 50 ms minimum time allowance. Machine load
  affects timing checks. [Process statistics](stats.rs) ID 7634 estimates
  retained storage from Rust collection capacities after 100,000 samples.
  It does not measure the Haskell runtime's live heap. Use the separate
  soak tests for process-level measurements.
- [Activity](activity.rs) ID 6724 tests that the report text changes even
  though the reference predicate ends in `|| True`. [Path completion](dir_nav.rs)
  ID 9535 preserves the original weak predicate. It checks that the field
  stays open and cannot rule out a redundant listing request.
- The Linux tests exercise real PTYs, subprocesses, a private control socket,
  shared memory, `/proc`, POSIX symlinks and disposable editor state. Use a
  normal Linux environment with `/bin/bash`, `/bin/sh`, `/usr/bin/setsid`,
  Git, Python 3 and GNU coreutils, including `stty` and `dd`. The file
  tests use disposable trees on a writable volume and exercise Linux
  shared memory and file permissions. Run as an ordinary user. No
  interactive terminal or live transfer peer is needed.
- The installed-font cases use Liberation Serif, Sans and Mono, DejaVu
  Sans, Noto Sans Symbols 2, Noto Sans CJK and Nimbus Sans. See the exact
  paths in [fonts.rs](fonts.rs) and [word_shape.rs](word_shape.rs).
  Windows cross-compilation alone cannot establish a runtime pass.
