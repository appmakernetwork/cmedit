# Inputs for the original assertions

Run `make check-original-inputs` at the Rust repository root on Linux
to compare these files with the Haskell working tree in `../cmedit-haskell`.
Use `make audit-original` to verify both fixtures and assertions against
the same pinned Git archive. It builds the fixture tools from scratch in
a disposable directory. Cargo tests use the committed copies directly
and work offline.

Some files contain deliberately damaged, oversized or incomplete structures.
Keep them as test inputs. Do not install the fonts, open the documents with
desktop applications, or unpack the document corpus into a working tree.

- [original_inputs.py](../../tools/original_inputs.py) builds the FontSpec,
  PdfImageSpec, PdfRenderSpec, SvgSpec, ThumbSpec and QuickLookSpec inputs.
  The controlled square and narrow fonts use FontSpec's TrueType builder.
  They give the layout tests predictable coverage and metrics. The script
  also checks the SVG colour names and the two reference tables used for
  literal searches and token runs.
- [original_rows.py](../../tools/original_rows.py) exports the generated
  cell rows from RenderCacheSpec, including styles, links and combining
  characters. These are in [rows.tsv](../original/rows.tsv).
- [original_docx.py](../../tools/original_docx.py) exports hand-built Word
  packages, equation markup, the clean documents and their text and ordinal
  results, and the hostile and mutated packages. The compressed corpus
  contains the original ZIP bytes. The Rust checks mutate the individual
  XML parts in memory.
- [original_objects.py](../../tools/original_objects.py) captures chart and
  shape input XML during the Haskell checks and records the two preset
  name lists. Missing resources stay missing.

The [reference revision](../../docs/parity/reference.txt) and
[source hashes](../../docs/parity/inventory.tsv) identify the inputs.
Keep any regenerated results under review with the original test source.
Changing a fixture can invalidate offsets, checksums and the meaning of
an assertion even if the rendered output looks similar.
