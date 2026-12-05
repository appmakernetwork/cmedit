# External linting

**Covers:** `src/Cmedit/Lint.hs`

Diagnostics from external tools (ruff, flake8, eslint, stylelint, pyright,
shellcheck). `Cmedit.Lint` is a leaf (ConfigFile imports it for the `lint`
/ `lint-<name>` keys); the driver runs tools; state is `edDiags`/`docDiags`.

## Table and detection
- Table-driven off `Lint.linters`: a tool is one row (extensions, argv,
  stdin mode, install hint, supersede link: flake8 yields to ruff).
- `detectLinters` (startup thread; `findExecutable` plus workspace
  `node_modules/.bin`), re-probed on `EffDetectLinters` (Settings open) and
  folder open; `SMLintAvail` → `lintersDetected` (refreshes Settings notes).
- **Detection executes nothing**: a `PATH` tool is often a package-runner
  shim, and running it is a download. Only the Settings probe
  (`forkDetectLinters drv True`) runs `--version`, never for what
  `Lint.mayFetchTool` recognises (corepack/npm/pnpm/yarn tree, runner by
  name, script naming one); those show `versionUnchecked`. Pinned by a Spec
  test (fake `PATH`) and `pty_pdf.py` (opening a PDF runs no program).

## Running
- Driver-initiated like `pollFs`: a fingerprint change (path, `edEditSeq`,
  lint config, availability) arms a 500 ms `registerDelay` (`LintTick`).
- Firing evaluates pure `lintRequest` (gates: `cfgLint`, plain-text doc,
  real non-`cmedit://` path; `lrCwd` = workspace root so project configs
  apply) and forks `runLinters`: stdin, tolerant `path:line:col:` parse
  (`parseLintOutput`), one gen-checked `SMLint` per pass so empty results
  clear old squiggles; `drvLintGen` supersedes.
- `runToolCapture` feeds stdin and drains stderr on forked threads (else
  deadlock once a ~64K pipe buffer fills), 10 s timeout +
  `terminateProcess`.
- Save re-lints at once, incl. save-only tools (pyright, `linStdin =
  False`, default-off): `onSaved`/`savedAll` emit `EffLintNow`.
- Diags are per-document; loads/reverts reset them. Positions go stale
  between passes, so **every consumer clamps** before indexing.

## Errors from the terminal panel (`LTerminal`)
- `LTerminal` is a `LinterId` that is **not in `linters`**: nothing runs
  it, detection and Settings never see it, `linterById` falls back to
  `terminalSource` (name "terminal"). Its diags come from a terminal
  command's output (`EditorCouple`, see `ui-chrome.md`, "Terminal panel"),
  kept per path in `pcErrDiags` and merged into `edDiags` by
  `syncTermDiags` after every batch; a lint pass replaces only its own
  tools' diags (`lintResults` keeps the `LTerminal` ones), so the two
  sources sit side by side in the squiggles, the status count and F8.
- An automatic scan (a finished command) whose paths name no existing
  file changes nothing, the status bar included; only Errors from Output
  (manual) says so. The driver looks up at most `maxErrPaths` distinct
  paths per scan.
- F8/Shift+F8 (`MANextProblem`/`MAPrevProblem`) use `problemJump` while
  terminal errors exist (across files, in error order), else the
  per-document `jumpNextDiag`/`jumpPrevDiag`.

## Rendering
- `diagSpans` widens a hit over the identifier. `expandLineCellsFrom`'s
  separate `diagOver` list ORs `attrUndercurl` and sets `styleUl` on the
  resolved style (fg/bg kept, shows through selection, continuations
  inherit).
- `Style` is a pattern synonym over 4-field `StyleU` (the `Cell`/`CellL`
  trick). `styleUl` emits SGR 58 only under `rcUndercurl` (also picks
  `4:3` over `4`).
- Line numbers tint via `gutterStyleFor`; never change gutter *width*
  (would oscillate the wrap width).
- `SZDiagnostics` status zone; `diagUnderCursor`'s message sits between the
  hover-URL override and `edStatus`. F8: `jumpNextDiag` (`pushNavIfFar`).

## Settings rows
- Rows from `nEditingSettings` (19) on: master switch, then one per table
  entry. `nEditingSettings` splits positional `applySettingRow`; a Spec
  test pins the sync.
- `Choice.chNote`: dimmed second line (`DRNote`, `thDialogDim`), "✓
  version" / "✗ not installed" plus hint. `dialogScroll` (top row from
  focus + height) is shared by `drawDialog` and hit-testing (▲/▼ markers).
