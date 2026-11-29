# Crash journal, session restore, session snapshots

**Covers:** `src/Cmedit/Journal.hs`, `src/Cmedit/ConfigFile.hs`, `docs/plans/bench/pty_session.py`

`Cmedit.Journal` mirrors unsaved buffers to `~/.cache/cmedit/journal`;
session restore (`Cmedit.ConfigFile`) brings back the open-file arrangement;
snapshots let a restore offer content as it was left.

## Privacy: the `journal` key governs ALL cached document content
- Both the journal of modified buffers *and* the clean-exit snapshots of
  every open doc (`~/.cache/cmedit/snapshots`, plan 0030). Anything new that
  caches content goes behind it and says so in `configKeysHelp`, the
  Settings hint and the manual; a second switch would leak for a user who
  turned journalling off to edit secrets.

## Journal structure
- Format, naming, four-case recovery decision (`classifyJournal`): pure leaf.
- Pure spine: `journalableDoc`/`journalOf`/`journalRequests`/
  `journalLiveKeys` (EditorState + EditorDoc).
- All IO driver-side, like the linter: `JournalTick` armed by
  `maybeArmJournal` when `journalFingerprint` moves.

## The six journal invariants
1. **Never endangers the real file.** Own directory only, temp file then
   `renameFile`; save path untouched; every op in `try`, a failure is one
   status note (`drvJournalWarned`), never a dialog or block. Dir is `0700`
   via `Term.setPrivateMode` (platform layer, since `src/` is portable).
2. **Removal is derived, never announced.** After every batch
   `sweepJournals` deletes anything in `drvJournals` (journals *this
   session* wrote or adopted) not in `journalLiveKeys`. So save/close/
   Revert/undo-to-clean/`journal = off` need no `EffDropJournal`, and no
   future save path can forget. Only explicit effects: `EffDropJournals`
   (Discard), `EffAdoptJournals` (Recover). Keep for later emits nothing;
   nothing outside `drvJournals` is ever deleted.
3. **Staleness is per document**, because global `edEditSeq` would rewrite
   every journal on any edit. `edDocSeq` (bumped beside `edEditSeq` in
   `afterEdit`/`undo`/`redo`, also in `csvMod`, which `edEditSeq` misses,
   and on `replaceInOpenDocs`' inactive branch) vs `edJournalSeq` (on
   disk). These and `edDocId` are per-doc fields (see CLAUDE.md).
4. **A CSV journals its table** via `journalTextOf` (per-doc
   `syncCsvToBuffer`, which only sees active fields). Bufferless views and
   `cmedit://` paths never journal.
5. **Untitled buffers need a stable id** (zipper positions shift):
   `edDocId` from monotonic `edNextDocId` (only `doNew`/`newEditor`), file
   `untitled-<id>.cmj`. `seedJournalIds` at startup pushes the counter past
   untitled journals on disk, so a new buffer cannot overwrite a kept one.
