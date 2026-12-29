# Working on CMeDit

- CMeDit was written in Haskell up to 0.17.0. That version is kept on the
  `haskell` branch and is a read-only reference: check its tests and
  architecture notes when behaviour is in question. Keep the editor
  buildable with Cargo offline, with no third-party crates. Preserve direct ANSI/VT
  terminal handling, a deterministic editor core and typed IO effects.
- Use character indexes for buffer positions, byte offsets at UTF-8 boundaries,
  cell coordinates for terminal layout. Share geometry with mouse hit testing.
  Never emit user-provided control characters as terminal commands.
- Bound retained state, work per frame and input from untrusted files or
  terminals. Treat time, peak memory and retention as correctness properties.
- Check git status first. Add focused regression tests with each feature, then
  run make test, make lint and make windows-check. Verify interactive changes
  with make and a real PTY, including a terminal that ignores all probes.
  Document what was actually tested and any remaining gaps in README.md.
- Keep performance comparisons reproducible. Use optimized binaries and
  disposable configuration, cache, home and document directories.
- Run `make verify parity-extended` before broad parity claims. The PTY
  suites need Linux, Python and Pillow, a built reference checkout and
  disk space for cancellation fixtures. Keep the real clipboard, socket
  directories, XDG configuration and shell startup files isolated.
- The picture base and its history are separate from the text buffer.
  Publish worker results only after checking their target and revision.
  Keep image exports out of the text journal. Terminal graphics must have
  a usable fallback when a probe is ignored.
