# 0046 — Integrated terminal panel

**Theme:** capability — a shell inside the editor, coupled to it more tightly
than a terminal in a box
**Status:** ✅ **DONE** for stages 0–4 (shipped 2026-12-06); stage 5 stays
open by design. The text below is the plan as written on 2026-12-02. Its
size and day figures were estimates, and the measured ones are under
"Outcome".
**Verification:** `make test` and `make test-full` (**8 363 passing,
0 failed** at `-O1` and `-O0`), `make windows-check` clean,
`docs/plans/bench/pty_term.py` (10 scenarios) and `pty_term_couple.py` (8)
passing on the `make static` binary.

## Outcome

- **Built:** stages 0–4. That is the host split, a shell-grade panel with several
  terminals, full-screen programs (alternate screen, DECSTBM, mouse and
  bracketed-paste pass-through, the kitty keyboard protocol towards the
  child, focus and colour queries, synchronized output), and the coupling of
  §6. Coupling here means nonce-authenticated shell integration for bash, zsh
  and fish, command blocks, links, errors into the problem list, Filter /
  Send Selection / Open Output, Rerun on Save, and a control socket for
  `cmedit file`, `$EDITOR=cmedit --wait` and `cmd | cmedit -`. It also
  includes the live **Terminal Activity** document (§7). About
  10 100 lines in 15 modules, plus 4 100 lines of specs. The design and its
  invariants are in `docs/architecture/terminal.md`. The frozen interfaces
  the packages were built against are in `0046-contracts.md`.
- **Measured:** the emulator parses about 90 MB/s and holds 10 000 lines of
  120 columns in 1.17 MiB (target 1–3 MiB). With the panel closed, `.text` grew
  52.5 → 54.9 MB and idle RSS 34.3 → 36.3 MB against 0.14.1. That misses the
  "under 400 KiB" target of §8. Most of the excess came from inlined
  rebuilds of the 118-field `Editor`; never-inlined setters and
  `-funfolding-use-threshold=20` cut the panel's hub modules from 3.88 to
  1.39 MB. An idle shell in the open panel costs CPU within the noise. A
  60 KB–200 KB paste into a child that does not read no longer blocks the
  loop (per-pty writer thread). Typing latency with a 1500-process tree
  running is at most 69 ms.
- **Not verified live:** zsh and fish integration (only bash is installed
  here); the host-split commands of Stage 0 (no tmux, Zellij, WezTerm or kitty
  on the build machine; the forms are still from memory); desktop
  notifications; `vttest`/`esctest` (not installable offline).
- **Open (stage 5):** re-wrap of scrollback on resize (rows are truncated),
  ConPTY on Windows (the panel reports itself unavailable there), macOS
  process statistics, the conformance sweep.
**Depends on:** nothing. Benefits from `0040` (diff view) and `0015`
(workspace index) but needs neither.

---

## 1. Goal

A panel under the document area that runs the user's shell, toggled on when
wanted, taking roughly the bottom quarter to third of the screen by default
and resized by dragging its top edge, as the explorer's divider is.

The target is **VS Code's panel for fidelity** (`vim`, `htop`, `tmux`, `less`
run correctly; mouse, true colour, scrollback, select/copy, links, several
terminals) and **better than VS Code for coupling**, because cmedit owns the
emulator, the scrollback and every view the output could open in.

Why it fits: over SSH a second window is expensive, and the alternative today
is tmux or leaving the editor. A terminal serves "best editor on a small
server" more directly than language servers would (a language server costs
several hundred MiB and undoes plan `0045`).

Non-goals: a tmux replacement (no detach/reattach across editor exits — see
§11), passing inner programs' pixel graphics through, a GUI.

## 2. What already fits

- **Layout.** Every view reads its height from `computeLayout`
  (`loTextHeight`); the explorer already shifts the other axis
  (`loContentLeft`). The panel is the same idea: a `loPanelH` that every
  draw and hit-test already respects by using the layout.
- **Rendering.** The panel draws into the same `Screen` grid, so the frame
  diff, wide-glyph continuation cells, `cellComb` and `sanitizeGrid` apply
  unchanged. `sanitizeGrid` is also the security backstop (§9).
- **Pure core.** Shell output arrives as events folded through `update`, as
  job results do. Spawn / write / resize / signal are `Effect` constructors.
- **Dependencies.** None new. The pseudo-terminal is a small addition to
  `cbits/cmedit_term.c`; the platform split is `Cmedit.Term`'s as usual.

## 3. Architecture

