# 0049: Folder view flow

**Status:** in progress. Section 1 (moving files) is built. Later sections
add their own parts below. **Kind:** capability, on top of the graphical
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
