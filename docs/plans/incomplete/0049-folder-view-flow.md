# 0049: Folder view flow

**Status:** in progress. Section 1 (moving files), section 3
(navigation, with its review fixes) and section 4b (sorting, details
view and totals) are built, and plan 0050 (kitty file
transfer) is merged beside them: how Esc, the hint bar, the context menus
and quitting share the work between a move or copy and a transfer is in
plan 0050, "Living with plan 0049", and `folder-view.md`, "Esc and quit
with background work". Later sections add their own parts below. **Kind:** capability, on top of the graphical
folder view (plan 0047).

## Section 1: moving files

### Goal

Move and copy files between folders from the folder view and the explorer
the way a file manager does: Cut, Copy and Paste, and drag and drop. It has
to be safe (nothing is replaced or merged without asking, nothing half
copied is left under a real name), it must not block the editor, and it has
to work with the keyboard as well as the mouse on kitty, sixel and plain
terminals. Out of scope: a trash and undo. Delete stays a real delete;
nobody asked for delete-as-move.

### What was built

**The file clipboard.** `edFileClip :: Maybe FileClip` is global UI state
(not per document): the paths and whether they were cut or copied.
Ctrl+X and Ctrl+C in the folder view act on the marked set, or else the
selected tile (never `..`). In the explorer they act on the selected row
when the explorer has the keys. Both also put the paths on the text
clipboard, one per line, so pasting into a document still gives paths.
Copy Path and Copy Relative Path stay in the menus. Ctrl+V pastes into
the folder on screen (in the explorer: into the selected folder, or the
selected file's folder). The context menus offer Cut, Copy and Paste (Paste
only when the clipboard holds something), and "Paste into Folder" on a
folder tile, on the `..` tile and on an explorer folder row. Edit > Cut,
Copy and Paste are relabelled "Cut Files", "Copy Files" and "Paste Files"
in the folder view and do the same thing. The hint bar shows `^X Cut`,
`^C Copy` and `^V Paste` (the last only with something to paste).

A cut is shown: cut tiles are dimmed in cells and in pictures, and so are
cut explorer rows. The status says what Ctrl+V will do; Esc calls a cut
off ("Cut cancelled"). A cut is used up by its paste; a copy can be pasted
again and again.

**Paste rules (`Cmedit.FileOps`, pure).**
- Copying into the folder the items are in duplicates them with the same
  `-copy`, `-copy2`, ... naming as Duplicate (`copyName`; folders and
  dotfiles have no extension split). Moving into the same folder does
  nothing ("Already in proj").
- A folder cannot go into itself or into a folder inside it (`pasteRefusal`,
  checked in the hub and again in the driver on canonical paths).
- Nested selections are pruned (a folder and a file inside it is the folder).
- A name already taken in the destination is a clash. The "Name Already
  Taken" dialog offers Keep Both (a free `-copy` name), Replace, Skip and
  Cancel, with "Do the same for the other N clashes". It says when Replace
  would delete a folder with everything in it ("folders are not merged") or
  put a file in place of a folder or the reverse. Replace is not offered
  when the item in the way contains what is being moved. Folders are never
  merged.
- Intra-batch duplicates (two `a.txt` from different folders) get distinct
  names (`finalSteps`). A Replace never replaces a name another item of the
  same batch was given.

**The run (`Cmedit.FileCopy`, IO, driver job `JFileOp`).**
- Planning (`App.planFileOp`) is synchronous and cheap: it canonicalises,
  checks again, lists the destination and stats the sources.
- The run is a background job through `Cmedit.Jobs`, one at a time (a
  second paste while one runs is refused with a message). It posts
  throttled progress (items and bytes, first after 0.3 s, then every 0.1 s)
  as `SMFileOpProgress`, keyed by a generation, and the result as
  `SMFileOpDone`. The status shows "Copying 2 of 3 items · 2.0 MB of
  10.0 MB, Esc to cancel". Esc (in the folder view, once marks and search
  are cleared, or in the explorer; never in a document or terminal), the
  hint and "Cancel Move or Copy" in the context menus set a cooperative
  flag the copy loop checks between 1 MiB chunks.
- A move is a rename. Across devices (`EXDEV` and its Windows spelling) it
  is a copy, then the source is deleted only once the whole copy has
  succeeded. If the copy fails, the partial copy is removed and the source
  is untouched.