```
platform/*/Cmedit/Term.hs   ptySpawn, ptyWrite, ptyResize, ptySignal,
  + cbits                   ptyForeground, procSample        (IO, per OS)
src/Cmedit/Vt.hs            parser: bytes -> [VtOp]          (pure, hot)
src/Cmedit/VtScreen.hs      grid, modes, alt screen, scroll
                            regions, scrollback              (pure, hot)
src/Cmedit/VtKeys.hs        Key/mouse -> bytes for the child (pure)
src/Cmedit/TermPanel.hs     panel state, command blocks,
                            selection, stats history         (pure)
EditorState / Editor        edPanel, layout, focus, handlers,
                            Effects, menu entries            (hub)
Render                      drawTermPanel
App                         reader thread per pty -> queue,
                            perform for the new Effects,
                            sampling timer, control socket
```

- `Vt`/`VtScreen` are **hot loops: full `-O2`, no cold-module pragma**
  (CLAUDE.md, "Code size is resident memory"). `TermPanel`, `VtKeys` and the
  hub code are cold and carry it.
- **Global UI state, not per-document**: `edPanel` does not go through
  `captureDoc`/`restoreDoc`.
- **Output path.** One reader thread per pty does a blocking read and posts
  chunks to a bounded queue; the event loop drains it with the key batch,
  feeds the pure emulator, repaints once. The queue bound is the back
  pressure: a full queue stops the reader, the kernel pty buffer fills, the
  child blocks. Nothing unbounded sits in the heap.
- **The emulator is a pure function** `feed :: ByteString -> VtScreen ->
  (VtScreen, [VtReply])`, where replies (cursor position, device attributes)
  become `EffPtyWrite`s. That makes it unit-testable byte-for-byte without a
  pty, and replayable.
- **Scrollback is a document from day one** (§6.2): a bounded `Seq` of
  packed rows pushed through `History.pushHist`, each row detached, with
  command-block boundaries stored beside it. Retrofitting this is the
  expensive mistake to avoid.

## 4. Stages

Each stage ships something usable and none is thrown away by the next.

### Stage 0 — "Open Terminal Here" by delegation (1–2 days)

Ask the host to split its own window: tmux (`$TMUX`, `split-window -v`),
Zellij, WezTerm (`wezterm cli split-pane`), kitty (`kitty @ launch`, only
with remote control enabled), Windows Terminal (`wt split-pane`). One
`EffHostSplit`, started in the workspace folder. Perfect fidelity, about a
hundred lines, but not our panel: no coupling, patchy coverage. Worth doing
first and keeping afterwards as an option. The command forms are from memory
and need checking against each host.

### Stage 1 — Shell-grade panel (8–12 days)

- pty spawn on POSIX (`posix_openpt`, `setsid`, `TIOCSCTTY`, `execve` of
  `$SHELL`), resize (`TIOCSWINSZ`), child reaping.
- Parser and primary screen: cursor movement, SGR including 256 and true
  colour (mapped down through the existing theme/colour capability path),
  erase, insert/delete, tabs, autowrap, wide and combining characters via
  `Cmedit.Width`, UTF-8 with malformed-input handling.
- Replies: DA1, DSR cursor position, at minimum.
- Panel chrome: toggle key, focus key, draggable top edge, default height
  from config, last height remembered, maximise toggle.
- Scrollback with wheel/PageUp scrolling, mouse selection and copy.
- `$EDITOR` coupling (§6.1) — in the first version on purpose.
- Quit flow: confirm when a child is still running; SIGHUP on close.

Runs: a shell prompt with line editing, `make`, `git`, `grep`, test suites.

### Stage 2 — Full-screen programs (8–12 days)

- Alternate screen, scroll regions (DECSTBM), origin mode, saved cursor,
  application cursor/keypad modes, insert mode, character sets (line
  drawing), cursor shape, synchronized output (2026).
- Mouse reporting pass-through (X10, SGR 1006, motion modes), bracketed
  paste, focus events.
- Kitty keyboard protocol towards the child (at least "disambiguate").
- Remaining queries: OSC 10/11 colours, XTVERSION, DECRQM, XTWINOPS size.

Runs: `vim`, `less`, `htop`, `tmux`, and **cmedit inside cmedit** — the
acceptance test for this stage (§10).

### Stage 3 — Coupling (6–10 days)

Shell integration and everything in §6 not already shipped: command blocks,
output opening in views, errors into the lint list, buffer-to-shell,
rerun-on-save, several terminals as tabs in the panel.

### Stage 4 — Process analytics (3–5 days, Linux)

§7.

