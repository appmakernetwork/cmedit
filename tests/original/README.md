# Original CMeDit assertions

Run `make test-original` at the Rust repository root. The same checks
run in `cargo test` without GHC, the other checkout or a network connection.
This is one Cargo test that collects results for many original assertions.

[The inventory](../../docs/parity/assertions.tsv) has a row for each
successful call to the Haskell test suite's central `check` callback at
[the pinned revision](../../docs/parity/reference.txt), including generated
checks. IDs follow the original execution order on Linux with the Word
corpus available. Keep repeated labels separate. The Rust column names
the test module in this directory, or `-` for an unported case. The list
of literal check names in [checks.tsv](../../docs/parity/checks.tsv)
has a different purpose and omits generated cases.

The Make target writes `target/original.tsv` with the most recent result,
the Rust test source line and any observed mismatch for each ID. A case
that never ran stays pending. [Known failures](known.tsv) still execute
and still count as failures. Each entry pins the observed difference and
gives a reason. A new mismatch, changed failure, unexpected pass, missing
test or duplicate ID fails the normal run. `make test-original-strict`
also exits unsuccessfully for any known failure.

## Adding a case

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

The [module report](../../docs/parity/results.md) uses the actual Linux run.
Each ID has one result. A loop that generates four Haskell checks gets four
IDs, and a single check that runs thousands of mutations gets one. Keep the
Cargo test count and the external PTY and cross-language replays separate.
They can overlap these checks. Pending means that no assertion has been
registered here, even when another suite exercises that feature.

Run these commands from the Rust repository root to reproduce the report
and locate the first pending cases and the first observed differences.

```sh
make test-original
python3 -B tools/original_summary.py --check
awk -F '\t' '$4 == "pending" {print $1, $2, $5}' target/original.tsv | head
awk -F '\t' '$4 == "known failure" {print $1, $3, $7}' target/original.tsv | head
```

The [summary tool](../../tools/original_summary.py) checks every row against
the inventory and recorded diagnostics. After registering a new batch, run
`make test-original` and use `--write` in place of `--check` to refresh the
Markdown. If you have the numbered Linux trace from the original run,
`--trace PATH` also checks each source file and assertion label against it.
The [baseline instructions](../../docs/parity/README.md#reproducing-the-haskell-test-count)
describe the generated Word corpus and Haskell build. An ordinary Haskell
run prints totals. The numbered trace came from recording each invocation
of the central check callback in a disposable copy. Keep that ordering when
adding coverage. Generated labels can include timings or long inputs.

To investigate an ID, read the original predicate as well as its label.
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
- [Word](word.rs) runs the short placeholder namespace from the original
  fixture and the standard Word URI. [PDF](pdf.rs) also checks corrected
  checksums alongside the original dummy trailers. A corrected fixture
  succeeding does not erase the original failure. Invalid input handling,
  wording and intentional data-preservation choices can all produce
  differences.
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
  Python 3 and GNU coreutils, including `stty` and `dd`. No interactive
  terminal or live transfer peer is needed. Some platform-specific checks
  are unavailable elsewhere. Windows cross-compilation alone cannot
  establish a runtime pass.
