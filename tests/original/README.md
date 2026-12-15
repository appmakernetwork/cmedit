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