### Stage 5 — The long tail (open-ended; budget 8–12 days, then as reported)

Re-wrap of scrollback on resize, `vttest`/`esctest` conformance sweep,
Windows via ConPTY (`CreatePseudoConsole`, about 500 lines of FFI in
`platform/windows`), macOS process stats, obscure modes as programs turn
them up. xterm still gets fixes after forty years; this stage never fully
closes and should be driven by reports, not by the specification.

**Totals (estimates):** 6 000–9 000 lines of Haskell plus tests for stages
1–3 and 5, about 500–800 more for stage 4, about 1 000 for shell
integration. For scale: PDF is 8 400 lines, JPEG XL 8 300, the DOCX page
view 19 700. Roughly 35–50 days end to end; stages 0–2 alone, 17–26.

## 5. Panel behaviour

- **Toggle** shows/hides the panel without killing the shell. **Focus key**
  moves between document and panel; it is the one key the child can never
  receive, so it must be configurable and should not be a key shells use.
- **Height**: default from a `terminal-height` config key (a fraction),
  dragged by the top edge like the explorer divider, clamped so the document
  keeps a minimum number of rows; maximise/restore.
- **Input when focused**: everything except the focus key, the toggle and a
  small documented set goes to the child. Menus stay reachable by mouse and
  by the menu key.
- **Config** (each needs the usual `Config`/`applyKey`/`settingsSpec`
  rows): `terminal-shell`, `terminal-height`, `terminal-scrollback`
  (lines, bounded), `terminal-integration` (on/off).
- **Read-only views** are unaffected; the panel is not a view mode.

## 6. Coupling: where this beats a terminal in a box

1. **The outer editor is `$EDITOR`.** The panel exports `CMEDIT_SOCKET`;
   a `cmedit` started inside it (and `$EDITOR`/`$VISUAL`, set to
   `cmedit --wait`) connects to the outer instance over a Unix socket and
   asks it to open a tab, blocking until that tab is closed when `--wait`.
   `git commit`, `crontab -e`, `cmedit file` open in the editor you are in.
   Small protocol: open path [line], wait/close. Stage 1.
2. **Scrollback is a real document.** Existing regex find, keyboard
   selection, save, "open output as a tab". Stage 1 structure, stage 3 UI.
3. **Command blocks.** With OSC 133 marks (prompt start, command start,
   command end + exit status) each command is a foldable block with
   duration and status; keys jump between commands; failures are marked on
   the scroll bar. Stage 3.
4. **Output opens in the right view.** A path in output is a link (reuse
   `Cmedit.Link`); activating it goes through `classifyFileWith`, so a PDF,
   DOCX, image or CSV opens in its view. `cmd | cmedit -` from inside the
   panel lands in the outer editor (CSV table view for tabular output).
5. **Errors feed the lint machinery.** `file:line:col` in a block's output
   becomes diagnostics in the same list the linters use, with next/previous
   error keys.
6. **Buffer to shell.** Send selection or line to the terminal (REPLs);
   filter the selection through a command and replace it.
7. **Rerun on save.** The last command (or a pinned one) reruns when a file
   is saved; pass/fail in the status bar.

Shell integration is injected for bash, zsh and fish through environment
(`PROMPT_COMMAND`, `ZDOTDIR`, `XDG_DATA_DIRS`) and must be off-switchable.
Without it, items 1, 2, 4, 6 still work and command boundaries degrade to
the foreground-process-group heuristic of §7.

## 7. Process analytics

The editor is the shell's parent and holds the pty master, so it can see and
control what runs there.

| Feature | Source | Limit |
|---|---|---|
| What is running | `tcgetpgrp` on the master | none; any shell |
| Run time per command | foreground group leaving and returning to the shell | none |
| Exit status, command line | OSC 133 | needs integration |
| Live CPU and memory | `/proc/<pid>/stat`, `status` for the foreground group's tree, ~1 Hz | Linux first |
| Peak memory per command | `VmHWM` while sampling | misses commands shorter than a sample |
| Interrupt / terminate / kill / pause / resume | signal to the foreground group | not other users' processes (`sudo`) |

- **UI**: panel header shows command, elapsed, CPU, memory and a
  block-character sparkline; each command block keeps duration, status and
  peak memory; a context menu on the header offers the signals and the
  process tree; a long command finishing while the panel is hidden or the
  terminal unfocused raises the existing notification hint.
- **Cost rule**: sampling runs on a timer only while the panel is visible
  and a command is running. Never on the per-batch path.
- **History is bounded** (`pushHist`), as everything that grows with session
  length must be.
