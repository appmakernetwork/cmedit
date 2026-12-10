# 0049: Folder view flow

**Status:** in progress. Section 1 (moving files) and section 3
(navigation, with its review fixes), section 4a (Quick Look and
document thumbnails) and section 5 (polish: naming in place, git badges,
the type-ahead display, and the review fixes after the merges) are built,
and plan 0050 (kitty file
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

## Section 4a: Quick Look and document thumbnails

### Goal

See what a file is without opening it: a large preview over the grid on
`Space` (Finder's Quick Look), and thumbnails for documents as well as
pictures, so a folder of PDFs, Word files, books and notes reads at a
glance. Keyboard and mouse, kitty and sixel, and nothing a slow file can
hold up.

### What was built

**Quick Look.** `Space` on the selected tile, **Quick Look** on a tile's
context menu (after Open) or the hint bar's `Space QuickLook` button opens
a panel over the whole grid (every row under the header, the text area's
full width): a title bar with the name, size, modified time and the kind's
facts ("PDF · 30 pages · 210 × 297 mm", "PNG · 2400 × 1600",
"3 folders, 12 files · 4.1 MB"), a `[×]` close button, the body, and a
footer with the position ("3 of 41"), the keys and, for a PDF, "page p of
N". While it shows: the arrows, Home/End, type-ahead and the wheel step
the selection and the preview follows (from page 1); `PgUp`/`PgDn` turn a
PDF's pages; `Enter` or a double click opens the file (closing the
panel); `Space`, `Esc`, `[×]`, a right click or a press outside close it;
any other key closes it and does what it does in the grid. It closes on
its own when the view goes, the folder changes, the path field or search
takes the keys, the explorer or terminal takes the focus, or nothing is
selected; a menu or dialog over it leaves it open. `Esc` order: Quick Look
first, then marks, search, a move or copy, a transfer (the hint bar and
`xferEscCancels` agree).

What the body shows (`Cmedit.Preview.quickLookLoad`, a `JQuickLook` driver
job): any picture the image view opens (and SVG) fitted at the body's full
pixel size (GIF/WebP: the first frame); a PDF's page, PgUp/PgDn re-request
the next; a DOCX's first page through the page view's own pipeline (else
its text); an EPUB's cover (else its text); ODT/RTF text and XLSX/ODS's
first sheet as aligned columns through the reading views
(`classifyFileWith`); ODP/ODG/PPTX the package's embedded preview; text and
code the first screenful (the first 64 KiB read), highlighted with the
editor's lexers when the language is known; a folder a card with its icon,
counts and the size of what is directly inside; anything else the kind's
large icon and the facts. Unknown and text-like names sniff their first
1 KiB, so a PNG called `notes` previews as a picture. "Loading…" until the
answer; a failure says why in the panel.

**Document thumbnails** (`Cmedit.Preview.docThumbnail`, in the existing
`JDirThumb` slots, cache and LRU; icon first, swapped when the picture
lands): a PDF's and a DOCX's first page on white with a thin grey edge
(both run one at a time, like WebP/JXL/GIF); an EPUB's cover (EPUB 3
`cover-image`, EPUB 2 `meta name="cover"`, an image item named cover, else
the first chapter's first local picture); ODT/ODS/ODP/ODG (and templates)
`Thumbnails/thumbnail.png`, OOXML `docProps/thumbnail.jpeg|jpg|png`; prose
text files (text, Markdown, licence, log) a mini page: the first 4 KiB,
20 lines in CMeDit Fine on an A4 card (`FineFont.renderMiniPage`). Code
files keep their language icons (a page of code at 96 px is grey noise,
the icon says more). Anything that fails keeps its icon.

**Pixels.** The panel is one of `dirOccluders`, so every tile under it is
unplaced (kitty) or damaged and repainted (sixel) by the plan 0048
occlusion code, and comes back on close without a re-upload on kitty.
Quick Look's picture has its own kitty ids (2700000000..2800000000) and
placement (300000), is uploaded once per answer and cell rect, unplaced
when a menu-bar dropdown covers it, and freed (`a=d,d=I`) when the answer
is text or the panel closes, also when it closes by opening the file (the
view is gone by the next frame). On sixel it is painted after the tiles
and its rect is damage when it goes. Without pictures (or under a menu)
the body says `[picture W × H]`.

**Modules.** `Cmedit.QuickLook` (pure, cold): kinds, the request
(`QLWant`) and answer (`QLResult`), the model (`qlRetarget`, `qlTurnPage`,
`qlLanded`, `qlShown`), the panel geometry shared by Render, the hub's
clicks and the overlay, header/footer text, text decoding and wrapping.
`Cmedit.Preview` (IO, cold): the loaders and thumbnails, given a
`PreviewEnv` the driver builds (`App.previewEnvFor`: the archive reader
and budget, the font provider for a PDF's missing fonts, the DOCX page
pipeline, the reading views' text). Hub: `edQuickLook`/`edQuickLookGen`,
`quickLookKey`/`quickLookMouse`/`quickLookStep` (run after every key in
`update`), `CxQuickLook`. Driver: `quickLookUpkeep` after `dirUpkeep` in
`renderNow`, `SMQuickLook`, `DirOverlay`'s `ddQLCache` (≤ 8 answers,
≤ 64 MB).

### Decisions

- **Keyed by request, not by event.** The hub only says what it wants
  (`quickLookWant`: path, kind, page, body pixels and cells, session); the
  driver serves it from its cache or starts the job and drops answers for
  anything else, like `dirUpkeep` and the page views. No new `Effect`: the
  want is derived state the driver polls each frame, so a resize, a page
  turn or a step is one code path and a stale answer can never land.
- **Sessions, not mtimes.** Every `Space` is a new generation; stepping
  within a session reuses cached answers (back to the previous file is
  instant), a new session reads again. Cheaper than statting on every
  frame, and a file edited while its preview is open is re-read by
  closing and reopening.
- **The panel covers the grid** rather than floating over part of it:
  the most pixels for the picture, and one rect to occlude (a partly
  covered tile would have to be cut).
- **No menus over the preview from the grid.** A right click closes it
  (the tile menu would occlude the picture it is about); the menu bar
  still opens over it and the picture is unplaced while a dropdown
  overlaps.
- **DOCX pages are heavy, EPUB covers and package previews light**: a
  cover or embedded PNG is one member and a scaled decode; a page is a
  layout.
- **The thumbnail cap went from 1024 to 4096 px a side** (`maxThumbBox`):
  Quick Look's pictures come through `thumbnailFile` at the body's size,
  which on a 4K terminal is ~3800 × 2000. An SVG is rasterised within
  `maxVecRasterPixels` (4 MP) whatever the box.
- **No new config key.** Space was unbound in the grid.

### Measurements

Thumbnails at a 120 × 96 box and Quick Look at 1800 × 1000 px
(`docs/plans/bench/ThumbDocBench.hs`, -O2, system fonts; files are local
documents, named here only by kind and size; cold run, the warm one within
10%):

| File | Thumbnail | Quick Look |
|---|---|---|
| PDF, 5–140 KB, 1–2 pages | 5–21 ms | 39–124 ms |
| PDF, 0.5–1.8 MB, 2–26 pages | 11–126 ms | 41–180 ms |
| PDF, 8 MB, 62 pages | 250 ms | 330 ms |
| PDF, 13 MB scan (page 1 is a 3044 × 4050 JPEG) | 600 ms | 680 ms |
| DOCX, 20–280 KB | 22–48 ms | 55–84 ms |
| ODT with `Thumbnails/thumbnail.png`, 14–100 KB | 0.5–0.7 ms | 1–20 ms (text) |
| EPUB, 1200 × 1800 JPEG cover (generated) | 4 ms | 41 ms |
| Markdown, 62 KB (mini page) | 8 ms | 0.4 ms (text) |

In the PTY harness (`quicklook`): `Space` to the picture placed 0.11 s,
the PDF page 0.12 s, the DOCX page 0.10 s.

**200 PDFs** (`docs/plans/bench/pty_docthumbs_bench.py`: 200 hard links
to one file, Right pressed 60 times while thumbnails are made, time until
the status bar's position moves; the harness's floor is 22 ms, measured on
a folder of 200 files without thumbnails):

| Folder of | Before | After |
|---|---|---|
| 1.6 MB PDF | median 22 ms, max 38 | median 22 ms, max 24 |
| 8 MB PDF | — | median 22 ms, p90 50, max 60 |
| 13 MB scan | median 166 ms, p90 177, max 185 | median 22 ms, p90 41, max 43 |
| 13 MB scan, sixel | median 161 ms | median 7 ms, p90 26, max 31 |

The "before" was a GC stall, not CPU: a loop that allocates nothing
cannot be interrupted, so when the event loop needed a collection it
waited for the thumbnail job to reach a heap check. A 1 ms ticker thread
next to the scan's thumbnail saw a 257 ms gap. Two loops held it:
`Raster.prescaleRGBA`/`prescaleMask` (the 12 MP image reduced to the page
cap) now yield once per source row (`rowYield`), and `PdfImage` (its
per-pixel colour conversion and masks) is built with `-fno-omit-yields`.
The longest gap fell to 20–26 ms; the page's scene time did not move
(454 → 460 ms). Both also make a kill land promptly in the PDF page view.

### Tests

- `test/QuickLookSpec.hs`: kinds; the model (an answer lands only for the
  current request, pages turn within what was reported, shown only for the
  same file/page/session while it fits, retarget keeps the session, the
  cache key); geometry (panel and body, pixel clamps, a picture centred and
  never outside the body, degenerate areas, card layout); header, footer,
  text decoding (NUL, BOM, CR, controls, invalid UTF-8, long lines),
  wrapping (wide characters), sizes, table lines, hard wrap, mini-page
  lines and drawing; the hub (Space opens with the body's cells and
  pixels, Space/Esc close, arrows and wheel step and the preview follows,
  each Space a new session, Esc closes before the marks and keeps them,
  Enter opens and closes, click outside / `[×]` close, a click inside
  keeps it and leaves the grid alone, double click opens, another key
  closes, PgDn turns and the request follows, stale answers do not show,
  the context entry and running it, hint buttons in and out of Quick Look
  and paging hints, `..` previews the parent, the path field closes it);
  the renderer (title, `[×]`, Loading…, footer, text with wide characters,
  errors, blank picture cells on a pixel terminal, `[picture …]` without,
  tiles occluded); the overlay (cached answers, kitty upload and placement
  once, nothing re-sent on an unchanged frame, the image freed on close and
  when the view is gone, sixel painted and its rect returned as damage on
  close); EPUB cover selection (EPUB 3, EPUB 2, by name, a cover page that
  is not a picture, the first chapter's picture skipping data and remote
  URIs); package thumbnail members; and the loaders on fixtures written by
  the test (a text file, a binary `.txt`, a FIFO that must not be read, a
  two-page PDF, a broken PDF, a DOCX, EPUBs with and without a cover, an
  ODT with its thumbnail, a truncated archive, a highlighted `.hs`, a PNG,
  a folder, a vanished file).
- `docs/plans/bench/pty_folderview.py`: `quicklook` (kitty: picture under
  its own ids with the tiles unplaced, the title's size, step to a PDF and
  turn its page, the DOCX page, text frees the picture, Esc re-places the
  tiles, Esc order with marks, Enter opens and every Quick Look image is
  freed), `quicklook_sixel` (a large sixel, the text replaces its pixels,
  after closing every sixel cell on screen belongs to a tile painted after
  the close, none on the bars), `doc_thumbs` (three page-like thumbnails:
  the PDF, the DOCX, the text file), `doc_thumbs_sixel` (the document tiles
  re-sent with their thumbnails, no pixels outside the grid).

### Left out / known limitations

- Animated GIF/WebP preview only their first frame; no video, audio or
  archive-contents previews (an archive shows its card).
- PPTX/ODP have no slide renderer: the embedded preview, else a card.
  A DOCX without a renderable first page falls back to its text.
- PDF pages with images are decoded at full resolution before the page
  cap reduces them (that is the PDF page view's pipeline); a scanned PDF's
  thumbnail costs as much as viewing its first page (0.6 s above). A
  thumbnail-sized decode (JPEG at 1/8) would make those ~10× cheaper.
- Within a session a file changed on disk keeps its cached preview
  (reopen to re-read); thumbnails follow the existing size-keyed cache.
- The picture is unplaced, not cut, when a menu-bar dropdown overlaps
  it.
- Mini pages are for prose; code keeps its language icon by choice.

## Section 5: polish

### Goal

Three things a file manager is expected to do that the folder view did
not: rename and name new items in place (not in a dialog), show git status
on the tiles, and show what type-ahead has gathered. Then the review's
should-fix items and nits from the merges (below).

### What was built

- **Naming in place** (`Cmedit.InlineEdit`, pure and cold). F2 / Rename…,
  Ins / New File and Ctrl+Shift+N / New Folder turn the tile's label into
  a field (`inlineFieldRect`, shared by Render, the mouse and the caret;
  the picture label of that tile is not placed meanwhile). A file's stem
  is selected, a folder's whole name; a new item is a placeholder tile in
  the model (`dvPhantom`, sorted in among its kind) with `untitled.txt` /
  `New Folder` (numbered when taken), created only when committed, so Esc
  leaves nothing. The field has a word-wise caret, Shift selections,
  Ctrl+A, Ctrl+V as text (control characters dropped), Ctrl+C/X of the
  field's text, Backspace/Delete/Ctrl+W; Enter, Tab, a click outside or
  any key that leaves commit; Esc cancels, before everything else Esc
  does. Names are checked (`validateNameFor`: empty, blank, `.`/`..`,
  control characters, `/`, 255 UTF-8 bytes; on Windows also `\:*?"<>|`, a
  trailing dot or space, reserved device names), then the driver
  (`EffInlineCommit`) refuses a taken name by `lstat` (a case-only rename
  is allowed), renames with `renamePathSafe` or creates with
  `createDirectory` / `rawCreateNew` (`O_EXCL`). A refusal (rule or
  driver: "that name is taken", "permission denied", ...) keeps the field
  open with the reason in the counts line; an edit whose keys went
  elsewhere ends and the status says why. Success re-lists, selects,
  reveals in the explorer and retargets open documents (`renamePaths`,
  so the nav history, the file clipboard's paths and the explorer agree).
- **Git badges** (`Cmedit.GitStatus`, cold; `folder-git = on|off`, a
  Settings row). A `JGit` job per request (latest wins) runs `git status
  --porcelain=v1 -z --ignored=matching` in the folder with no optional
  locks and no fsmonitor, git's environment overrides removed, output
  capped at 8 MiB and time at 5 s; nothing runs outside a work tree
  (`findRepoRoot`) or without git. Requests are keyed by folder, listing
  generation and a bump counter (saves; the index's mtime moving, seen by
  the freshness poll), so refreshes, file operations, saves and git
  commands elsewhere re-run it; stale answers are dropped. Records map onto
  tiles (`gitMarksFor`): own state, else the highest state inside a folder
  (ignored inside does not count), else, inside an untracked or ignored
  folder, every tile. Pictures: a disc with a rim and letter (a dot for a
  folder's inside) composited at the picture's bottom-right
  (`Icons.badgeImage`, `PicBadge` in the picture key; kitty uploads one
  picture per icon and badge, sixel re-sends what changed); cells: a
  coloured letter in the label row's margin; ignored tiles dimmed.
  Colours from `resolvedTheme`.
- **Type-ahead display.** The typed text (`edTypeAhead`, up to 64
  characters, copied) shows in the counts line as "Go to: …" (with "(no
  name starts with that)" when nothing matches) and clears a second after
  the last letter: a kept timer per generation (`typeAheadDue`,
  `TypeAheadTick`, `typeAheadExpire`), so a stream of other events does
  not postpone it. While it runs `.`, `+`, `=` and `-` are part of the
  name; Space stays Quick Look and `/` the search.

### Decisions

- The edit is global state tied to a document and folder (as Quick Look
  is), not part of `DirView`: one field at a time, and leaving the
  document or folder commits it (`inlineStep`).
- The placeholder is part of the model so geometry, hit-testing, the
  overlay and scrolling need no special case; it is never on disk.
- Click elsewhere commits (Finder, Explorer); a name the rules refuse at
  that moment cancels with the reason rather than trapping the keys.
- A new file is selected, not opened (the explorer's dialog opens it; in a
  grid of files the next thing is usually another name).
- The explorer keeps its dialogs for rename and new items (out of scope);
  a search hit (another folder) renames with the dialog; the folder tile's
  menu keeps "New File or Folder…" (it creates inside that folder).
- Git badges are in the picture key rather than a separate placement: one
  placement per tile, no z-order or occlusion cases, and kitty's upload
  cache already shares identical pictures.
- No status-bar git summary: status totals belong to section 4b.

### Tests

- `FolderPolishSpec` (new, 98 checks): the field model (stem, wide
  names, cut, paste cleaning, word moves), name rules (POSIX and Windows,
  byte limit counted in UTF-8), suggested names; the hub's state machine
  (F2 file/folder selection, commit, cancel, unchanged name, refused name,
  busy until the driver answers, refusal and success callbacks, Ins
  placeholder and Esc, create on Enter, Ctrl+Shift+N sort position, click
  elsewhere commits, F5 commits then refreshes, Space types a space, the
  edited tile's cell and pixel labels, Ctrl+V); porcelain parsing (renames
  with two paths, spaces, newlines, an unfinished last record),
  classification, root-relative mapping (subfolder, aggregate, own record
  winning, ignored inside not counting, whole untracked folder); badges
  landing, dropped for another folder, off in the settings, drawn in cells;
  type-ahead (narrowing, display, expiry by generation, no match, ended by
  another key, Space still Quick Look, a dot continuing a name). `DirViewSpec`'s
  context-menu checks now expect the inline rename and New File.
- PTY (`pty_folderview.py`): `inline_rename` and `inline_rename_sixel`
  (rename, cancel, taken name refused with the field kept, Ins creates
  only on Enter, Ctrl+Shift+N + Esc creates nothing, the empty grid's New
  Folder), `inline_fine` (CMeDit Fine labels: the field in cells over the
  picture label), `git_badges` (kitty: modified, staged, untracked,
  ignored and a folder with a change inside each get their own picture,
  two clean files share one; `git add` in another process re-badges within
  the poll) and `git_badges_sixel` (the tile is re-sent; no stray pixels),
  `typeahead` ("Go to: no", cleared after the pause, notes.md selected).
  The scratch repository is under `~/.cache/cmedit-work/p49/s5`.

### Left out / known limitations

- No inline rename in the explorer, and no multi-tile rename.
- Git: submodules get no badge (`--ignore-submodules=all`, see the review
  fixes below); a repository whose status takes over 5 s shows no badges
  (the run is stopped, and "git took too long" is not surfaced); output
  past 16 MiB keeps the badges read so far; renames show as a deletion and
  an untracked file (`--no-renames`).
- The type-ahead window (1 s) is fixed, not a setting.

## Review fixes after the merges

From the integration review of the merges (sections 1, 3, 4a and plan
0050) and the safe-call rework; each is fixed and, where it can be, tested.

- **"Esc Stop" shown when Esc would not stop.** One predicate now:
  `workEscContext` (no dialog, context menu, breadcrumb list, completion,
  file drag; the grid holding the keys with no marks, search, path field,
  Quick Look or name edit; or the explorer). `fileOpEscStops` (grid and
  explorer hint rows, the explorer's Esc, the grid's Esc chain) and
  `xferEscCancels` are built on it, and `workCancelItems` labels a row
  `Esc` only when that predicate holds for the editor with the menu
  closed, so never while already stopping or when marks or a search would
  take the Esc first.
- **Transfer receive wrote through a Handle.** `XferEngine` now creates the
  part with `rawCreateNew` (`O_EXCL`, 0666 less the umask, as before) on
  the first free `FileCopy.tempName`, writes with `rawWrite`, and closes
  once (a failed close fails the file); create and cleanup are masked
  together.
- **Exit not strictly bounded for the transfer job.** `xferShutdown`'s
  kill runs on a forked thread and the exit waits for it at most
  `xferKillWaitUs` (0.5 s).
- **fd leak window in the download's open.** `rawOpenRead` up to its
  `finally` is masked (the body runs restored).
- **`leafCopy` could delete a file it did not create.** A `created` flag,
  set masked with the exclusive create (file or link), gates the discard.
- **`removeTreeSafe` hid the real error.** An entry whose `lstat` fails
  for anything but "gone" stops the delete with that error (test:
  `FolderPolishSpec`, a folder that can be listed but not searched reports
  a permission error, not "not empty").
- **Windows long paths.** `withLongPath` normalises with
  `GetFullPathNameW` (relative parts, `/`, `.`/`..`) before adding
  `\\?\`; `\\?\` and `\\.\` paths are left alone.
  `ERROR_INVALID_NAME` (123) and `ERROR_DIRECTORY` (267) map to
  `InvalidArgument` "the name is not valid" and `InappropriateType` "not a
  folder". (`make windows-check`; no Windows run.)
- **32-bit large files.** `cbits/cmedit_term.c` defines
  `_FILE_OFFSET_BITS 64` before its includes.
- **Shared slow-unlink shim.** `pty_folderview.py`'s `build_slow_shim`
  compiles into the scenario's own scratch home.
- **Flaky "pty: 128 KiB ptyWrite arrives intact".** The shell prints a
  marker after `stty raw -echo`; the test waits for it (5 s bound) before
  writing, and still compares every byte.
- **A pre-filled dialog opened by mouse lost "first key replaces".** The
  dialog dispatch no longer ends the window on events nobody pressed
  (`passiveEvent`: mouse releases and plain motion, the wheel, focus,
  resize, terminal replies), which covers every pre-filled dialog (test:
  a release and a motion, then a letter, replace the Find term).

## Review fixes after the section 5 review

The final review of section 5 (commit 4eaa47f) found two blockers and a
set of should-fix items; all are fixed here and supersede what section 5
above says about them.

- **B1: git badges ran code from the repository.** A plain `git status`
  in an untrusted repository runs its clean filters (when the index's stat
  data is stale), its long-running process filters, filters defined in
  files it includes, and recurses into submodules, running theirs; checked
  by hand with git 2.47.3 (each wrote to a marker file). The run is now
  hardened (folder-view.md, "Trust model"): the names of every configured
  filter are read first (`git config -z --show-scope --includes
  --get-regexp '^filter\.'`, which runs nothing: `GIT_TRACE` shows no
  child), and every one from an untrusted scope (local, worktree, or
  anything they include) is switched off on the command line
  (`filter.N.clean=`, `.smudge=`, `.process=`, `.required=false`; git
  runs a driver only when its command is non-empty); names that cannot be
  written as `-c` keys, or more than 64, mean no status (fail closed).
  Also `--ignore-submodules=all`, `submodule.recurse=false`,
  `status.submoduleSummary=false`, `core.fsmonitor=false`,
  `--no-optional-locks` (no index write, so no `post-index-change` hook),
  `core.hooksPath=/dev/null` on POSIX, `--no-renames`,
  `safe.bareRepository=explicit`, `--no-pager`, and an environment
  without `GIT_DIR`-style overrides and with lazy fetches and transports
  off. `folder-git` stays on by default: every vector found is
  neutralised and the remaining case (unexpressible filter names) fails
  closed. Tests: a `FolderPolishSpec` check builds the hostile repository
  (required clean filter, process filter, include-defined filter,
  submodule with its own filter) and checks that `gitStatusIn` ran
  nothing yet badged `mod.py`, and that plain git there does run them;
  PTY `git_hostile` does the same through the editor (badges drawn,
  marker absent; the control ran clean, include, process and submodule).
- **B2: inline rename replaced a file differing only in case.** The
  driver now compares identities (`Term.pathIdentity`: device and inode;
  Windows volume serial and file index via `GetFileInformationByHandle`):
  a rename goes ahead only when the new name is free or is the same file
  with a case-only change (`InlineEdit.renameCheck`); a distinct
  `Notes.md` beside `notes.md` (or a hard link) is "that name is taken".
  Unit tests for `renameCheck`, `pathIdentity` (missing, distinct, hard
  link) and `renameNoReplaceSafe`; PTY `inline_case_clash`.
- **S1: no-replace rename in `Cmedit.Term`.** `renameNoReplaceSafe`:
  Linux `renameat2(RENAME_NOREPLACE)` (raw syscall), macOS
  `renamex_np(RENAME_EXCL)`, with an `lstat`-then-`rename` fallback on
  file systems without the flag; Windows `MoveFileExW` with flags 0. Used
  for the inline rename of a free name, `FileCopy.renameNoReplace` (every
  part into place), a Replace's set-aside and put-back, and the transfer's
  receive.
- **S2: unhandled keys committed.** Only Enter, Tab/Shift+Tab and a press
  outside the field commit; every other key the field does not use is
  swallowed (F5, PgUp/PgDn, Ctrl/Alt chords). Ctrl+Z restores the
  original name, Ctrl+U/Ctrl+K delete to the start/end. Tests: unit
  (F5, PgDn, Ctrl+S/O/Q, Alt+F swallowed with no effects; Ctrl+Z, Ctrl+U,
  Ctrl+K, Tab) and PTY `inline_keys` (Ctrl+Z, F5, PgDn, Ctrl+U, Ctrl+K,
  Ctrl+S, Ctrl+O and F10 rename nothing, Enter then does).
- **S3: focus moving committed.** Nothing commits when the keys go
  elsewhere: the edit is suspended while the menu bar, a dialog (an
  asynchronous one too) or another panel has the keys and resumes after;
  only the folder view moving on (another folder or document) cancels it,
  with a status. F10 opens the menus without committing, and Edit ▸ Cut,
  Copy, Paste, Select All act on the field, so the hint bar's F10 stays.
  Tests: unit (F10 → menu focus, no commit; Edit ▸ Paste asks the
  clipboard; a dialog in front swallows keys without committing and the
  edit resumes when it closes; moving to another folder cancels).
- **S4: the renamed file disappearing.** A listing of the folder that no
  longer has the file ends the edit ("… is no longer there; nothing was
  renamed", `EditorDoc.inlineVanished`); a does-not-exist answer from the
  driver does too (`inlineGone`). Unit tests; PTY `inline_vanish` (also a
  new file's name taken by another program meanwhile: refused, the other
  file intact).
- **S5: git output decoded whole.** `gitMarksFor` works on `ByteString`s:
  records outside the folder's prefix are skipped as bytes, the rest are
  folded strictly into one entry per tile (the next component, copied),
  and only tile names are decoded. Cap raised from 8 to 16 MiB (bytes are
  cheap now; the cap bounds the read, not a decode). Measured with
  `~/.cache/cmedit-work/p49/review5/mem.py`, a repository of 110 folders
  × 1000 committed-then-deleted files (4.73 MB of porcelain), folder-font
  = terminal, kitty replies, VmHWM after 8 s:

  | | folder-git = off | folder-git = on |
  |---|---|---|
  | before (4eaa47f) | 63.9 MB | 212.3 MB (the review: 402 MB) |
  | after | 64.9 MB | 81.2 MB |

  (a clean folder added to the repository got a different picture from
  the changed ones, so the badges did land.)
- **S6: a timeout killed only git.** git runs in its own process group
  (`create_group`); a timeout, the cap or a superseding request calls
  `Term.killProcessTree`: `SIGTERM` to the group, `SIGKILL` after 0.3 s if
  git has not exited. Windows has no process groups: only git is
  terminated there (documented in folder-view.md).
- **S7: Windows lookup and decoding.** `findGit` searches only the
  absolute directories of `PATH` (never the current directory, which may
  be the untrusted folder); output is decoded as UTF-8 on Windows (what
  git writes), with the file-system encoding elsewhere.
- **S8: worktrees and submodules never refreshed.** `git rev-parse
  --show-toplevel --absolute-git-dir` gives git's own root and git
  directory, so the poll watches the right `index` even when `.git` is a
  file; the prefix is computed against git's root (fixes the root nit too).
- **Nits.** An unchanged field never renames (compared with the field's
  initial text, so `bad\xff.txt` is not renamed to its U+FFFD form; unit
  and PTY `inline_badname`); `followHeld` includes `edInline`; the
  leftover `.cmedit-part` when the 0.5 s exit wait expires mid-receive is
  documented (folder-view.md, "Esc and quit"); `winLongPath`'s device
  check runs on the normalised path; error 267 reads "the folder name is
  not valid, or it is not a folder"; `gitWant`'s comment matches the code;
  the context menu shows Ctrl+Shift+N only when the kitty keyboard
  protocol is on (the manual says so); Space continues an active
  type-ahead (on its own it is still Quick Look); names: leading and
  trailing spaces (and all-space names) are legal on POSIX, CONIN$ and
  CONOUT$ are reserved on Windows, and the Windows length is counted in
  UTF-16 units.
