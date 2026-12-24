# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

@AGENTS.md

## What this is

A Rust port (edition 2024, no third-party crates, builds offline) of CMeDit,
a modeless terminal text editor written in Haskell. The Haskell original lives
read-only at `../cmedit` (override with `REFERENCE=...`) and is the
behavioural oracle. The port runs under its own name and keeps separate state
(`~/.config/cmedit-rs`, `~/.cache/cmedit-rs`).

## Commands

```sh
make                 # release build, copies binary to ./cmedit-rs
make test            # cargo test (unit, integration and all original assertions)
make lint            # cargo fmt --check + clippy --all-targets -D warnings
make windows-check   # cargo check --target x86_64-pc-windows-gnu --all-targets
make test-full       # make test plus the release-mode suite
```

The Makefile exports `CARGO_NET_OFFLINE=true`. Pass `--offline` when you call
Cargo directly.

Run a single test:

```sh
cargo test --offline --test edit selection_copy_and_undo          # tests/edit.rs
cargo test --offline --lib buffer::tests::some_name               # unit test in src/
cargo test --offline --lib original::reference_assertions -- --exact --nocapture
make test-original                                                # same, writes target/original.tsv
```

`#[ignore]` tests compare against the Haskell build. `make oracle` (needs
GHC and `../cmedit`) builds `target/hs-oracle` before they can run, for
example `make parity-menu`. Python PTY and parity scripts live in `tools/`.
Run them through their Make targets (`make pty`, `make pty-terminal`,
`make pty-picture`, `make parity`, `make verify`, `make parity-extended`,
and so on). They use `tools/pty_session.py`, which isolates HOME. Several
need Pillow, Xvfb, xdotool, Kitty, Ghostty or XTerm. See README.md
"Verification" for what each target covers.

## Architecture

**Deterministic core, typed effects.** `editor::Editor` (`src/editor.rs`,
with one submodule per feature under `src/editor/`) is a pure state machine:
`update(Key) -> Vec<Effect>`. It never touches files, the terminal, the
clipboard or threads. `Effect` (defined in `src/editor.rs`) lists every
request for IO. Integration tests in `tests/*.rs` drive it directly by
feeding bytes through `input::Decoder` and checking the returned effects
and the document state.

**IO driver.** `src/app.rs` and `src/app/*` interpret effects between keys,
own the background workers (loader, workspace search, lint, Git, pagination,
photo and picture rasters, vector rendering, file transfer, journal and
session store), and repaint once per input batch. Workers publish results
only after checking the target document and revision. Replacing a worker
drops the old receiver and cancels its producer.

**Rendering.** `src/render/` composes frames without side effects and
writes differential ANSI/VT output. Its layout geometry is also used for
mouse hit testing. Graphics overlays (Kitty, sixel, cell fallback),
graphical text strips and native window damage tracking also live here.

**Platform.** OS calls live only in `src/platform/`. `build.rs` compiles
`src/platform/posix.c` (terminal ABI) and on Linux `src/platform/gui.c`
(direct Wayland/X11 clients) into a static `libterm.a`. Windows variants
are selected with `#[path = "*_windows.rs"]`.

**Text model.** `src/buffer/` is a persistent UTF-8 AVL rope with a
separate geometry/wrap cache. `src/document.rs` holds per-document state
and the viewport. Keep the three position units apart: character positions
(`buffer::Pos`), byte offsets and display cells (`src/width.rs`).

**Other subsystems.** `formats/` contains the decoders (PDF, DOCX, office
and ODF, RTF, SVG, the PNG/JPEG/WebP/JXL/GIF image codecs, DEFLATE and ZIP).
`vector/` has the rasterizer and font readers with hinting. `vt/` is the
integrated terminal emulator. `csv/` handles the table view over the rope.
`picture/` is the image editing model, whose history is separate from the
text buffer. `settings.rs` holds the table of every config option.
`src/help.txt` is the `--help` text and `docs/manual.md` is the built-in
manual.

**Fonts.** `fontgen/` is the Python generator for the nine embedded CMeDit
faces in `assets/` (diverged from the reference's copy). After changing a
glyph run `make fonts` (checks stroke joins with `fontgen/check_joins.py`,
rebuilds reproducibly, replaces the assets); `make check-fonts` verifies.

## Original-assertion port

`tests/original/` is compiled into the library as the `original` test
module (`#[path]` in `src/lib.rs`). It ports all 10,412 assertions from the
Haskell suite, each with a numbered ID (`t.eq(id, actual, expected)` /
`t.ok(id, pred)`). Many modules re-export `original_*` items under
`#[cfg(test)]` for it. `tests/original/known.tsv` lists accepted
exceptions and is currently empty. A new mismatch, an unexpected pass or a
missing ID fails `cargo test`. Follow `tests/original/README.md` to add or
change mappings, using `make map-original`.

## Where to look first

- `docs/parity/README.md` has "Where to work", a table mapping each Haskell
  module to its Rust entry points and known gaps, as well as "Contracts to
  keep" and "Limits worth testing". Read the relevant rows before you change
  a subsystem.
- README.md is the user-facing record of behaviour and of what has been
  verified. Update it when behaviour or test coverage changes.
- `docs/benchmarks/README.md` explains how measurements are reproduced.
