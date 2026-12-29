# Contributing to CMeDit

Thanks for your interest in improving CMeDit! Contributions of all kinds — bug
reports, fixes, features, docs — are welcome.

## Contributor License Agreement (required)

CMeDit uses a **licensing Contributor License Agreement (CLA)**. Before your
first contribution can be merged, you must agree to the
[Individual CLA](CLA.md).

You keep the copyright to your work. The CLA grants the project owner
(Benjamin Marsh) a broad license to your contribution — including the right to
distribute it under the GPL and, if ever needed, to re-license the project (for
example, to offer a commercial license). This keeps CMeDit's copyright
consistent and under single stewardship.

**How signing works:** when you open your first pull request, the
[CLA-assistant](https://github.com/contributor-assistant/github-action) bot will
comment with a link to the CLA and ask you to confirm. Reply on the PR with:

> I have read the CLA Document and I hereby sign the CLA

Your agreement is recorded once and applies to future contributions. (No paper,
no email needed.)

## Licensing of contributions

CMeDit is licensed under the **GNU General Public License, version 3**
(`GPL-3.0-only`). All contributions are made under that license (in addition to
the rights granted by the CLA above).

## Development

CMeDit is written from first principles with **no TUI framework** and **no
third-party crates**. Please keep it that way. It needs Rust (edition 2024),
a C compiler, `ar` and Make, and builds offline.

- `make`: build the optimized `./cmedit`
- `make check`: type-check everything, for quick feedback
- `make test`: the whole test suite; `make test-full` adds release mode
- `make lint`: formatting and Clippy, with warnings as errors
- `make windows-check`: type-check the Windows code from Linux
- `make pty`: drive the real binary over a pseudo-terminal

Before opening a pull request, run `make test lint windows-check`, and add a
focused regression test with each change.

**Match the surrounding design:**

- `editor::Editor` never does IO. Side effects are `Effect` values, carried
  out in `src/app`.
- Bound anything that grows with a session or comes from a file or terminal,
  and do per-frame work in proportion to the visible window.
- Never send control characters from a file to the terminal.

`AGENTS.md` and `CLAUDE.md` describe the architecture. `make soak` checks that
memory and time per edit stay flat over a long session; run it after touching
editing state, caches or background work.

## Reporting bugs

Open an issue with the terminal you're using, the steps to reproduce, and what
you expected versus what happened. For rendering glitches, the `$TERM` value and
terminal size help a lot.
