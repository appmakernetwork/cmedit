# Thumbnail fixtures

These are byte-for-byte inputs from `test/ThumbSpec.hs` at the revision in
[reference.txt](../../../docs/parity/reference.txt). The damaged-input
tests cut or flip bytes at particular offsets. Recompressing the fixtures
changes which headers and payloads those tests cover. The JPEG XL input
already exists at `../images/JxlLossy.jxl`.

Use `python3 -B tools/original_inputs.py --check` from the Rust repository
root to compare the fixtures with the Haskell builders. The
[exporter](../../../tools/original_inputs.py) also supports `--write`.
