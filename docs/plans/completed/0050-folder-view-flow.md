# 0050: Folder view flow

**Status:** ✅ done (2026-12-11). Section 1 (moving files), section 3
(navigation, with its review fixes), section 4a (Quick Look and
document thumbnails), section 4b (sorting, details view and totals) and
section 5 (polish: naming in place, git badges, the type-ahead display)
are built and reviewed; 4a and 4b were merged together ("Sections 4a and
4b together", with their review fixes in "Section 4 review fixes"),
section 5 beside them ("Review fixes after the merges", "Review fixes
after the section 5 review"), and the two lines into one ("Sections 4
and 5 together"). Plan 0051 (kitty file transfer) is merged beside them: how Esc, the hint bar, the context menus
and quitting share the work between a move or copy and a transfer is in
plan 0051, "Living with plan 0050", and `folder-view.md`, "Esc and quit
with background work". The final release review's fixes are in "Final
release review fixes". Merged with main after main's plan 0049 (kitty
Full Graphics Mode, Prose View, `--gui`) landed there first: this plan
was renumbered from 0049 to 0050 and the transfer plan from 0050 to 0051
(old commit messages keep the old numbers); see "Merge with main's plan
0049". **Kind:** capability, on top of the graphical folder view (plan
0047).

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

## The freeze when cancelling a large copy (after the merge with plan 0051)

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
- Uploads (plan 0051) still write through a Handle from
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
cap) now yield once per source row (`rowYield`; replaced by a
per-row safe point after review, see "Section 4 review fixes"), and `PdfImage` (its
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
Size and Type (extension, then name; after review the Type column's kind first, then extension, then name); ascending or descending; Folders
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

## Sections 4a and 4b together

Built on separate branches and merged; this is what the merge had to
decide and fix so the two read as one feature.

### Decisions

- **Quick Look over the details list** is the same panel: its geometry
  never depended on the layout, so over the list it covers the column
  headers too (a click there is inside the panel and sorts nothing) and
  the one-row icons are occluded like grid tiles (`dirOccluders`). The
  arrows step through the grid's own handler, so in the list Up and Down
  move one row; the footer and the hint bar name `↑↓` there and `←→`
  over the grid (`qlFooter` takes the layout).
- **Ctrl+1 / Ctrl+2 and Alt+S / Alt+Shift+S in Quick Look close it and
  act.** It is the rule every other non-Quick-Look key already followed
  (F5, Ctrl+A, Delete: "any other key closes it and does what it does in
  the grid"), so no special case was added; the rule is now written down
  in `quickLookKey` and tested. The View menu's and the empty area's
  entries act under an open panel, as any menu over it does.
- **The preview follows the selected path.** A re-sort keeps the
  selection by path; `quickLookStep` compares paths; and it now also runs
  when a listing lands (`dirViewListed`: the freshness poll, re-lists after
  file operations), which before waited for the next key. It moved from
  the hub to `EditorDoc` for that.
- **The status bar stays the view's own** with Quick Look open (the
  selection's facts, or the marked totals Quick Look keeps); the panel's
  only message ("Nothing to look at") is short, so the date-truncation
  rule needed nothing new.
- **One stat, one date format.** The panel's title shows the listing's
  date (4b's `deMtime`, `fmtModifiedFull`) until the loader's lands; the
  loader reads size and date with one `Term.listStat` instead of
  `statEntry` plus `getModificationTime`, and formats the date the same
  way; the folder card counts with `listStat` too, so a link to a folder
  is a folder there as in the listing (hidden files are still counted).
- **Thumbnails stay the grid's.** 4b's `dirThumbWants` gate already
  covered 4a's document thumbnails; tests and a PTY scenario now prove
  that switching to the list leaves no thumbnail or Fine-label placement
  (kitty) and no pixels outside the icon column (sixel).
- **Hint row order.** Both sections added hints, and the row is cut from
  the right: `A+S Sort` and `^2 Details`/`^1 Grid` (with zoom) moved before
  the clipboard keys so a 120-cell row shows them beside
  `Space QuickLook`.

### Tests

- `test/QuickLookSpec.hs`, `detailsTests` (27 checks): Space in the list,
  Down/Up by a row, the panel over the headers and every row, Esc brings
  the pictures back, a header click under the panel does not sort, Esc
  order with marks, Ctrl+1 / Ctrl+2 / Alt+S / Alt+Shift+S close and act,
  menu sorting and layout under the panel keep the file and session, a
  re-list keeps the preview on its path or follows the selection when the
  file went, hint and footer arrows, the 120-cell hint row, the status
  unchanged by the panel, the listing's date in the title; the overlay:
  no thumbnail wants in the list, the list places only 2x1 `PicIcon`s and
  deletes every grid placement it does not reuse, Quick Look over the list
  unplaces every row and closing re-places them (kitty), the grid's boxes
  and Quick Look's rect are damage (sixel). Header-date and footer checks
  in `textTests`.
- `pty_folderview.py`: `quicklook_details` (kitty) and
  `quicklook_details_sixel`: after the grid's document thumbnails, Ctrl+2
  leaves only 2x1 placements (sixel: pixels only in the icon column);
  Space over the list unplaces every row; Down steps through the PDF, the
  DOCX and text; footer and hints name Up/Down; the status follows;
  Ctrl+1 and Alt+S close and act; Esc before marks; nothing left at the
  end.
- After the merge: 9606 tests at -O1 and at -O0, `make windows-check`
  clean, all 42 `pty_folderview.py` scenarios, `pty_transfer.py` 10/10,
  `pty_hints.py` and `pty_term.py` pass.

## Section 4 review fixes

The final review of 4a, 4b and their merge found four things worth fixing
and eleven smaller ones. All are fixed; measurements are on this machine,
`+RTS -N2 -qm` for the benches.

### Should-fix

**1. `rowYield` starved the prescale under contention.** An explicit
`yield` per source row hands the rest of the timeslice to whatever else
runs on the capability. Jobs are pinned (`-qm`, `forkOn`), so beside one
busy thread on the same capability the loop advanced one row per
competitor timeslice. The GC-sync problem it fixed only needs a heap
check per row, not a yield: `Cmedit.RasterPrescale` (new, a hot module at
full `-O2`; `Raster` re-exports it) calls `rowSafePoint`, a NOINLINE tiny
allocation, at the start of each source row. That is a safe point for a
GC sync, a timer context switch and a kill, and it costs nothing
measurable. Building the module with `-fno-omit-yields` instead was tried
and rejected: it made the page about 20 % slower alone and 1.5 times
slower beside a competitor than the safe point.

`ThumbDocBench --contended N [PDF...]` (new) times the prescale
(3044×4050 → 707×1000) and each PDF's page through the PDF view's path
(parse, scene, raster at 1200×1700) on capability 0, alone and beside N
spinning threads `forkOn`'d to capability 0. With one competitor:

| Build | Prescale alone | with 1 | 12 MP scan page alone | with 1 | 24 MP scan page alone | with 1 |
|---|---|---|---|---|---|---|
| `yield` per row (before) | 55–80 ms | (6.0 s in review) | 645 ms | 243.7 s | 862 ms | 189.3 s |
| `-fno-omit-yields` (rejected) | 73–83 ms | 133 ms | 785–801 ms | 1437 ms | 1013–1030 ms | 1910 ms |
| safe point (chosen) | 54–56 ms | 94 ms | 661–683 ms | 1194–1220 ms | 868–892 ms | 1609–1640 ms |

The safe point costs about twice alone with one competitor, which is the
fair share. The GC-sync fix is kept: `pty_docthumbs_bench.py`, 200 links
to the 12 MP scan, keys median 22.3 ms, p90 32.9, max 43.2 (a second run:
22.2 / 26.3 / 43.8). That is the same as with `rowYield` (22 / 41 / 43),
and the harness's floor is 22 ms.

**2. PDF thumbnails and Quick Look used the whole document's budget.**
`Preview.PdfLimits` gives each its own: thumbnails (`thumbPdfLimits`)
32 MiB of file, 128 MiB decoded, 3 M tokens and 40 000 page commands;
Quick Look (`qlPdfLimits`) 64 MiB, 192 MiB, 4 M tokens and 150 000
commands. The PDF view keeps `fuelDefault` and `maxPageCmds` (1 M).
`PdfRender.RenderEnv` gained `reMaxCmds` (under `maxPageCmds`), with
`defaultRenderEnv` for every other caller. The new note `budgetSpent` is
set when fuel runs out, and `pageCutShort` reports either note. A page
cut short is `Left`: the tile keeps its icon, and Quick Look says "This
page is too complex for a preview. Enter opens the file." The command cap
does the real work. An image charges pixels/16 tokens, so a token cap
tight enough for a page of 400 000 strokes would refuse ordinary scans;
the first attempt (300 k tokens, 32 MB decoded) did exactly that.

`ThumbDocBench --one thumb|ql FILE` (time, then VmHWM, one process each):

| File | Thumbnail before | after | Quick Look before | after |
|---|---|---|---|---|
| 400 000 strokes, 7 MB | 3576 ms, 491 MB | 81 ms, 70 MB (icon) | 7670 ms, 323 MB | 321 ms, 159 MB ("too complex") |
| 12 MP scan, 4.8 MB | 509 ms, 184 MB | 495 ms, 184 MB | 598 ms, ~199 MB | 590 ms, ~199 MB |
| 24 MP scan, 9.4 MB | 815 ms, 286 MB | 784 ms, 286 MB | 1002 ms, ~316 MB | 954 ms, ~328 MB |

The review measured 3.6 s per thumbnail (three reached 696 MB VmHWM) and
a 9.8 s, 980 MB Quick Look for such a file. Eight local documents of
ordinary kinds (reports, slides, scans) all still get thumbnails, in
42–539 ms at 55–207 MB.

**3. `ddQLCache` outlived the panel.** `DirOverlay.qlSession`, run by
`quickLookUpkeep` every frame, empties the cache and drops the kept PDF
when no panel shows. While one does, it keeps only the current session's
entries. It is O(1) when nothing is held.

**4. Marked totals were recomputed every frame.** `dvMarkTotals`
(`MarkTotals`: count, folders, bytes, sized files) is kept with the
marks. `collapseMarks` and `normalizeMarks` recompute it when marks
change. `dvSelectRange` and `dvSelectAll` sum the slice they already
take. Every site that clears the marks resets it, and a re-list
recomputes it. `dirTotalsStatus` reads it, falling back to a recount
only if the counts disagree. Review's `rv.py big` (20 000 files, Ctrl+A,
then Shift+Up): before, 157–159 ms per key; after, median 93 ms, max
95 ms. The review's baseline for a key with nothing marked was 94 ms.
Computing the totals once per change takes 9–17 ms at 20 000 marks.

### Nits

- **F10 in Quick Look** opens the menu bar with the panel kept
  (`keepForMenu`: the grid's handler runs, and if the focus became
  `FMenu` the panel is restored). An Alt+letter menu key does the same.
  This matches a click on the menu bar, the manual and `folder-view.md`.
  Shift+F10's context menu still closes the panel.
- **Failed thumbnails** (`Nothing`, 0 bytes) are bounded by count as well
  as bytes: `maxThumbCacheEntries` = 4096, oldest first.
- **Alt+Shift+letter.** 4b's `Input.otherKey` change makes kitty report
  Alt+Shift+letter as the capital, as legacy terminals always have (ESC
  and the capital). The old handlers only matched lower case (menu
  letters apart), so on a legacy terminal Alt+Shift+Z did nothing, and
  after 4b it did nothing under kitty either, where it had wrapped. `handleAlt` folds every capital to its letter except
  the folder view's Alt+Shift+S, and so does the search panel's
  `handleSearchKey`. Every Alt+Shift+letter now does what Alt+letter
  does, on every terminal (Alt+Shift+Z wraps, Alt+Shift+F opens File,
  Alt+Shift+C toggles case in Find in Files). The only exception is
  Alt+Shift+S, which reverses the folder view's order. Menus over
  dialogs, CSV and the terminal panel route through `handleAlt` or pass
  the key on. The terminal panel's child gets ESC and the capital, as
  from a legacy terminal.
- **`^1`/`^2` hints and the menus' Ctrl+1/Ctrl+2 labels** show only when
  `edKittyKeys` is set (`layoutKeyFor`). A legacy terminal sends `1` and
  NUL for them.
- **`A+S Sort` is hidden while searching.** Hits keep their relevance
  order.
- **Type sort** is the kind's label (`iconLabel`, case-folded), then the
  extension, then the name, so the Type column reads in groups.
- **`quickLookLoad`** forces facts, picture and body inside its
  `trySync`. Errors read as `friendlyIOError` ("the file is no longer
  there", "permission denied", ...), never a raw exception or a path.
  The loaders' own messages use it too.
- **A PDF page turn in Quick Look** no longer re-reads the file. The
  parsed document stays in `ddQLPdf` (through `PreviewEnv.pePdfKeep`),
  keyed by path, size and session. Only one is kept; it is dropped for
  another file or session and on close (`qlSession`).
- **The range anchor** follows its path across a re-list
  (`dirLoadedItems`), as it already did across a re-sort.
- **Quick Look and the active document.** `restoreDoc`, `pushActive` and
  `freshDocId` clear `edQuickLook`, so any change of the active document
  closes it, including driver-side installs (async loads, the control
  socket). `edDocId` alone cannot tell, because a file loaded after
  `pushActive` keeps the slot's id: the panel came back when its folder
  view did.
- **Narrow details rows.** `detailCols` returns no columns below six
  cells, and every column ends inside the row. `iconRect` clamps the icon
  inside the row, and `iconFits` keeps a tile too narrow for its picture
  in cells (`dirTilePixels`).

### Tests

- `test/QuickLookSpec.hs`:
  - F10 and Alt+F keep the panel, Esc from the menu finds it up, and
    Shift+F10 still closes it.
  - A driver-side install closes it, and switching back does not bring it
    back.
  - Friendly errors (no path, no exception text).
  - PDF limits: the command cap, the byte cap, a too-complex page as
    `Left` for thumbnails and as a message in Quick Look, an ordinary
    page well inside.
  - The kept parse is reused within a session and dropped for another.
  - `qlSession` keeps the current session and empties on close.
  - The thumbnail cache is capped by count.
- `test/DirSortSpec.hs`:
  - Type groups by kind label, then extension, then name.
  - Totals are maintained through Ctrl+A, ranges, toggles, clearing,
    re-lists with new sizes or a file gone, and search; the status reads
    them.
  - The anchor keeps its path across a re-list.
  - `^1`/`^2` and the Ctrl+1/2 labels are absent without kitty keys.
  - `A+S` is hidden in search.
  - Alt+Shift+Z, Alt+Shift+F and the folder view's Alt+Shift+S.
  - Narrow details rows and icons stay inside.
- `pty_folderview.py` `quicklook`: F10 over the panel and Esc back.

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
0051) and the safe-call rework; each is fixed and, where it can be, tested.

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

## Sections 4 and 5 together

`p49/s4` (4a, 4b and their review fixes) merged into `p49/folder-flow`
(section 5 and its reviews). The textual conflicts were the import lists,
the `DirView` record, `newDirDrv`, the settings rows and the context
menu; both sides keep everything. Settings: the folder-git row is 23,
layout, sort, descending and folders-first are 24 to 27,
`nEditingSettings` is 28 (the lint master), linters follow. Decisions
where the two meet:

- **The placeholder sorts with the view.** Section 5 placed a new item's
  placeholder by name among folders or files; with 4b's orders it now
  goes where the item will land once created: `sortEntries` and
  `withPhantom` share one `sortKey`/`keyCompare`, and the placeholder
  keys as the newest item with size 0 (date descending: the top; size:
  among the empty ones; type: by its extension). Checked in all sixteen
  orders (sort × direction × folders-first) against a re-list with the
  item present.
- **Re-sorting under a placeholder.** `dvResort` read the selection's
  path from the already re-ordered view, where the placeholder had moved,
  so the selection jumped to another row. It now takes the old view and
  the new one; the selection and the field stay on the placeholder.
  A re-list keeps it as before.
- **Naming in place in the details list** edits the row's Name column
  (`inlineFieldRect`), the other columns stay visible; the picture
  label path is off in details either way.
- **Git in the details list.** The badge letter (or `●` for a folder with
  changes inside) is drawn in the cell before the name, in the theme's
  git colour, the same on the cell and pixel paths (the details list
  draws no thumbnails or badge pictures, so `PicBadge` is grid-only).
  Ignored rows dim through `dirTileLook` as in the grid; cut and ignored
  together stay dimmed.
- **Keys while editing.** Alt+S, Alt+Shift+S, Ctrl+1 and Ctrl+2 are
  swallowed by the field (no effect, no status); the View menu still
  sorts or switches layout and the field follows. F2 over Quick Look
  closes it before the edit starts, so the two never share Esc; Space in
  the field is a character.
- **Type-ahead and Quick Look.** In Quick Look, Space continues a
  type-ahead that is still showing and otherwise closes the panel, as in
  the grid. Type-ahead clears the marks (and so the totals); the counts
  line shows "Go to: …" instead of totals until it expires. Creating a
  placeholder clears marks and totals; a rename's re-list recomputes
  them.
- **Checked and unchanged.** Section 4 renames nothing, so
  `renameNoReplaceSafe` has no second caller. Thumbnail and Quick Look
  caches are keyed by path and bounded; a renamed file is a new key and
  the old entry ages out. The hint bar shows the inline row while
  editing (no Alt+S, ^1, ^2 or Space). The config recipe is complete for
  the five folder keys.

Tests: `FolderPolishSpec.withSection4Tests` (placement in every order,
re-sort and re-list under a placeholder, the details field and rename,
the swallowed keys, F2 over Quick Look, Space and type-ahead, the badge
cells, dimming, totals and the hint row). PTY: `details_git_inline` and
`details_git_inline_sixel` (badges in the details list, no pictures
outside the rows on kitty and sixel, an in-place rename on disk picking
up its new badge, and a cancelled new item creating nothing).

Verification of the merge: 9804 tests at -O1 and at -O0, `make
windows-check` clean; all 55 `pty_folderview.py` scenarios pass (twice,
the big-disk ones under the lock), all 10 `pty_transfer.py` scenarios,
`pty_hints.py` (6) and `pty_term.py` (10).

## Final release review fixes

The release review of the whole branch (598b2e2, sections 4 and 5 merged)
found one blocker and some smaller items; all are fixed.

- **Blocker: a non-ASCII filter name bypassed the override.**
  `untrustedFilters` turned the name's bytes into `Char`s one per byte and
  the process library re-encoded them in the locale's encoding, so `é`
  reached git as `C3 83 C2 A9`: the `-c filter.<name>.clean=` override
  named a different filter and the real one ran (reproduced with `é`, `漢`
  and `x\xff\xfe`). Now a name is passed only when every byte is printable
  ASCII other than `=`; any other byte means no status for that repository
  (fail closed). Unit tests (`untrustedFilters` on `é`, `漢`, raw bytes,
  tab and DEL; printable ASCII with spaces, quotes and a backslash kept as
  is; and `gitStatusIn` on a real repository per name: nothing ran, no
  badges, plain git ran the filter) and PTY `git_hostile` (the same three
  names through the editor). The reviewer's 29-case adversarial harness
  (`adv.py`: filter names, fsmonitor via include, hooks, worktree config,
  gitfile, linked worktree, submodules, misc command keys, partial clone,
  embedded bare repository, FIFO and `/dev/zero` includes) ran nothing in
  the editor in any case.
- **Quitting left git running.** A repository whose `include.path` is a
  FIFO blocks git; the editor exited and git stayed. `gitShutdown` (exit
  `finally`, beside `xferShutdown`) kills the `JGit` job, whose handler
  stops git's process group, and waits for it at most 0.6 s. PTY
  `git_exit`: quit in 0.03 s, no git left.
- **Repository config could make git allocate GBs.** `core.attributesFile
  = /dev/zero` (or `.git/info/attributes`, a ref, `commondir` linked to
  it) made git allocate about 3 GB/s until the timeout. On POSIX git now
  runs under `ulimit -v` (1 GiB) through `sh` (found like git, in absolute
  PATH entries), with `MALLOC_ARENA_MAX=2` and small pack windows; the
  case dies in 0.1 s at about 0.4 GB (PTY `git_dos`). Without the arena
  limit, a 15 000-file repository (Flutter's, 364 MB of packs) failed
  under a 1 GiB cap ("mmap failed": 20 preload threads × 64 MiB arenas);
  with it, status runs at 125 MB resident. `-c core.attributesFile=`
  works but would drop the user's own global attributes, so it is not
  used. Windows: no cap (timeout and output cap only), documented.
- **Thumbnail jobs shared Quick Look's kept PDF** and cleared it on a miss
  from their own thread: they now run with `previewEnvFor` (no
  `pePdfKeep`).
- **A cancelled Quick Look job could keep its PDF after the panel
  closed**: `qlSession` runs again after the cancel.
- **The placeholder was counted** ("6 files", "8/8" with 5 files): the
  counts line and the status position count real tiles only; the
  placeholder shows no position.
- **The placeholder made a keystroke twice as dear in a big folder** (20
  000 entries: 120 ms against 62 for a rename). The cost was not the sort
  keys but `inlineFieldRect`'s scan of whole paths to a placeholder that
  sorts last; `indexOfPath` now looks at the selection first, and the
  insertion place is a binary search over the (always sorted) listing
  instead of a scan. Now 62 ms, the same as a rename (the reviewer's
  `perf.py`). The place is not stored (nothing to keep right across
  re-listings and order changes); the placeholder stays put while the name
  is typed, and the new item lands where its real name sorts (documented).
- **Docs.** README no longer says `RasterPrescale` is built with
  `-fno-omit-yields`; `FileOpsSpec` is in `cmedit.cabal`'s test modules;
  the manual's key card has F2, Ins and Ctrl+Shift+N, and its Esc order
  starts with the name box and the type-ahead; plans 0050 and 0051 moved
  to `completed/`.
- **Small behaviours.** Esc during a type-ahead only ends it (Quick Look
  stays open under one); `core.fsmonitor=` (empty) instead of `false`, safe
  before git 2.36 (checked on 2.47 against an fsmonitor hook from an
  include); the filter-read/status race with local write access is an
  accepted limitation (folder-view.md); without the kitty keyboard
  protocol the hint bar has a mouse button for the other layout (`☰
  Details`, `⊞ Grid`; a click presses Ctrl+2/Ctrl+1, which the grid
  acts on); a case-only rename between two hard links of one file (where
  rename(2) succeeds and does nothing) is refused as taken (unit test and
  PTY `inline_case_clash`).

## Last review pass (7868a38)

A focused Fable check of the final fixes found no blocker and no way to
make the badge job run a repository's command (48 hostile repositories,
each with a plain-git control; shell quoting of the `sh` wrapper sound).
Its low findings were fixed afterwards: filter names are narrowed further
to ASCII letters, digits and `._+@/-` (quotes, backslashes, spaces and
wildcards could be re-quoted by Windows' CreateProcess, never run there);
a status run that outlasts the timeout on a cold cache is retried once;
the exit's git wait is skipped when no git job is running (a job killed
before it started never fills its done signal); and the teardown steps are
chained with `finally`, so a failure in one cannot skip the git kill.
Accepted: a hostile `.gitattributes` can route files through a filter the
user configured globally (e.g. `lfs`), which is the user's own command.

## Merge with main's plan 0049

`p49/folder-flow` forked from main at 8ec875b; main then gained the
drop-shadow and bounded `FineCache` work (3c6bbd8), Full Graphics Mode,
Prose View and the `--gui` window (f0a3534, its plan 0049) and the Bold,
Italic and Bold Italic faces (2d13bae). Merged into this branch so main
can fast-forward. Decisions:

- **Numbers.** main's 0049 came first, so this plan became 0050 and the
  transfer plan 0051 (`git mv`, every reference in docs, comments, tests
  and PTY scripts that meant ours; main's references kept). The index gains
  a row for main's 0049 (incomplete).
- **Pictures.** `DirOverlay` takes main's lazy model whole: no host label
  or menu bitmap caches (`ddLabels`, `ddMenuCache` and `lruBytes` are
  gone), labels and menus drawn from `ddFontCache` on a kitty upload miss
  or sixel resend, one-row labels for one-line names, and the cached menu
  backdrop. Our wrappers ride on it: `picAvailable` answers for `PicDim`
  (cut, ignored) and `PicBadge` (git) through the picture they wrap, so a
  cut or badged tile is no longer re-dimmed or re-badged every frame;
  `labelSpec` keeps our `TileLook` (selection, drop target, cut) and
  returns main's row count. Quick Look's picture and its id range are
  unchanged.
- **Bold.** Folder labels use main's real CMeDit Fine Bold (it was already
  in `renderLabelCached`) and are now laid out in it too
  (`FineFont.labelWidthW`, the layout cache keyed by weight), so a bold
  name no longer overruns a width measured in Regular. `renderMiniPage`
  (main removed the `fineTextCmd` it used) draws the page with
  `renderScene` and blits the lines from hinted masks.
- **Full Graphics Mode.** It and the folder view never draw at once
  (`textOverlayActive` needs no `edDirView`, `dirOverlayActive` needs one),
  their kitty id ranges are disjoint, SGR-Pixels is never asked for in the
  folder view, and nothing of ours uses z = 2. So with a folder view in
  front the chrome is cells and menus are cell menus or our z = 1 pictures,
  as before. main's graphical explorer (`ChromeGfx.buildExplorerSpecs`)
  now fades cut names like the cell explorer. (It also gained a
  drop-target pill, which the follow-up below found unreachable.)
  PTY `full_graphics` checks the hand-over both ways.
- **`--gui`.** The window composites no terminal-graphics overlay, so a new
  `edGuiWindow` flag (set by `runGui`) turns `dirPixelsReady` off: the
  folder view is the cell folder view there (glyph icons, text labels, no
  thumbnail jobs, Quick Look describing instead of showing), which works
  and cannot leave blank tiles; file transfer stays off (no XTVERSION).
  `runGui` builds the driver with our file-op, transfer and git state and
  stops a move or copy and the git job on exit as `runTui` does. Not run
  in a real window here (no display); covered by unit tests on the render.
- **Config and Settings.** main's four keys (`text-render`, `text-font`,
  `prose-mode`, `prose-live-preview`) have no Settings rows, so no row moved
  and `nEditingSettings` stays 28. **View menu:** Full Graphics Mode (`&G`)
  stays in the folder view's View menu (a global toggle), Prose View (`&V`)
  is pruned there, so Re&verse Order keeps its letter. Hint bar and Esc
  order are untouched by main.
- **Version** stays 0.17.0 (main is at 0.16.0).

Checks after the merge: 9961 tests at -O1 and -O0, `windows-check`
clean, the release binary links; PTY results are in the merge commit's
message and the report.


## After the merge: review and real-kitty follow-up

- **Git retry.** The cold-cache retry of a timed-out status now runs only
  when git runs capped through `sh` (never on Windows or without `sh`,
  where a second uncapped run would double how long a runaway git may
  take) and only for the session's first status of that repository root
  (`gitStatusWith`, `GitDrv.gdRoots`/`firstGitStatus`, at most 256 roots
  remembered), so a repository whose warm status always outlasts 5 s pays
  one timeout per trigger. One request is therefore at most about 20 s of
  git the first time (four runs of 5 s) and 15 s after; at exit git costs
  at most `gitKillWaitUs` (0.6 s), and nothing when no git job is running
  (`folder-view.md`, "Git status badges").
- **Graphical explorer.** Its drop-target pill is unreachable (a file drag
  starts only on a folder-view tile, and while the folder view is in front
  the explorer is cells); the code stays, as one comparison when no drag is
  active that keeps the two explorers from diverging. Its cut fading is
  reachable (a cut survives switching to a text file). The docs no longer
  claim the pill.
- **`full_graphics`** now runs with a terminal that answers DECRQM 1016:
  the text view switches SGR-Pixels on, the folder view never does, and
  coming back to it sends `?1016l` and a DECRQM fence.
- **`cmedit --gui DIR`** starts on the (cell) folder view: `runGui`
  resolves `edDirPending` with `dirPendingResolved` before the first frame,
  as `runTui` does at its DA1 fence.
- **About** reads the version from `Help.versionNumber`, the same source as
  `--version` (it said 0.5.0); `RELEASING.md` names both places to bump.
- **Drop offer** says "Upload N items here?": a dropped path may be a
  folder, and what each names on kitty's side is not known before the
  session lists it.
- Transfer speed, the late Esc during uploads and the real-kitty results
  are in plan 0051 ("Speed and stopping an upload", "Verified against
  what").
