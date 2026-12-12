# Embedded fonts

These are Benjamin Marsh's original CMeDit faces, used for graphics-mode
annotations and the floating tool panel. The Rust build embeds the binary
data directly. No font installation is required.

The Fine and Mono files were extracted from the reference checkout's
`src/Cmedit/FontFineData.hs` and `FontMonoData.hs` byte strings. Their hashes
match the generated headers. Sans comes from the same project's
`fontgen/out` directory, produced by `python3 fontgen/build.py --no-sheets`.
The generator and original artwork are part of the GPL-3.0 CMeDit project.

```text
0b88fa33eedb89e5f577c82a360ad241b2c1edd0345ae817bcb5c27ef98e0ac4  CMeDitFine-Regular.ttf
7196fb639742207dec4d81d74ecf3600da7b6b5fce452aad715c8542f9a10402  CMeDitMono-Regular.ttf
b5396478f780e5d8d11f1056333e95f2075b575bc6077874e41437f03f801e72  CMeDitSans-Regular.ttf
```
