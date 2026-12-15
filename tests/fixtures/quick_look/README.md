# Quick Look fixtures

These are the original `QuickLookSpec.hs` loader inputs at the
[reference revision](../../../docs/parity/reference.txt). The ZIP
fixtures intentionally have zero CRC fields. Keep those bytes intact
for the numbered assertions. The companion checks use fresh copies
with their checksums filled in to reach the document readers.

Use `python3 -B tools/original_inputs.py --check` from the Rust repository
root to compare the fixtures with the Haskell builders. The
[exporter](../../../tools/original_inputs.py) also supports `--write`.
