# Working on CMeDit Rust

- The sibling Haskell repository is a read-only reference. Check its tests,
  architecture notes and completed plans before porting a subsystem. Keep the
  port independently buildable with Cargo offline. Preserve direct ANSI/VT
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
