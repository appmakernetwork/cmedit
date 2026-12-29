# Moving, copying and transferring files

**Covers:** `src/Cmedit/FileOps.hs`, `src/Cmedit/FileCopy.hs`, `test/FileOpsSpec.hs`, `src/Cmedit/FileXfer.hs`, `src/Cmedit/XferEngine.hs`, `test/FileXferSpec.hs`, `docs/plans/bench/pty_transfer.py`, `docs/plans/bench/xfer_rate.py`

Two kinds of background work started from the folder view and the
explorer: a move or copy (`JFileOp`, `Cmedit.FileOps` pure rules,
`Cmedit.FileCopy` IO) and a transfer over the tty (`JXfer`,
`Cmedit.FileXfer` pure codec, `Cmedit.XferEngine` sessions). They are
independent and may run at once. Their UI (file clipboard, drag and drop,
tile looks, the shared Esc order, hint bar, Cancel rows, drop offer) is in
`folder-view.md`: "Moving files", "Esc and quit with background work",
"File transfer over the tty".

History and measurements: plan 0050 §1 and "The freeze when cancelling a
large copy", plan 0051 (design, "Speed and stopping an upload",
"Verified against what", "Limits"). PTY: `pty_folderview.py` (`cutpaste`,
`clash`, `progress_cancel`, `quit_replace`, `slow_unlink`) and
`pty_transfer.py`.