- Copies are recursive, keep symlinks as symlinks, refuse devices and pipes,
  and keep modes (all bits, never widened: a file's part takes the mode
  before its first byte) and modification times. Each item is copied under
  a hidden `.name.cmedit-part` name (a short `.cmedit-part-N` when the name
  is too long for that) and renamed into place only when complete (a folder
  too), so a cancelled or failed copy never leaves something under the
  real name. A Replace sets the existing item aside (`.name.cmedit-old`)
  and only deletes it once the new one is complete and in place; a failed,
  cancelled or killed Replace puts it back (the rename aside and the put
  back are masked against kills). A Replace or cross-device move whose
  folder copy is incomplete is discarded instead of landing.
- Quitting while a run goes asks first ("Stop and Quit"); the exit (also on
  SIGTERM and SIGHUP) stops the run and waits for it, up to 10 s, so a
  Replace in flight puts the original back.
- A working file that could not be removed or put back is never silent: the
  report names it.
- Failures do not stop the rest. The result says "Moved 2 items to
  “photos”; skipped 1", or, in an error box, "Moved 1 of 3; could not move
  b: Permission denied (+1 more)", or "Cancelled: moved 1 of 2". The box is
  only raised while the folder view or the explorer has the keys and
  nothing modal is up (closing it gives the keys back there); typing in a
  document or terminal, the result goes to the status line.
- If the item a Replace deletes is open in the editor, the clash dialog
  says so (and whether it has unsaved changes). Afterwards its document,
  if modified, becomes an untitled document keeping the edits; if
  unmodified and a moved document now has its path, it is closed; else the
  disk poll reloads it.
- Afterwards open documents follow moved files (`renamePaths`, which now
  also retargets folder views, their saved snapshots and the clipboard),
  the source and destination folders are re-listed in folder views and the
  explorer, search hits for moved paths are pruned, and the pasted items are
  selected (marked if there are several) in the destination's folder view,
  and in the explorer when it has the keys or no folder view is open.
- Portable: only `System.Directory` and `Term.statEntry`, nothing from
  `unix` in `src/`.

