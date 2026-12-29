# Agent brief template

A starting point for briefing an implementation, fix or review agent on
CMeDit. Copy what applies into the task prompt, or into a shared brief file
that several agents read. Drop what doesn't apply. `CLAUDE.md` ("Working on
large changes") explains why each part is here. The agent loads `CLAUDE.md`
by itself, so don't paste it in.

---

## Task
<One paragraph: what to build or fix, and why. Name the plan document and
plan number if there is one.>

**Standard:** <release level | working prototype | investigation only>.
Whatever the standard, it is met at the gate this agent owns (below), not by
running everything after every edit.

**Already established, don't re-derive:** <decisions made, approaches ruled
out, measurements already taken>.

**Out of scope:** <what not to touch>.

## Where to work
- Worktree: `<path>` on branch `<branch>`. Don't build in or edit the main
  checkout or other worktrees: other agents or sessions may be using them.
- Scratch space: `<~/.cache/cmedit-work/<task>/>`. `/tmp` is RAM on this
  machine. Set `TMPDIR` for tools that use mktemp.
- Concurrent agents: <n>. Build with `make JOBS=<cores / builders>`. Run
  big-file or timing-sensitive PTY suites one at a time
  (`flock ~/.cache/cmedit-work/pty.lock ...`).
- Commits: <commit on this branch when each unit passes | leave changes
  uncommitted for the orchestrator>. Either way, the final report names
  what is uncommitted.

## Read first
- `docs/architecture/<subsystem>.md`. For a long note, read its headings,
  then the sections the change touches.
- `<specific sections of the plan document, by heading>`. Don't read whole
  plans, and don't read whole large modules (`App.hs`, `Editor.hs`); grep
  and read the relevant ranges.

## Verification you own
- While iterating: `make check`.
- Before reporting: `make test`, plus these PTY scenarios: <list, or "the
  ones covering what you changed">.
- <Only if this agent owns a gate: `make test-full`, `make windows-check`,
  and the full PTY suites for <subsystems>.>
- If a test fails intermittently, find out why. Report it as a bug with what
  you learned; don't re-run it until it passes.

## Docs in the same change
- In the subsystem note: rule changes only, not history.
- The user manual (`Cmedit.Manual`), config help and Settings, if the
  change is user-visible.
- In the plan document: decisions, measurements and what was deliberately
  left out. Test counts go in the commit message or report, not the plan.

## For review agents
- Review: <diff range / commit / files>. The implementer reported
  <test results> on commit `<hash>`; don't re-run them on the same commit
  unless something looks wrong.
- Classify each finding as **blocker**, **should-fix** or **nit**, with
  file:line and a concrete failure scenario. Mark findings about code that
  predates this change as such.
- For a re-review: check the fixes and the code they touch, not the whole
  feature again.

## Report (your last message)
Under <N> words:
- what you built or found;
- key decisions;
- files touched;
- what you ran and on which commit (don't claim a pass you didn't see);
- known limitations;
- what is uncommitted or unmerged.
