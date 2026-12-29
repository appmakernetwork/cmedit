# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

@AGENTS.md

## What this is

CMeDit, a modeless terminal text editor in Rust (edition 2024, no third-party
crates, builds offline). Every decoder, the renderer and terminal control are
hand-written; keep it that way. Up to 0.17.0 it was a Haskell program, which
lives on the `haskell` branch and is the behavioural oracle for the parity
tools. `make reference` checks it out at `../cmedit-haskell` and builds it
(override with `REFERENCE=...`). Settings, sessions and journals share the
paths and formats of those versions: keep reading them.

## Commands

```sh
make                 # release build, copies binary to ./cmedit
make test            # cargo test (unit, integration and all original assertions)
make lint            # cargo fmt --check + clippy --all-targets -D warnings
make windows-check   # cargo check --target x86_64-pc-windows-gnu --all-targets
make test-full       # make test plus the release-mode suite
make static          # fully static ./cmedit, as shipped
make release         # release assets: tarball, .deb, .rpm (packaging/RELEASING.md)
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
GHC and `../cmedit-haskell`) builds `target/hs-oracle` before they can run, for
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
- `docs/plans/` holds design plans. Those up to 0052 were written for the
  Haskell editor; its architecture notes and bench harnesses are on the
  `haskell` branch.

## Working on large changes

Big asks are normal here: new subsystems, multi-section plans built by
several agents, optimisation campaigns, and "release level" work. How much
to ask for, and the standard, is the user's call. These notes don't lower
that bar. They keep a big job from stalling. What stretches big jobs is
mostly usage limits, not compile time: every limit hit idles the whole
session for hours and kills the agents that were running. Measured over
two weeks, an average agent turn re-read about 200k tokens of context, and
much of that came from avoidable reading, re-verification and review loops.

**Scale verification to the stage of the work; the standard is met at the
gates.**
- **While iterating:** run `make check`.
- **Each finished piece of work or fix round:** run `make test`, plus the
  PTY scenarios that exercise what changed.
- **At a gate** (a merge, the end of a plan section, a release candidate),
  run the full set once:
  - `make test` and `make lint`;
  - `make test-full` after touching histories, caches, editor state or
    background jobs, and always before a release;
  - `make windows-check` after driver-level or platform changes;
  - every PTY suite of the subsystems touched.

Don't re-run a suite on an unchanged tree for reassurance. Note the commit
it passed on; a reviewer checking the same commit need not repeat it unless
something looks wrong. A test that fails intermittently is a bug: fix it
when it first shows up instead of re-running until green. Don't run
timing-sensitive PTY suites while another agent is compiling.

**Keep context lean.** Every turn re-reads the whole context, so its size,
not the number of tool calls, is what spends the limit.
- Grep and read the relevant range, not whole large modules (some
  run to thousands of lines). Read a long doc by its headings
  (`grep -n '^#'`) and then the sections you need.
- Batch independent reads and searches into one command.
- Trim command output to what answers the question: `| tail`,
  `grep -E 'error|FAIL|Passed'`.
- Wait for background work by its completion notification, not by `sleep`
  or polling loops.
- Screenshots are costly; look at the ones that decide something.

**Delegating to agents.**
- **Brief like a peer.** Give the goal, the worktree, the scope, what has
  already been ruled out, which verification stage the agent owns, and how
  to report. `docs/plans/agent-brief-template.md` is a starting point.
- **Fresh agent or resume?** Between rounds of work with the same agent,
  consider whether handing the branch, the review findings and a short state
  note to a fresh agent makes more sense than resuming one whose context is
  already above about 250k tokens. Resuming keeps hard-won understanding;
  a fresh start is cheap (agents re-orient in minutes) and every turn after
  it costs a fraction.
- **Parallel lanes** suit features in different subsystems. Features that
  all edit `src/editor.rs`, `src/app.rs`, `docs/manual.md` or one shared PTY
  harness merge painfully. Order those one after another, or merge `main`
  into each lane often. More lanes also spend the usage limit faster.
- **Leave work recoverable and visible.** Before a session or an agent
  stops, either commit it on a named branch (where commits are authorised)
  or say exactly which worktree holds uncommitted changes, and what is still
  unmerged into `main`.
- **Spanning several limit windows.** When a big ask will likely take more
  than one usage-limit window, say so early. Order the work so each window
  ends at a reviewable, recoverable point.
- **After a limit hit or restart,** first list which agents died and what
  each left (worktree status, last commit). Then continue from that state
  instead of redoing it.

**Reviews.** Independent reviews earn their cost: every recent plan's
review found real bugs (security, data loss, freezes, leaks). To keep the
rounds bounded:
- Sort findings into blocker, should-fix and nit.
- Fix blockers and should-fixes each round. Collect nits for one pass at
  the end, or record them as follow-ups.
- A re-review checks the fixes and what they touch; it does not re-review
  the whole feature. The loop ends when a round finds nothing above a nit.
- Findings about code that predates the change are follow-ups unless they
  are blockers.

**Measure a numeric target against its own reference first**, such as a
pixel difference from LibreOffice or a timing bar. That shows the noise
floor and whether the bar can be met, before anyone works toward it.

## Marketing & documentation website

A separate repo at `~/work/appmakernetwork` (served at
https://appmakernetwork.com, where the in-app Help links point). Its
`cmedit/` directory holds `index.html`, `manual.html` (keep in sync with
`docs/manual.md`) and `whitepaper.html`. For website work, read
`~/work/appmakernetwork/CLAUDE.md` first and work there directly (plain static
HTML, no build step, Cloudflare Pages deploys on push to `main`, pretty-URL
rules, pages not to be restyled as a side effect); this repo stays the source
of truth for what the editor does.