- **Optional upgrade**: one cgroup per command (`systemd-run --user
  --scope`) gives exact peak memory and catches detached processes. Not the
  baseline; many servers will not allow it.
- **Blind spots**: inside `ssh` only the local client is visible; a process
  that calls `setsid` leaves the foreground group.
- **Other platforms**: macOS needs `proc_pidinfo`; Windows job objects
  report peak memory exactly. Both live in `Cmedit.Term`.

## 8. Performance and memory

- **Closed panel costs code only**: target under 400 KiB of `.text`, no
  heap. Measure RSS as in `0045` before and after.
- **Open panel**: a row is a packed array, not a list of `Cell`s. Target
  1–3 MiB for a 10 000-line scrollback; judge by `VmHWM`.
- **Flood** (`yes`, `cat` of a huge file): bounded queue, emulator fed in
  chunks, one repaint per batch, a frame budget so keys stay responsive.
  Bench: `time cat 100MB.txt` in the panel against the same in xterm, and
  key-to-screen latency in the document while the flood runs.
- **Strictness**: grid writes are strict; `Text`/`ByteString` kept in
  scrollback is copied, never a slice of a read buffer.

## 9. Security and robustness

- **Never forwarded to the real terminal**: the child's OSC 52 (clipboard
  write), title changes, OSC 8 targets and anything unrecognised. Clipboard
  write may become an opt-in setting later. `sanitizeGrid` remains the last
  line.
- **Hostile output is bounded**: caps on parameter count and length, OSC/DCS
  string length, tab stops, scrollback; malformed sequences are dropped, not
  errors. Fuzz the parser (`feed` is pure).
- **Control socket**: in the user's runtime directory, mode 0600, path
  unguessable, accepts only "open this path" and "close"; it must not
  become a way to run commands.
- **Shell integration scripts** are written to a private directory and are
  inert if the user's own rc files fail.
- **Lifecycle**: SIGHUP to the child's group on close and on editor exit
  (including the `bracket` teardown and SIGTERM/SIGHUP paths); zombies
  reaped; the journal and session restore do not restore a terminal (they
  may restore that the panel was open, with a fresh shell).

## 10. Testing

- **Unit**: `feed` over recorded byte streams against expected grids —
  hand-written cases per sequence, plus captures from real programs.
- **Conformance**: `vttest` and `esctest` driven through the PTY harness,
  if they can be installed on the offline build machine (unchecked).
- **PTY integration** (`docs/plans/bench/pty_term*.py`): open panel, run
  commands, resize by drag, focus round trip, `$EDITOR` round trip, kill a
  runaway process, flood.
- **Acceptance per stage**: stage 1, a shell session building this repo;
  stage 2, cmedit inside cmedit with mouse and (where answered) the kitty
  keyboard protocol — the inner copy falls back to half-block images since
  no graphics reply is given; stage 4, peak memory of a known allocator
  program within one sample's error.
- `make windows-check` after every driver or platform change; on Windows
  the panel is compiled out behind a `Term` capability until stage 5.

## 11. Open questions

1. **Focus key.** Candidates need checking against what terminals actually
   deliver; with the kitty protocol more are available than without.
2. **Split views first?** A side-by-side document split is self-contained
   and missed sooner by people coming from VS Code. Layout work overlaps
   (both add a second pane to `computeLayout`), so the order matters less
   than doing the layout change once for both.
3. **Detach/reattach.** Keeping shells alive across an editor exit needs a
   separate server process. Out of scope here; if wanted, it is its own
   plan and changes §3's ownership model, so decide before stage 1.
4. **Re-wrap on resize.** Truncate first (as many emulators do); re-wrap is
   stage 5 and needs soft-wrap flags stored per row from stage 1.
5. **Stage 0 on its own.** It may cover enough of the server case (with
   tmux) to change the priority of the rest.

## 12. Risks

| Risk | Mitigation |
|---|---|
| The long tail of emulation never ends | Stage boundaries by program class; conformance suites give a number; stage 5 is report-driven |
| Hot-path regressions in the document while output floods | Bounded queue, frame budget, latency bench in §8 |
| Code size raises idle RSS (`0045`) | Only `Vt`/`VtScreen` at full `-O2`; measure per stage; link ordering already handles cold code |
| Windows diverges | Platform API fixed in stage 1 with a stub; ConPTY in stage 5 |
| Focus key collides with user habits | Configurable; shown in the panel header |
| Security surface (socket, forwarded sequences) | §9 allow-lists; nothing forwarded by default |