## Moving and copying (plan 0050 §1)
- **Flow.** `startFileOp mode paths dest fromClip` (hub: refused while a
  run is active, one run at a time; `pruneNested`, `pasteRefusal`,
  `alreadyThere`) → `EffPlanFileOp` → the driver's `planFileOp`
  (canonical paths, refusals checked again, destination listed, sources
  stat'ed; synchronous, touches nothing) → `fileOpPlanned`: clashes are
  asked one at a time (`DKFileClash`, `resolveClash` with "do the same for
  the other N"), the plan waiting in `edFilePlan`; Cancel touches nothing.
  `clContainsSource` is checked against every source of the batch, so
  Replace is never offered for an item that holds something else being
  moved; `openDocsNote` says when the item in the way is open (and
  unsaved). Folders are never merged.
- `fileOpBegin` → `EffRunFileOp gen plan`. **A cut clipboard is cleared
  here, when the run starts**, so a second Ctrl+V cannot repeat the move.
  `finalSteps`: an own-folder copy is Keep Both without a clash; batch
  duplicates get distinct `freeName`s; a Replace never targets a
  batch-assigned name.
- **Run.** Always one `JFileOp` job, even for one small file (one code
  path). Its cancel flag is `drvFileOpCancel` (gen, `IORef Bool`), read
  between 1 MiB chunks, set by `EffCancelFileOp`; its end signal is an
  `MVar ()` filled in a `finally`. It posts `SMFileOpProgress gen` and
  always `SMFileOpDone gen plan report`; stale generations are dropped.
  `fileOpSettled`: `renamePaths` for moved items, search hits pruned,
  destination, source parents and views under moved folders re-listed,
  results selected. A failure report is a `DKFileOpReport` box only while
  the folder view or explorer has the keys and nothing else is up, else
  the status line.
- **Documents a Replace deleted** (`replacedDocIds` before `renamePaths`,
  `settleReplacedDocs` after): one with unsaved edits loses its path (an
  untitled document keeping the edits, so it can never write over the new
  file; the report says so); an unmodified one whose path a moved document
  now holds is closed (no two documents share a path); the rest are left
  to the disk poll.

### `FileCopy` invariants
- **Never a final name before the item is complete.** Files and whole
  folders are built under `.name.cmedit-part` and renamed into place with
  `renameNoReplace` (`Term.renameNoReplaceSafe`: Linux
  `renameat2(RENAME_NOREPLACE)`, macOS `renamex_np(RENAME_EXCL)`, Windows
  `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`; where the file system
  lacks the flag, `lstat` then `rename`, which can lose a race). A working
  name past `maxTempNameBytes` (255) becomes `.cmedit-part-N` /
  `.cmedit-old-N`; `isPartName` knows both.
- **Replace** (`withAside`) renames the existing item to
  `.name.cmedit-old` and deletes it only after the new one landed; any
  failure, cancel or kill puts it back. The set-aside and the `try` run
  under `mask`, the put-back under `uninterruptibleMask_`; both use the
  no-replace rename, so neither replaces what another program put at the
  name (then the original stays aside and is reported).
- **Strict copies.** A Replace copy and a cross-device move are strict: a
  folder with any failure inside is discarded before its rename into place
  (the aside put back, a move's source kept). A plain copy lands with what
  could be copied and the report names the rest.
- A move is `envRename`; `isCrossDevice` (EXDEV, Windows "different disk
  drive") falls back to the strict copy, then deletes the source. Symlinks
  are copied as links, non-regular files refused. Each item's failure is an
  `ItemOutcome`, never an exception (`trySync`).
- **Modes**: a file's part gets `copyPermissions` as soon as it is opened
  (Windows: after the writes, as read-only would refuse them); folders and
  mtimes after their contents (a read-only folder would refuse its
  entries).
- **Nothing left silently.** `onFail` removes a part (masked,
  uninterruptible); `leafCopy` removes one only once its `created` flag is
  set, masked with the exclusive create, so it never deletes a file it did
  not make. A part or aside that cannot be removed or put back goes to
  `envLeftover` → `orLeftovers`, and `opReportText` names each, turning
  even a success into an error.
- `copyDirContents` refuses to descend into the copy being made, comparing
  canonical, case-folded paths (`caseKey`): a case-insensitive file system
  could otherwise defeat `pasteRefusal`.

## No unsafe call that can block
The rule in `CLAUDE.md` ("File I/O that can block") comes from here: a
cancelled 4 GB copy froze the whole editor for 20-25 s (plan 0050, "The
freeze when cancelling a large copy"). Two causes, both must stay fixed:
- **Unsafe foreign calls.** GHC's Handles open regular files `O_NONBLOCK`
  and so read, write and close them with unsafe calls, and `unix` (under
  `removeFile`, `removeDirectoryRecursive`, `renamePath`) unlinks and
  renames with unsafe calls. An unsafe call keeps its capability, so the
  next GC sync waits for it with every thread. `FileCopy`, `deleteOnePath`
  and `XferEngine` do all such I/O through `Cmedit.Term`'s safe calls:
  `RawFile` (`rawOpenRead`, `rawCreateNew`, `rawRead`, `rawWrite`,
  `rawClose`), `removeFileSafe`, `removeDirSafe`, `removeTreeSafe` (an
  entry whose `lstat` fails other than "gone" stops it with that error),
  `renamePathSafe`, `renameNoReplaceSafe`. Listings, `lstat`, `chmod` and
  `utimes` stay on `System.Directory`: they cost the same for any size.
- **A part is never truncated.** GHC's `WriteMode` `ftruncate`s even a new
  file, and ext4 then flushes it on close (`auto_da_alloc`), so the unlink
  of a cancelled part waited for every dirty page. `rawCreateNew` is
  `O_CREAT|O_EXCL` without truncation; a name taken between `freePart` and
  the create is `PartTaken`, reported and never removed (not ours). Never
  create a temporary with a `WriteMode` Handle.
- `rawOpenRead` opens `O_NONBLOCK|O_NOFOLLOW` and refuses anything but a
  regular file (a path swapped for a FIFO cannot block). A close error
  after a successful write fails the item (`withRaw`).
- `cbits/cmedit_term.c` is built with `_FILE_OFFSET_BITS=64`. Windows:
  paths are normalised by `GetFullPathNameW` before the `\\?\` prefix (a
  prefixed path is literal); `\\.\` device paths are left alone.
- Checks: `FileOpsSpec` `safeCallTests`; PTY `slow_unlink` (an
  `LD_PRELOAD` shim makes part unlinks and renames sleep 3 s and logs any
  `ftruncate` of one; the editor must keep answering keys; skipped on a
  static binary, where the shim cannot load).

## Quitting and teardown
- `MAExit` → `workQuitGate`: a run, a transfer (not already cancelling)
  or both ask one question (`DKConfirmQuitFileOp`, naming both when both
  run; `DKXferQuit` for a transfer alone), then the terminal panel's gate
  and the unsaved-documents prompts. Confirming (`quitStoppingWork`) sends
  the transfer's cancel at once while the screen is live; a move or copy
  is stopped by the exit itself, so a quit cancelled by a later prompt
  leaves it running.
- Teardown (also on SIGTERM/SIGHUP), a chain of `finally`s so one failing
  step cannot skip the rest: `signalFileOpStop` raises the run's flag;
  `xferShutdown` cancels the transfer and drains its output for at most
  `xferShutdownSecs` (2 s), its kill sent from a thread of its own and
  waited for at most `xferKillWaitUs` (0.5 s), because `killThread` blocks
  while the job is in a safe foreign call; `gitShutdown`
  (`folder-view.md`); then `App.stopFileOp` waits for the run's end signal
  at most `fileOpStopWaitUs` (10 s).
- So a Replace in flight puts the original back before the process ends;
  only a delete already under way (the aside after a finished Replace, a
  source after a cross-device move) can outlast the wait. If the 0.5 s
  runs out mid-receive, the received file is left as its hidden
  `.name.cmedit-part` (never under the final name): the one thing a quit
  can leave behind.

## File transfer over the tty (OSC 5113)
kitty's file transfer protocol (what `kitten transfer` speaks) moves files
between this machine and the terminal's, over the tty alone. Protocol
terms are the client's: `ac=send` is our **Download to This Computer…**,
`ac=receive` our **Upload Here…** / **Upload into Folder…**.
- **Gating (probe, reply, fold).** Only an XTVERSION reply of kitty 0.30
  or later (`Caps.supportsFileTransfer`) turns it on: 0.24-0.29 have the
  protocol but reject unpadded base64 and mangle names. `applyReplyIO`
  mirrors it into `xuOK` (`setXferCaps`) and `startXfer` checks again in
  the driver. Without it there are no menu rows, no drop offer, and **not
  one OSC 5113 byte is written** (a silent terminal would print it). tmux
  answers XTVERSION as itself, so nothing is offered there; `--gui` has no
  XTVERSION either.
- **Hub.** Dialogs `DKXferDownload` (destination there, remembered in
  `xuDest`, `remoteDest`), `DKXferUpload` (`parsePathList`), `DKXferDrop`;
  targets are snapshotted when the dialog opens (`xuTargets`, `xuInto`,
  `xuDrop`). The Esc clause sits in `dispatchKey` after the context-menu
  and file-drag clauses, so a click on the hint (which re-dispatches
  `KEsc`) cancels too; anywhere else Esc is that place's own.
- **Replies** are cut out in `Input.parseStringSeq` on the exact prefix
  `ESC ] 5113 ;` and read in bulk (`parseXferReply`); a stall or a payload
  past `xferReplyMax` is a non-empty `KUnknown`, never the EOF sentinel.
  The reader routes them straight to the live session's bounded
  `TBQueue` (back-pressure on the reader; dropped when none is live), not
  the key queue. While a session is live the reader waits at least
  `xferEscWaitMs` (250 ms, `Input.stretchWaits`) after an ESC: over ssh a
  stall after a reply's ESC read as the Esc key (cancel) followed by
  kilobytes of base64 typed in.
- **Engine** (`XferEngine`, a `JXfer` job; one session, keyed by a fresh
  id). **It never touches the tty**: commands go out as `XmOut` on
  `xdOut`, written by the event loop between frames (`xferPump`, at most
  `xferWriteBudget` a pass, so typing stays live). Status and end carry
  the session's generation (`xdGen`): a stale end only re-lists. Cancel
  sends `ac=cancel` and waits, bounded, for CANCELED; a session-level
  error sends `cancel` without waiting (kitty would hold the session to
  its own timeout).
- **Download** never overwrites there: each top-level name is probed with
  data-less `file` commands (kitty answers with the size or EISDIR and
  creates nothing) through the `duplicateName` series. A file is opened
  before its `file` command goes out (an unreadable one makes nothing),
  read a piece at a time through `RawFile` (never whole), with at most
  `sendWindow` (512 KiB) unacknowledged, and no more once kitty reports an
  error for it. A read error part way ends the file there (the protocol
  cannot drop one file of a session) and says a partial copy may remain.
- **Upload** never overwrites here and never leaves the folder:
  `planUpload` gives top-level names a free local name (`freeLocal`) and
  places everything below by its parent chain with `safeEntryName` (one
  component: no `..`, separators or controls); what does not place is
  skipped and counted. Each file arrives in a part made by `createPart`
  (`rawCreateNew`, `O_EXCL`, on the first free `FileCopy.tempName`, never
  truncated; create and cleanup masked together), written with
  `rawWrite`, closed once (a failed close fails the file), removed on
  failure, cancel, exception or kill, and renamed with
  `renameNoReplaceSafe`; a dangling symlink counts as a taken name
  (`pathTaken`). Data past the listed size cancels the session at once
  (nothing past the promise reaches the disk); a short file fails. zlib is
  asked for only up to `maxZipUpload` (buffered, inflated, checked against
  size and Adler-32). Listings are capped (`maxXferEntries`, 4096-byte
  names, `maxListingBytes`). kitty ends a receive session on any per-file
  error, so the engine stops there and says how many arrived.
- **An upload's Esc arrives late, by protocol.** A receive session has no
  flow control: kitty writes a requested file's whole data into its pty
  write buffer (up to 100 MB), and keys typed afterwards queue behind it;
  a receive `file` request has no offset or length, so a file cannot be
  split into requests a cancel could fall between. Hence `Esc
  StopAfterFile` and "Esc stops after this file" while an upload runs
  (`xuUpload`, `xferStopLabel`); downloads keep `Esc StopTransfer`. Reading
  fast is what shortens the wait: keep `FileXfer.b64Decode` table-driven
  (the bit-at-a-time version capped uploads near 30 MB/s); measure with
  `xfer_rate.py`.
- Known limits (partial downloads there after a cancel, links and folder
  mtimes on upload, no rsync mode or tmux passthrough) are in plan 0051,
  "Limits".