**Drag and drop.** Pressing on a tile and moving at least one cell off it starts a
drag (a release back on the pressed tile is still a click; deferred clicks
name their tile by path, so a re-list cannot retarget them): the marked set if the pressed tile is marked, else that tile (`..`
cannot be dragged). Without movement a press is a click as before; the
Ctrl+click toggle and the plain click on a marked tile now take effect at
the release so that a marked set can be dragged. Drop targets: folder tiles
(not the dragged items or folders inside them), the `..` tile, the
breadcrumbs (including the `…` one) and explorer folder rows. The target is
highlighted (find-match colour, in cells and pictures) and the status line
says what a drop would do: "Move “notes.md” to “photos” (hold Ctrl to
copy)". Ctrl held at the release copies. Esc cancels the drag; a release
anywhere else cancels it and says where a drop works. Any key or a fresh
press ends a drag, and buttonless motion (the button was released outside
the terminal) cancels it, so a drag never leaks into text selection. Near
the top or bottom of the grid the view scrolls while the pointer stays
there (the driver's kept animation timer, 150 ms per row); the wheel
scrolls what is under the pointer during a drag (the explorer or the grid). The drop goes through the same planning, clash
dialog and run as a paste.

**Pictures.** The look of a tile (`TileLook`: selected, drop target, cut)
is part of the keys that decide a kitty re-placement or a sixel re-send, so
cutting, un-cutting and hovering a drop target repaint exactly those tiles.
A cut picture is the same picture at 40% alpha (kitty) or blended 60%
toward the terminal background (sixel), as a separate `PicDim` key, so the
undimmed picture stays cached.

### Decisions

- Esc stops a run only where the paste was made (folder view, explorer):
  elsewhere Esc keeps its meaning.
- What a Replace deleted that was open with unsaved edits is kept as an
  untitled document rather than closed or left pointing at the new file.
- One run at a time. A queue was not worth its UI; a second paste is
  refused with a message while one runs.
- The run always goes through the job, even for a single small file: one
  code path, and the plan step keeps everything the user can be asked about
  before anything is touched.
- The clipboard of a cut is cleared when the run starts, not when it ends,
  so a second Ctrl+V cannot start the same move twice.
- The explorer is a drop target but not a drag source (its rows are a tree
  with click-to-open; dragging from it is left for later).
- No trash, no undo (out of scope by request).

### Tests

- `test/FileOpsSpec.hs`: the pure rules (clipboard, refusals, plans, clash
  choices and messages, names, reports, the drag model), the hub (keys,
  menus, dialog, progress, cancel, drag gestures, tile looks, overlay keys),
  and IO under a scratch folder: tree copy with links and times, no part
  files left, Replace of a file and of a folder, a failed Replace restored,
  no silent replace, the cross-device seam, unreadable files, `/dev/null`
  refused, cancel mid-copy, progress bytes, Keep Both end to end.
- `docs/plans/bench/pty_folderview.py`: `cutpaste` (kitty: faded upload,
  move, view and status, a cut pastes once), `copydup`, `clash` (Cancel,
  then Replace, no part or set-aside files), `drag_tile` (kitty) and
  `drag_sixel` (target tile re-sent), `drag_crumb`, `drag_copy` (Esc
  cancels, Ctrl at release copies), `explorer_paste` (folder view cut →
  explorer Paste into Folder, explorer cut → folder view paste, drop on an
  explorer row), `cut_sixel` (cut and un-cut re-send the tile, no pixels
  outside the grid), `progress_cancel` (4 GB sparse copy: progress with
  bytes, Esc cancels, nothing left behind), `quit_replace` (Ctrl+Q and
  SIGTERM in the middle of a 4 GB Replace: the original is intact and no
  working file is left).
- Review fixes are covered in `FileOpsSpec`: modes kept (0600 file, 0700
  folder, the part already 0600 while written), long names, a cancel and a
  kill (thread killed mid-file) during a Replace restore the original, a
  strict folder Replace keeps the old folder, batch containment, the click
  jitter and re-list cases, the wheel over the explorer, Esc scoping, the
  quit gate, the report box's focus, and the replaced documents.

### Left out / known limitations

- Quitting waits at most 10 s for the run to stop. A delete already under
  way when the quit comes (the set-aside original after a finished Replace,
  a source tree after a cross-device move) can outlast it; then a hidden
  `.name.cmedit-old` or part of the source may be left (never a half-copied
  item under a real name, and never the original lost). SIGKILL or a power
  cut can still leave hidden working files.
- `renameNoReplace` checks then renames: another program creating the same
  name in that instant could be replaced (no `renameat2` in the boot
  libraries).
- A folder's own mode is applied after its contents, so while being built
  it has the default mode (its files are never wider than their sources).
- The explorer cannot start a drag.
- No undo and no trash.
- Progress counts bytes of regular files; a tree of many tiny files shows
  items more than bytes.

## Section 3: navigation

### Goal

Get around folders the way a file manager does: Back and Forward, typing a
path, jumping sideways from the breadcrumbs, and moving together with the
terminal panel. Keyboard and mouse both, on kitty, sixel and cell-only
menus.

### What was built

**Back and Forward.** A folder move is a stop in the editor's one nav
history (`NavStop` gains `nsDir :: Maybe NavDir`: the view's document id,
the folder, the selected tile and the top row). `Alt+Left`/`Alt+Right`,
Find > Go Back/Go Forward, the new `[‹][›]` buttons at the left of the
header (dim when there is nowhere to go) and the mouse's buttons 8 and 9
(SGR 128/129, newly parsed as `MBBack`/`MBForward`, and re-encoded for a
mouse-tracking program in the terminal panel) all walk it. Back restores
the folder, the selected tile and the scroll; it returns to the same
folder view if it is open, else to a view of that folder, else opens one.
Back from a file opened out of the folder view returns to the folder view
(and Forward to the file). The hint bar shows `A+← Back` while there is
history.

**Typing a path.** `Ctrl+L` (or `Ctrl+G`, "Go to Folder…" in the Find
menu and on the folder's context menu, or a click on the empty end of the
breadcrumbs) turns the breadcrumbs into a field holding the folder, home
as `~`. `~`, `~/x`, absolute and relative paths (to the folder shown)
work. `Tab` completes: a unique name completes (a folder gets a
separator), several complete their common prefix (case-insensitively) and
say "N matches: Tab again lists them"; the next `Tab` or `Down` opens a
list under the field (up to 500 names, ten rows, scrolls) that `Tab`/
`Shift+Tab`/arrows go through, a click picks and a double click goes.
`Enter` on a folder goes there; on a file it goes to the file's folder and
selects it, never opens it. A missing path or a permission error is said
in the field's info line and the status bar and the field stays open;
`Esc` closes the list, then the field. Listings and Enter's check run as
a driver job (`JDirPeek`, latest wins, keyed by generation and folder),
bounded by `maxDirEntries`. Paste goes in (newlines dropped); the field
is drawn and windowed in cells (`inputWindow`).

**Breadcrumb lists.** Every `›` in the path, and a new trailing one after
the last crumb, is a button listing the subfolders of the crumb to its
left: read asynchronously (the same job), at most 16 rows showing and
scrollable, hidden folders only when the view shows them (but always the
one on the path), with the next folder on the path highlighted. Click or
`Enter` goes there; arrows, type-ahead, `Left`/`Right` (to the
neighbouring separator); `Esc` or a click outside closes. `Alt+Down`
opens the last separator's list from the keyboard. The list is a
`CtxMenu` (`cxDrop`), so it is a picture in CMeDit Fine on kitty and
sixel exactly as the folder view's context menu is, a cell menu
otherwise, and its occlusion of tiles goes through `dirOccluders`.
Type-ahead now works in every context menu.

**Terminal coupling.** The folder tile menu offers Open Terminal Here (a
terminal tab started in that folder); the empty area's menu offers it for
the folder shown, and the check item Follow Terminal Folder. That toggle
is also in the View menu and is the config key
`folder-follow-terminal = on|off` (default off; Settings row "Folder view
follows terminal"). With it on, when the active terminal's shell reports
a new directory (OSC 7, which the shell integration sends) the active
folder view goes there, as a history step `Alt+Left` undoes. The path is
checked first: a directory on another host (OSC 7 names it), or one that
has gone, is ignored. While the user is in the middle of something in the
folder view (a menu, a dialog, a drag, the path field, the search, marked
tiles) the move waits and lands when that is over; a run of followed
moves is one step in the history. Switching terminal tabs does not move
the view. The menu toggle is for the session only.

### Decisions

- **Refreshes never add steps.** A push for the same view and folder
  replaces the newest entry (`pushNavHere`/`sameSpot`), so F5, re-lists
  after file operations and re-selecting cannot stack duplicates.
- **Explorer-sync moves are not history.** The folder view following the
  explorer's selection mirrors a selection, not a decision to go
  somewhere; arrowing through the tree would flood the trail. Only the
  view's own moves (tiles, `..`, crumbs, Backspace, the path field, crumb
  lists, Follow Terminal) and opening a folder view push.
- Every folder view has its own document id, so Back can tell two views
  of different folders apart and return to the very one it left.
- Search state is not part of a stop; Back shows the folder, not the hits.
- Mouse buttons 8/9 work wherever the hint bar would act (editing,
  explorer, search, terminal focus): over the terminal panel they go to
  the panel (its program may want them); under dialogs and menus they do
  nothing.
- Ctrl+L and Ctrl+G are both "Go to Line" elsewhere; in the folder view
  that action becomes Go to Folder rather than a new key.
- The completion list under the path field stays a cell list (it is a
  text field's list, like the editor's completion popup); it is an
  occluder, so tiles under it drop out as for a cell menu.
- **Follow Terminal Folder is one-way.** Moving the folder view never
  types `cd` into the shell: the shell may be running an editor, a pager
  or a half-typed command, and nothing tells us the prompt is idle, so
  injected keystrokes could corrupt what the user is doing. One-way also
  means there is no ping-pong to guard. The menu toggle changes the
  session's value; the config key and Settings set the saved one.

### Tests

- `test/DirNavSpec.hs` (118 checks): path expansion (`~`, `~/x`,
  absolute, relative, empty), splitting, `abbrevHome`, completion
  (unique, folder separator, common prefix case-insensitively, exact case
  first, dot-names only when asked, wide-character names), the header
  geometry (nav buttons, crumbs, separators including the trailing one,
  `headerHit` for every part, narrow headers without buttons),
  `pathCandBox`, history (folder stops, restore of selection and scroll,
  no duplicates for refreshes, explorer sync pushes nothing, Back from a
  file, closed views, renames), mouse 8/9 routing, the path field (keys,
  Tab with and without a cached listing, stale listings dropped, list
  cycling and clicks, Enter on a folder, a file and a missing path, Esc),
  crumb lists (separator clicks, filling, hidden folders, highlight,
  Left/Right, type-ahead, Esc, generation), and the terminal coupling
  (menu entries, Open Terminal Here's directory, follow on/off, a folder
  that is not here, the same directory twice, stale results, turning
  Follow on follows at once). Spec, `VtKeysSpec` and `DocxViewSpec`
  gain the mouse parse/encode and Settings row checks.
- `docs/plans/bench/pty_folderview.py`: `nav_backfwd` (Alt+Left/Right,
  selection restored, the header buttons, mouse buttons 8 and 9, Back
  from an opened file), `path_field` (Ctrl+L shows `~/proj/`, Tab
  completes, common prefix, a second Tab lists, a third picks, Enter on a
  file selects it without opening, a missing path keeps the field, Esc),
  `crumb_drop` (kitty: the list uploaded in the menu id range and placed
  at z=1, no tile unplaced, Enter goes in, Alt+Down and Esc),
  `crumb_drop_sixel` (one sixel, no cell text under it, Esc re-sends the
  tiles, no pixels outside the grid, Enter goes in), `crumb_drop_cells`
  (terminal font: the home folder's list with proj highlighted,
  type-ahead to a sibling, back), `term_here` (tile menu and empty-area
  menu start shells in the right folder), `follow_terminal` (a `cd` with
  OSC 7 moves the view, a path that is not here is ignored, Back undoes).

### Left out / known limitations

- The reverse direction (the terminal following the folder view): see
  Decisions.
- Follow Terminal Folder needs the shell to send OSC 7; with
  `terminal-integration = off` and a shell that does not send it, nothing
  happens.
- `~user` paths are not expanded; only the user's own `~`.
- The path-field completion list is cells, not a picture.
- Nav history is per session, like the rest of the nav history.
- A followed move held while the user is busy lands after the key that
  ends the hold; one that ends without a key (a dialog closed by the
  driver) lands at the next key.
- Buttons 8 and 9 arrive only from terminals that report them in SGR
  mouse mode; others keep Alt+Left/Right and the header buttons.

### Review fixes

A review found these; all are fixed, with unit tests in `DirNavSpec`
(33 more checks) and PTY steps where they show on screen.

1. **Ctrl+V in the path field pasted files** (it fell through to the
   grid's file paste; with a cut clipboard it moved them). The clipboard
   keys in the path field and the folder view's search field are now the
   field's text: Ctrl+V pastes text (newlines dropped, through
   `EffPaste`/`applyPaste`), Ctrl+C/X copy/cut the text, Ctrl+A does
   nothing. PTY: `path_field` copies a tile and checks that Ctrl+V in the
   field pastes its path as text and no file appears.
2. **Follow ignored OSC 7's host**: `file://remote/etc` moved the view to
   the local `/etc`. `VtCwd` now carries the host; only none, `localhost`
   or this machine's name (`Term.hostName`) is followed, and the status
   names the other host. Follows from a followed folder replace that step
   instead of stacking, so repeated reports cannot evict the Back trail.
   PTY: `follow_terminal` sends a remote host with a path that exists here.
3. **A followed move landed under the user** (closing the path field,
   the search and marks, moving under an open menu or a drag). It is now
   held while any of those, a dialog or a menu is up, and the newest one
   lands when they clear.
4. **Tab lost mixed-case siblings** (`Ab` → `abc`, then only `abc1`). A
   case-insensitive match carries over to the next Tab (`pfFold`).
5. **Back/Forward to a deleted folder showed it empty, silently.** A
   failed listing now says why; a history stop whose folder has gone is
   skipped with a message and recorded on neither trail.
6. Picking the current folder in a breadcrumb list, and opening the
   folder view already in front, no longer re-list or add a step.
7. Clicking the search box with the path field open left the field
   owning the keys.
8. F5/F2/Shift+F10 keep their meanings in both fields; `..` + Tab gives
   `../`; a failed listing is not cached; editing after Enter cancels it;
   Back/Forward in place sync the explorer; the menus' Follow toggle is
   session-only (`edFollowOn`), so a Settings save never writes it; the
   candidate list and `joinDir` use the platform separator; a listing cut
   at `maxDirEntries` says so; `[‹]`, `[›]` and the Back hint light only
   when a stop is reachable.

## The freeze when cancelling a large copy (after the merge with plan 0050)

### Symptom

Cancelling a copy of a multi-gigabyte file (Esc, Cancel Move or Copy, or
quitting) could freeze the whole editor for 20-25 s: no repaint, no keys,
the terminal panel stalled. gdb showed one thread in the kernel's
`unlink()` of the half-written part and every other thread waiting. The
PTY scenario `work_both` (pty_transfer.py) needed 40 s for the exit and
`quit_replace` 15 s; here `work_both` exited after 25.9, 0.6, 25.5 and
25.3 s on four runs.

### Cause: two things together

1. **Unsafe foreign calls.** In the GHC 9.6.6 libraries (checked by
   disassembling `libHSunix-2.8.4.0` and `libHSdirectory-1.3.8.5`: an
   unsafe call is a bare `call unlink@plt`, a safe one is bracketed by
   `suspendThread`/`resumeThread`), `unix`'s `unlink`, `rmdir`, `rename`,
   `mkdir`, `chmod`, `stat` and `close` are all unsafe; `directory`'s
   `removeFile`, `removeDirectoryRecursive` and `renamePath` call them.
   GHC's Handles open even regular files `O_NONBLOCK` (checked:
   `fdIsNonBlocking` is 1, `/proc/self/fdinfo` flags `0104001`), and for a
   non-blocking FD `base` reads and writes with *unsafe* calls; `hClose`'s
   `close` is unsafe too. An unsafe call keeps its capability, so the next
   GC sync, which needs every capability, waits until the call returns:
   one thread sleeping in the kernel stops all of them.