6. **Write-behind is traffic-bounded, off the UI thread, and the *pass* is
   spaced, not the debounce** (a whole-buffer journal on a fixed tick
   floods `~/.cache`; plan 0027).
   - Pure `journalDelayUs :: Int -> Int`: `journalBudgetBps` (2 MB/s) over
     `journalPendingBytes` (stale docs only, from `bufChars`, never by
     serialising); floor 2 s, ceiling 30 s (past that it fails its job).
   - A **rate floor, not a longer debounce** (a debounce resets per key, so
     steady typing would journal nothing). `maybeArmJournal`: first write
     after quiet lands one 2 s debounce later; a pending timer is never
     pushed out; a fresh one no sooner than one interval after
     `drvJournalLast`.
   - Pass on `startJob JJournal`, one at a time (a tick finding one in
     flight re-arms). Fork **before** serialising (the larger cost);
     `journalRequests` hands over unforced records.
   - **`drvJournalGate` (`MVar Bool`)** serialises every `drvJournals`
     mutation and rename-into-place against `sweepJournals`; the writer
     **re-checks `journalLiveKeys` under it immediately before renaming**,
     discarding the temp file if the doc was saved mid-write (the sweep
     cannot delete a file that does not exist yet, so the check is the
     writer's).
   - The gate's `Bool`: `dropJournalsOnExit` closes it, so an in-flight
     write cannot resurrect a discarded journal.
   - `SMJournal` (over the search queue) carries **the edit counter the
     record captured** (`journalsWritten [(key, seq)]`), not the doc's
     current one, else an edit during the write is never journalled.

## Journal startup and recovery
- `startupJournals`, before the first frame: `gcJournalDir` (stray `.tmp`,
  256 MB oldest-first cap, 30-day-old journals whose file is gone; by size
  before content, never reads what it deletes), parse, stat each `jPath`,
  `classifyJournal`, `openRecoverDialog` (`DKRecover`).
- `recoveredDoc` installs `addStagedDoc`-shaped modified docs with the
  *journal's* mtime baseline (so `RecoverChanged` shows ◆). An already-open
  path is patched, not duplicated.
- `docSavedBuffer` is `emptyBuffer`, not the recovered text, else
  edit-then-undo marks it clean and deletes the only copy.
- Exit drop is gated on `edQuit` (`dropJournalsOnExit`): the `finally` also
  runs on SIGTERM/SIGHUP, and an SSH drop is the headline case.

## Session file (`--restore`, `restore-session`)
- `Session`/`SessionFile`, `parseSessionText`/`renderSessionText`: recents'
  `line:col:path` under `cmedit-session 2`. Unknown version = no session
  (later lines would look malformed). v1 still parses (mtimes `Nothing`).
- v2 adds a leading per-file mtime field (exact picoseconds, `-` for none,
  from `docDiskMtime`). It must precede the path:
  `ConfigFile.splitLeadingFields k` (`k = 2` recents/v1, `3` v2) is the
  only shape that keeps colons legal in filenames.
- **Persist:** `maybePersistSession` when `sessionShape` (folder, ordered
  paths, active index) moves; the exit `finally` writes live cursors. Mid-
  session writes matter because SIGKILL skips `finally`. The initial shape
  is written **unconditionally at startup** (it seeds the change baseline;
  else a quiet run leaves the old file); `pty_session.py` scenario 4.
- **Restore runs before the journal scan** (`buildInitialEditor` before
  `startupJournals`), so `recoverJournals` patches restored docs.
- Untitled buffers and the `cmedit://` manual are not recorded (no path;
  content is the journal's job).
- Every file goes through `openPath`/`classifyFileWith`, landing in today's
  view. Missing files are skipped and counted, never an error.
- Pure: `ConfigFile.planRestore` (active index re-addressed against
  survivors, next survivor if gone); `EditorDoc.sessionForPersist`/
  `sessionShape`/`seedSessionPos` (clamps like `restoreRecentPos` but for a
  named doc, since several open before any is viewed).
- `--restore` always restores; named files open on top and end active.
  The config key applies only with no arguments; only `--restore` reports
  "nothing to restore".

## Per-workspace sessions (plan 0030)
- `~/.config/cmedit/sessions/<pathHash>-<basename>.session`
  (`Journal.sessionFileName`/`sessionKeyName`, reusing `pathHash`/
  `sanitizeBase`). The key is computed, not searched: `findRestoreSession`
  is one `doesFileExist` plus one read. Only the File menu lists the dir.
- `~/.config/cmedit/session` stays: folderless session and v1 fallback.
- `persistSession` re-evaluates the key per write, so opening a folder
  leaves the old key's file as a past session (by design).
- `--restore` falls back to the newest session of any kind
  (`ConfigFile.newestSession`, by recorded `closed:`, not stat, so it
  survives `rsync`) and says where from. A cwd *inside* a workspace does not
  match (ancestor walks guess wrong on nested repos).
- File menu: ≤ `sessionMenuMax` (4) (`edSessions` ← `EffListSessions`/
  `sessionsListed`, at startup and each File-menu open), via
  `addSessionEntries` above the recents (`spliceAboveTail`), ordered by
  `closed:`, de-duplicated by folder, live key excluded.
- **Sessions take no digits** (recents own `&1`..`&6`; `mnemonicItemIn`
  takes the first match). `assignSessionMnemonics` post-passes the finished
  list, giving an initial only if unclaimed.
- `MARestoreSession k` → `EffRestoreSession` → `applySession`, the startup
  path on the live editor: adds, never closes; open paths switch; the
  active file is found **by path** in the merged list, not by index.
  Journal recovery does not re-run (its premise is a dead previous run).

## Changed since session (`DKSessionChanged`)
- ◆'s baseline is taken at load, so it cannot see changes since the
  session. After a restore `sessionChangedPass` stats the paths; pure
  `sessionChangeVerdict recorded now hasSnapshot` (plan 0030 §2.8, those
  three facts only) decides. Non-`CVUnchanged` → `ChangedFile` in
  `edSessionChanged`.
- `openSessionChangedDialog`: "Latest on Disk" / "As You Left Them", or one
  OK when no snapshot is usable. Button 0 is always the no-op, so Esc maps
  to it and there is no Cancel.
- `installSessionSnapshots`/`snapshotDoc`: a **modified, unsaved buffer**,
  `docSavedBuffer` = current disk content, `docDiskMtime` = snapshot's
  baseline (◆ at once; `noteDiskMtimes` never rewrites a baseline). Nothing
  writes to the real file.

## Snapshots (behind `journal`)
- `~/.cache/cmedit/snapshots/<session-key>/<pathHash>-<base>.cmj` plus
  `stamp`, by `writeSnapshots` in the exit `finally` *after*
  `persistSession` (stamp = the `closed:` that landed), gated on `edQuit`.
- `snapshotableDoc`/`snapshotOf`/`snapshotRequests` = `journalableDoc`
  minus "modified", plus a real path; CSV via `journalTextOf`; capped at
  `maxSnapshotBytes` (4 MB) each.
- Dir replaced as `.new` → remove old → rename: not atomic (POSIX cannot
  rename over a non-empty dir), and need not be: **`stamp` is written last**
  and restore trusts a set only if stamp == the session's `closed:`. That
  also rejects an older clean-exit set under a later SIGKILLed session.
- `gcSnapshotDirs` at startup, **unconditionally** (cleanup must not depend
  on the key that fills the cache): `.new` dirs, keys whose session file is
  gone (by filename), 128 MB cap oldest-first, 30-day sets.
  `capSessionsDir` keeps 50 sessions by `closed:`.

## Startup order: restore → changed-files → journal
- `openRecoverDialog` queues if a dialog is open; `afterSessionChanged`
  (both buttons, Esc) releases it. Two stacked modals on purpose.