2. **Why the unlink slept.** GHC's `WriteMode` opens with `O_CREAT` and
   then `ftruncate(fd, 0)`s even a brand-new file. ext4 calls
   `ext4_truncate` on that (it does even when the size does not change)
   and marks the inode `DA_ALLOC_CLOSE` (`auto_da_alloc`), so `close()`
   queues all of the file's dirty pages for writing, and the unlink of the
   cancelled part must then wait for every page under writeback. Measured
   with 3 GiB written and not synced: close 0.00 s and unlink 0.29 s
   without the `ftruncate`, close 1.21 s (Writeback 928 MB) and unlink
   0.50 s with it on a quiet disk; on this 97 %-full encrypted disk under
   load the wait reached the 25 s seen. Without the truncate, a cancelled
   part's dirty pages are simply dropped.

Other calls on these paths were considered and left: `lstat`
(`statEntry`, `pathIsSymbolicLink`), `chmod` (`copyPermissions`),
`utimensat`, `mkdir` and `opendir`/`readdir` cost the same whatever the
file size. Moving a file within a disk is one `rename` that never
replaces (frees nothing).

### Fix

- `Cmedit.Term` (both platforms, identical exports) gains safe calls:
  `RawFile` with `rawOpenRead`, `rawCreateNew`, `rawRead`, `rawWrite`,
  `rawClose`, and `removeFileSafe`, `removeDirSafe`, `renamePathSafe`.
  POSIX: `foreign import ccall safe` of `read`, `write`, `close`, `unlink`,
  `rmdir`, `rename`, and two shims in `cbits/cmedit_term.c`
  (`cmedit_open_read`: `O_RDONLY|O_NONBLOCK|O_NOFOLLOW|O_CLOEXEC`, then
  `fstat`, refusing anything but a regular file, then clears
  `O_NONBLOCK`; `cmedit_open_new`: `O_WRONLY|O_CREAT|O_EXCL|O_CLOEXEC`,
  0666 less the umask, no truncate). Windows: kernel32 `CreateFileW`
  (`OPEN_EXISTING` + `GetFileType` = disk, or `CREATE_NEW`), `ReadFile`,
  `WriteFile`, `CloseHandle`, `DeleteFileW` (a directory link falls back
  to `RemoveDirectoryW`), `RemoveDirectoryW`, `MoveFileExW`
  (`MOVEFILE_REPLACE_EXISTING`, as `renamePath`), long paths with the
  `\\?\` prefix, Win32 errors mapped to the `IOErrorType`s the callers test
  (cross-drive is `UnsupportedOperation`, so `isCrossDevice` holds).
- `FileCopy` copies through `RawFile` (no Handle), creates parts
  exclusively (a name taken between `freePart` and the create is
  `PartTaken`: reported, never removed, as it is not ours), checks the
  close of a written part (`withRaw`: a late write error fails the item),
  renames with `renamePathSafe` (`defaultEnv`, `withAside`,
  `renameNoReplace`) and deletes with `removeFileSafe` and the new
  `removeTreeSafe` (a folder walk with the safe calls; links unlinked as
  themselves; entries vanishing meanwhile are no failure).
  `deleteOnePath` (Delete in the folder view and explorer) uses them too.
- `XferEngine`: downloads read the file with `rawOpenRead`/`rawRead`;
  uploads rename into place with `renamePathSafe` and remove temporaries
  with `removeFileSafe`.

### Tests

- `FileOpsSpec.safeCallTests` (12 checks): round trip and EOF; exclusive
  create refuses a taken name and a dangling link's name (creating nothing
  behind it); `rawOpenRead` refuses a FIFO at once, a folder and a final
  link; `removeFileSafe` unlinks file and directory links but not their
  targets, a missing file is does-not-exist; `removeDirSafe` only empties;
  `renamePathSafe` for files and folders, and across file systems
  (`/dev/shm`) an error `isCrossDevice` recognises; `removeTreeSafe`
  leaves what links point to.
- PTY `pty_folderview.py slow_unlink`: the editor runs under an
  `LD_PRELOAD` shim (compiled by the script) that makes `unlink` and
  `rename` of part files sleep 3 s and logs any `ftruncate` of one. Twice:
  Esc on a 4 GB copy, then Ctrl+L and typing must show within 1.5 s
  (0.23 s measured) while "Cancelled" comes after the 3 s removal
  (3.11 s); then a quit mid-copy exits once the part is gone (3.1 s); no
  part was ever truncated. Checked both ways: with `deleteOnePath` back on
  `removeFile` the editor stops answering (FAIL, 1.74 s), and with a
  WriteMode open of the part the `ftruncate` log fails it.
- Timeouts loosened for the freeze are back to honest ones: `work_both`
  exit 40 s → 5 s (measured 0.11 s on three runs) and its hint wait
  40 s → 5 s, `quit_replace` exit 15 s → 5 s.
- The flaky "font discovery: the first providerFiles runs the walk"
  (test/Spec.hs) read the callback's flag right after `providerFiles`
  returned, but the walk publishes the list before it calls back, so at
  `-O0` the read could come first. It (and the delayed-thread check next
  to it) now waits on an MVar the callback fills, bounded at 5 s; the
  checks are unchanged (the list came from the walk; the callback ran).

### Left out

- `Delete` still runs inside `perform`, on the event loop's thread: with
  the safe call only that thread waits for a slow unlink (the terminal
  panel, jobs and the input reader carry on), but the screen does not
  repaint until it is done. Moving deletes to a background job is a
  separate change.
- Uploads (plan 0050) still write through a Handle from
  `openBinaryTempFileWithDefaultPermissions`: that open does not truncate,
  and the writes are small and paced by the tty, so they cannot pile up
  enough dirty data to be throttled. `hClose` there and elsewhere is
  base's unsafe `close`, which on ext4 without the truncate does not flush;
  on a network file system a close can flush and block.
- Durability is unchanged: like `cp`, a copy is not `fsync`ed before its
  rename into place.

## Section 4b: sorting, details view and totals

### Goal

Sort a folder the ways a file manager does, see it as a list with
columns, and read totals for what is selected. Keyboard and mouse both,
on kitty, sixel and cell-only terminals, with everything the grid already
does (selection, multi-select, context menus, drag and drop, cut look,
explorer sync, history, search) working in the list too.

### What was built

**Sort orders.** Name (natural and case-insensitive: `file2` before
`file10`, digit runs compared by value at any length), Date modified,
Size and Type (extension, then name); ascending or descending; Folders
First (on by default, kept in both directions); `..` always first. The
order is per folder view (`dvSortBy`, `dvSortDesc`, `dvDirsFirst`); new
views take `folder-sort`, `folder-sort-descending` and
`folder-folders-first` (config file and Settings). Reached from View
(rows only while a folder view is open, the active order marked with
↑/↓), the empty area's context menu (a flat group, as menus have no
submenus), Alt+S (next order; `MASortColumn` reinterpreted like the CSV
view's), Alt+Shift+S (reverse) and the details list's column headers.
Picking an order starts in its natural direction (newest and largest
first for dates and sizes); picking it again reverses. A re-sort keeps
the selection, the marks and the range anchor on their entries (by
path). Search results keep their relevance order and the status says so.

**Listing.** `App.listItemsE` lists with one `Term.listStat` per entry
(`stat` following links on POSIX, directory-package calls on Windows):
folder flag, size and modification time, plus the local UTC offset at
that time so dates are right across daylight saving. The listing carries
the local date it was read on (`dvToday`); the freshness poll moves it on
so today's times turn into dates after midnight. A folder over
`maxDirEntries` keeps its first entries by name and only then sorts, so a
re-sort never changes what is listed.

**Details list.** Ctrl+2 (list) and Ctrl+1 (grid), View > Details View /
Grid View, the empty area's menu and `folder-layout`; per view. It is the
grid itself with one-row tiles (`grDetails`): a column header row, then
one row per entry: icon, name (ellipsised in cells, bold for folders),
Size (right-aligned, blank for folders), Modified (`HH:MM` today,
`YYYY-MM-DD` otherwise) and Type (the kind's label). The name column is
flexible; narrow areas drop Type, then Modified, then Size, keeping the
name at 14 cells or more. In search the columns are Name, Folder (cut
from its start) and Type. A header click sorts by that column, a second
click reverses it; the active column is bold with its arrow. On kitty and
sixel the icons are pictures one row high (the overlay's icon box), a
cell glyph elsewhere; no thumbnails and no Fine labels in the list. Zoom
belongs to the grid: in the list it does nothing, the `[-][+]` buttons
draw dim and the hint bar drops them. Switching keeps the first entry
that was on screen at the top. All geometry is in `DirView`
(`detailCols`, `detailColAt`, `detailsHeaderRow`, `detailCell`).

**Status totals.** One entry: its kind, size and modification date and
time. Several marked: "N selected · 48.2 MB + K folders" (folders are
counted, never walked). `..` or nothing selected: the folder's counts
and the bytes of its files. The status bar drops the date when the
message on the left would otherwise be cut: the longer right-hand zone
cut "Esc to cancel" off the progress line in `progress_cancel`, and a
download's new name in `pty_transfer.py download`, until it did. The
view's own "Folder <path>" note, which only repeats the breadcrumbs, is
cut as before and the date stays.

### Decisions

- **The list is a `Grid`, not a second view.** Hit-testing, keyboard
  movement, the scroll bar (both halves), drop targets, auto-scroll,
  explorer sync, history and the overlay all already work on tiles; a
  one-column grid of one-row tiles gets them for free and cannot drift
  from the grid.
- **A folder's size is blank.** Counting it means reading every
  subfolder; that is a job, not a column.
- **Dates are locale-neutral** (`YYYY-MM-DD`, 24-hour times), like the
  rest of the editor's chrome.
- **Alt+S cycles, Alt+Shift+S reverses.** Alt+S is already "sort by
  column" in the CSV view; `Input.otherKey` maps kitty's Alt+Shift+letter
  to the capital so both encodings arrive as `KAltChar 'S'`.
- **Truncate by name, then sort**, so what a capped folder shows does not
  depend on the order.

### Tests

- `test/DirSortSpec.hs` (new, 95 checks): natural order (digit runs,
  case, totality, long runs); every key, direction and Folders First,
  `..` first, hidden files; selection, marks and anchor across re-sorts;
  natural directions, cycling and reversing; details geometry (rows,
  columns at wide and narrow widths, search columns, header hit-testing
  including the cells around a column, wide names, ellipsis); hub keys (Ctrl+1/2,
  arrows, PgDn, Home/End, type-ahead, Shift+Down, Alt+S, Alt+Shift+S, zoom
  ignored), menus and their labels, header clicks, row click, double
  click into a folder, Ctrl+click marks, context menus, hint bar, scroll
  bar, rendering of header and rows, Fine coverage of the arrows; status
  text (one file, folder, parent, marked files, mixed, folders only, sort
  status, the date giving way to a long message but not to the
  folder's own path note); config keys,
  write-back, Settings rows. `test/Spec.hs`: kitty
  and legacy Alt+Shift+S, kitty Ctrl+2; Settings row indices moved by
  four.
- PTY `pty_folderview.py`: `sort_menu` (kitty: Sort by Size from the
  empty area's menu, Sort by Date Modified from View, Alt+Shift+S,
  Alt+S, selection kept), `details` (kitty: Ctrl+2, header with arrow,
  size/time/date columns, icons placed one row high and no thumbnails,
  header clicks sort and reverse, Down, Shift+Down totals, a row's context
  menu, a file row dragged onto a folder row moves it, Ctrl+1 back),
  `details_sixel` (the same on sixel), `status_totals` (one file, marked
  totals, folder counts).
- `dblclick` and `sync` looked for "proj/alpha" in the status message to
  tell whether the view went into alpha; with a long scratch path and the
  longer right-hand zone that text is cut, so they read the breadcrumbs
  (`proj › alpha`) instead.

### Left out / known limitations

- Image dimensions and page counts in the status line: they need a decode
  or a parse per selection; left for a background job.
- Ctrl+1 / Ctrl+2 need a terminal that reports them (kitty keyboard
  protocol or modifyOtherKeys); elsewhere View and the context menu
  switch the layout.
- Search hits show no size or date (the workspace walk keeps none).
- "Today" moves on at the next freshness poll, not exactly at midnight.
- No per-folder memory of order or layout beyond the open view; new views
  take the config defaults.
