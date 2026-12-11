# 0051: File transfer over the terminal (kitty's OSC 5113)

**Status:** ✅ done (2026-12-11; implemented 2026-12-10 and reviewed with
plan 0050's release review). Verified in real kitty 0.51.1 windows, locally
and over ssh to a private sshd on 127.0.0.1 (see "Verified against what"),
as well as against our own emulation of the terminal side and (outside the
repository) kitty's own `kitty/file_transmission.py` from master and
0.30.0. The real run found two things the emulation could not: an upload's
Esc arrives only after the file's data, and uploads were slow; both are in
"Speed and stopping an upload". Renumbered from 0050 to 0051 when the
branch was merged with main, whose plan 0049 (Full Graphics Mode, `--gui`)
came first (plan 0050, "Merge with main's plan 0049"); old commit messages
keep the old numbers. Transfer never starts in the `--gui` window (no
XTVERSION reply there). **Kind:** capability.

## Goal

Copy files between the machine CMeDit runs on and the machine the terminal
runs on, through the tty alone, so it works over ssh with nothing else set
up: **Download to This Computer…** and **Upload Here…** in the folder view
and the explorer, and drop-to-upload (dropping files from the desktop on the
folder view). kitty's file transfer protocol (what `kitten transfer` uses,
<https://sw.kovidgoyal.net/kitty/file-transfer-protocol/>) is the only
widely deployed one, so that is what we speak.

Protocol terms are the client's: `ac=send` sends to the terminal's machine
(our Download), `ac=receive` receives from it (our Upload).

## Design

Two new modules, small hub and driver touch points (the folder view is being
changed in parallel elsewhere):

- `Cmedit.FileXfer` (pure, cold): the command record `Xfc`, `encodeXfc` /
  `decodeXfc` (fixed key order, unpadded base64 for `n`/`st`/`d`; bounded:
  payload `maxXfcPayload` 64 KiB, integers 19 digits within `Int`,
  identifiers 256 bytes filtered to the protocol's alphabet, text fields
  8 KiB of valid UTF-8; unknown keys ignored; anything malformed a `Left`),
  statuses, `safeEntryName` / `remoteBaseName` / `remoteDest` /
  `joinRemote`, `parsePathList` (shell-like quoting, `~`, `file://`) and
  `parsePastePaths` (drops), the streamed zlib writer (`zStart` / `zFeed` /
  `zFinish`: each 32 KiB piece a non-final DEFLATE block ended by a sync
  flush, or stored when that is smaller; Adler-32 trailer), and the hub's
  `XferUi`.
- `Cmedit.XferEngine` (cold): the sessions, run as a `JXfer` job through
  `Cmedit.Jobs`, talking to the world only through `XferIO` (send commands,
  receive events with a timeout and the cancel flag, post a status line), so
  `test/FileXferSpec.hs` runs them against a terminal played in Haskell.
- `Cmedit.Deflate` gained `adler32Update` and `deflateSyncPiece`;
  `Cmedit.Caps` gained `supportsFileTransfer`; `Cmedit.Types` gained
  `TrFileTransfer`.

**Gating.** Only an XTVERSION reply naming kitty 0.30.0 or later enables it.
The protocol arrived in 0.24, but until 0.30.0 (when the transfer kitten
shipped) kitty decoded with `standard_b64decode`, which rejects the unpadded
base64 the protocol specifies (and we send), and 0.29's deserialiser also ran
names through `safe_string`, mangling `~`, spaces and non-ASCII: every
transfer failed there (confirmed against 0.29.2's code by the review).
Without one there are no menu rows, no drop offer, and not one OSC 5113 byte
goes out (a silent terminal would print the base64). tmux answers XTVERSION
as itself, so under tmux transfers are simply not offered; passthrough is
out of scope.

**Input.** `parseStringSeq` recognises exactly `ESC ] 5113 ;` and hands the
rest to `parseXferReply`, which reads in bulk (the generic OSC path is
per-byte and quadratic), ends at BEL or ST, and turns an oversized (>64 KiB)
or stalled (3 s per wait) payload into a non-empty `KUnknown`, so the EOF
sentinel can never come out of it. While a session is live the reader's
source waits at least 250 ms (`Input.stretchWaits`, `xferEscWaitMs`) after
an ESC and for the `5113;` prefix: over ssh a stall right after a reply's
ESC used to read as the Esc key (cancelling) followed by kilobytes of base64
typed in; the Esc key is answered a quarter second later instead, only
then. The reader thread routes `TrFileTransfer`
straight into the live session's bounded queue (64 replies; back-pressure
blocks the reader, and a session's end unblocks it) and drops it when none
is live.

**Output.** The job never writes the tty. Commands are posted to the event
loop, which writes at most 64 KiB per pass between frames, so a transfer
never interleaves with a frame and typing stays responsive.

**Download.** Scan (top-level links followed, inner links sent as links,
specials and non-UTF-8 names skipped and counted, 10 000 entries, depth 64),
`send`, wait for permission, then (the status says so) choose names there
without overwriting:
the protocol has no "exists?", but kitty answers a `file` command that never
gets data with STARTED and the existing size (or -1), or EISDIR on a folder,
and creates nothing; so each top-level name is probed through the
`duplicateName` series (`notes-copy.md`, `notes-copy2.md`, …) in rounds.
Then folders, links (`path:target`), files: 4096-byte chunks, zlib above
4096 bytes, read a piece at a time, with at most 512 KiB of uncompressed
data unacknowledged (kitty's PROGRESS carries decompressed bytes written).
Each file is opened before its `file` command goes out, so an unreadable
one makes nothing there (it used to leave an empty file); once kitty
reports an error for a file nothing more of it is read or sent. The
protocol cannot drop one file of a session, so a read error part way ends
the file there (a valid zlib stream) and the message says a partial copy may
remain. `finish` at the end.

**Upload.** `receive` with the specs, permission, the listing (ids, parents,
types, sizes), then `planUpload`: top-level names avoid local names, the
rest goes by its parent chain with `safeEntryName` (one component: no
`..`, separators, controls or empty names); orphans, parents that are not
folders, symbolic links, repeats and names over 4096 bytes are skipped and
counted; a listing past 10 000 entries or 8 MiB of names ends the session.
Each file is written to a temporary beside its target, created exclusively
(`createPart`: `Term.rawCreateNew`, `O_EXCL`, mode 0666 less the umask,
never truncating, on the first free hidden name of `FileCopy.tempName`,
`.name.cmedit-part`, `.name.cmedit-part1`, …, the same working names as a
move or copy uses, so nothing planted under a predictable name is followed
or reused; removed on failure, cancel, exception or kill), then
renamed into place (a top-level name taken meanwhile, a dangling symlink
included, moves on to the next free one), mtime and owner-exec applied.
Uncompressed data is counted against the listed size: one byte more than
listed cancels the session at once (so a hostile terminal cannot fill the
disk), and a file that ends short fails (a 9 MiB upload with one data reply
lost used to report success 4096 bytes short). zlib is requested only up to
8 MiB (we have no streaming inflater: the body is buffered with a cap,
inflated with `inflateDyn`, checked against the listed size and the
Adler-32). kitty ends a receive session on any per-file error, so the
engine stops there and reports how many files arrived; `finish` is sent
only after success.

**Cancel.** Esc or Cancel Transfer sets the session's cancel flag; the
session sends `cancel` and waits up to 5 s for CANCELED (1 s before
permission, when kitty sends none). During an upload the Esc itself is late:
it reaches the editor only behind the data of the file arriving now (see
"Speed and stopping an upload"), so the hint reads `Esc StopAfterFile` and
the progress line "Esc stops after this file" (`xuUpload`,
`xferStopLabel`). Esc cancels only in the folder view (the
active document, its grid holding the keys: no marks, no search) or the
explorer, with no dialog, menu or completion up, which is exactly when the
hint bar shows `Esc StopTransfer`; once cancelling, Esc is Esc again. The
clause is in `dispatchKey` after the context-menu clause, so the hint is a
working button (it was dead while the clause sat in `update`), and Esc in a
text document is the document's (it used to cancel). A session-level error
also sends `cancel` (without waiting), so kitty does not hold the session for
its ten-minute expiry. Quitting with a session running asks first
(`DKXferQuit`, then the terminal panel's own question), sends the cancel
while the screen is live, and the exit waits at most 2 s for the
acknowledgement. Status and end messages carry the session's generation, so
the end of an old session folded in after a new one started cannot clear the
new one's busy state.

**Drop to upload.** A bracketed paste into the folder view that parses as
absolute paths only (several lines are first read as one raw path each,
which is how kitty pastes dropped files, so quotes in a name survive; else
quoted, escaped, `file://` percent-decoded; at most 100, 64 KiB) goes to
the driver, which checks them with
`doesPathExist`; only when none exists here is "Upload N items here?"
offered. A path that exists here is an ordinary paste and is left alone.

## Verified against what

kitty is not installed here. Three terminals have played kitty's side:

1. `test/FileXferSpec.hs`: a terminal written in Haskell.
2. `docs/plans/bench/pty_transfer.py`: a terminal written in Python (with
   `zlib`), driving the real binary over a pty. Since the review it follows
   kitty more strictly: permission is asked as the session starts and
   answered after a delay, a cancel before permission gets no reply, any
   other command for a pending download drops it, a refused session is gone,
   and a size of -1 is left out.
3. **kitty's own `kitty/file_transmission.py`** (terminal side), from kitty
   master, 0.30.0 and 0.29.2, behind thin stubs for its window and boss, in
   the reviewer's harness (`~/.cache/cmedit-work/p49/review2/realkitty/`,
   not in the repository). Results after the review fixes (2026-12-10):
   - master: download, upload, declined, cancel_download, cancel_upload,
     hint_quit all pass. Extras: uploads of a tree with spaces, non-ASCII,
     empty, 4096 and 4097-byte, 9 MiB and executable files all arrive
     byte-exact (symlink skipped, hard link copied, no temporaries); with one
     data reply dropped from a 9 MiB upload the status says "Nothing
     uploaded; big9m: it arrived incomplete (8.9 MB of 9.0 MB)" and nothing
     is left; an unreadable file makes nothing on kitty's side; a click on
     the StopTransfer hint sends one cancel.
   - 0.30.0: the same six scenarios pass.
   - 0.29.2, with XTVERSION `kitty(0.29.2)`: no transfer rows, no drop
     offer, not one OSC 5113 command reaches it (the gate). Before the fix
     every transfer failed there with "Incorrect padding".
   - The drop scenario cannot run against the real code: kitty resolves the
     dropped absolute paths on the real filesystem, where "the other
     computer" and this one are the same machine.

4. **Real kitty 0.51.1** (2026-12-11, the release binary from GitHub, a
   private config and its own remote-control socket, nothing else on the
   desktop touched), in two runs. The tester's run (logs in
   `~/.cache/cmedit-work/p49/kitty/logs`, not in the repository): locally,
   downloads with a name clash on kitty's side (`notes-copy.md`,
   `big2m-copy.bin`), a tree with an empty file, a symbolic link, a folder
   with a space and a non-ASCII name; the name probe creating nothing
   (STARTED for a free name, EISDIR for a folder); uploads of files and a
   tree; refusal (EPERM) twice; cancel of a download and of an upload; a
   drop pasted by kitty (two paths, one a folder) offered and uploaded, a
   path that exists here offered nothing. Over ssh (a private sshd on
   127.0.0.1, throwaway keys, `ssh -F none`): the same download tree,
   uploads, a dropped path, cancel of a download and of a 200 MB upload.
   Every file arrived byte-exact and no temporary was left. The follow-up
   run (`docs/plans/bench/xfer_rate.py` for the numbers, kitty driven
   through its socket only) measured speed and stopping, below.

   Where real kitty differed from the emulation (the emulation now does the
   same, and the editor already coped with each):
   - after a cancel mid-download kitty answered CANCELED, then a late
     PROGRESS for the file, then CANCELED again (the engine takes the first
     CANCELED; what follows has no live session and is dropped);
   - STARTED and OK carry `n=`, the absolute path on kitty's machine, and
     OK the size written (`sz=`);
   - STARTED leaves `sz` out for a file that does not exist there (the
     emulation already did; -1 is never sent);
   - a symbolic link's OK has `sz=` the length of its data (`sz=10` for
     `path:a.txt`);
   - a listing numbers entries from 0 in `st=`, gives the parent's number in
     `pr=`, carries the spec's id as `fid=`, leaves `ft=` out for a regular
     file, and gives a folder its own size (`sz=4096`); EISDIR's message
     names the folder.

**Still verified only against emulations:** what a real desktop drag
pastes (kitty's own paste of dropped files, raw paths one per line, was
tested; we also accept quoted or escaped paths and `file://` URIs); kitty
0.30.0 in a real window (its code ran in the reviewer's harness); the
ESC-stall fix is tested with a simulated 100-120 ms stall (`esc_stall`,
`FileXferSpec`), since loopback ssh never stalled that long.

## Speed and stopping an upload

**Stopping.** The protocol has no flow control in a receive session. kitty
(`file_transmission.py`, `pump_send_chunks`) writes a requested file's data
into its write buffer for the pty until the buffer refuses
(`child-monitor.c`: `write_buf_limit`, 100 MB), retrying every 50 ms, so
everything typed or clicked after the request is queued behind up to
100 MB of data. In the tester's run an Esc pressed early in a 200 MB upload
reached the editor right after the file's `end_data`: about 7 s late
locally and about 64 s over ssh. Measured again with kitty 0.51.1 (Esc sent
through kitty's socket 20 MB into a 200 MB upload): it arrived after the
last byte every time, 16.8 s after the key with the old editor and 2.0 s
with the new one locally; over ssh the file completed before the Esc was
read, before and after. Doing better than that is not possible within the
protocol: a receive-side `file` request has no offset or length (only
`fid`, `n`, `zip`, `tt`; checked against the spec and 0.51.1's code), and
rsync mode (`tt=rsync`) sends deltas against a signature of the whole file,
so a large file cannot be fetched as several requests that a cancel could
fall between. Once read, the stop is immediate (the editor's output is not
queued: the cancel goes out at once and kitty drops the session, a next
file already asked for included). So the UI says what will happen: `Esc
StopAfterFile` on the hint bar and "Esc stops after this file" in the
progress line while an upload runs; downloads keep `Esc StopTransfer`,
since there the editor is the one sending.

**Speed.** The tester measured uploads at 16-20 MB/s locally and about
2.4-3 MB/s over ssh, against about 35 MB/s for downloads over the same
link. Measured here (200 MB, kitty 0.51.1; and `xfer_rate.py`, 100 MB, a
terminal written in Python that writes as fast as the pty takes it, so the
editor is the limit):

| path | before | after |
|---|---|---|
| `xfer_rate.py`, direct pty | 31 MB/s (editor CPU 4.3 s) | 158 MB/s (editor CPU 1.1 s) |
| `xfer_rate.py`, ssh to 127.0.0.1 | 25 MB/s | 42 MB/s |
| kitty 0.51.1, local | 12.2 MB/s | 100-105 MB/s |
| kitty 0.51.1, ssh to 127.0.0.1 | 2.8 MB/s | 2.8-3.1 MB/s |

The editor's cost was the base64 decoding of each data reply: a
bit-at-a-time loop that decoded about 57 MB/s of payload on one core (a
micro-benchmark of `decodeXfc` on 5.5 KB replies). `b64Decode` now goes
four characters to three bytes through a 256-byte table (458 MB/s in the
same benchmark). The other suspects were measured and are not it: the
250 ms Esc stretch only lengthens a wait that the next byte ends at once;
the reply parser runs at 344 MB/s; reads are 4 KiB because the pty hands
out at most that much per read whatever is asked.

Over ssh the limit is kitty's, before and after: during the upload kitty's
process used 65-80% of a core with about 165 MB resident (its write buffer
full at 100 MB), against 6% for the editor and 6% for ssh. With ssh as its
child, kitty reads the file faster than ssh drains the pty, fills the
buffer to its limit, and from then on each append compacts the pending
data (`ensure_write_buf_space`'s `memmove`) under the lock the writing
thread needs. The same editor behind the same sshd reaches 42 MB/s when
the terminal keeps only a little queued (`xfer_rate.py --ssh`), so nothing
on the editor's side would raise it; it is worth reporting to kitty.
Downloads are not affected (the editor sends, with a 512 KiB window).

## Limits (documented, not planned)

- kitty writes downloads in place, so a cancelled download can leave a
  partial file on the terminal's machine.
- Upload skips symbolic links, copies hard links, applies file mtimes and
  the owner-exec bit but not folder mtimes.
- rsync (delta) mode, kitty's password bypass (`pw`) and tmux passthrough
  are not implemented.
- A download whose source cannot be read part way leaves a partial file
  there (the protocol has no per-file cancel); the status says so.
- Upload progress counts compressed bytes for compressed files.
- An upload stops only after the file arriving now (above); over ssh,
  kitty sends uploads at a few MB/s.

## Living with plan 0050 (moves, copies, navigation)

Plan 0051 was built beside plan 0050 sections 1 and 3 and merged after
them. A transfer and a move or copy are separate jobs and may run at once,
so the two share one set of rules (`folder-view.md`, "Esc and quit with
background work"):

- **Esc order.** In the folder view's grid: marks, the search (the path
  field and breadcrumb lists take their own Esc first), the move or copy,
  the transfer, a cut. In the explorer: the run, the transfer, leave the
  panel. `xferEscCancels` is false while a stoppable run exists and while
  the path field is open or a tile drag owns the mouse, so the dispatchKey
  clause and the hint bar still agree. The hint bar shows at most one stop
  button, the one the next Esc presses, first in the row.
- **Menus.** Download / Upload sit in their own group after Delete and
  before Copy Path (and before Open Terminal Here / Follow Terminal
  Folder). While a transfer runs the group is gone and Cancel Transfer is
  at the top of the menu with Cancel Move or Copy (`workCancelItems`);
  its `Esc` shortcut is shown only when Esc would reach it.
- **Quit.** `workQuitGate` asks once: the run's question (naming the
  transfer too when both run), or the transfer's alone. Confirming sends
  the transfer's cancel at once; the run is stopped by the exit. On the
  way out `signalFileOpStop` raises the run's flag before `xferShutdown`
  (at most 2 s) so both wind down together, then `stopFileOp` waits for
  the run (at most 10 s).
- **Paste.** The drop offer only sees a bracketed paste reaching the grid:
  the path field (Ctrl+L) and a focused search field take pastes as text,
  and Ctrl+V is never a `KPaste` (the grid's is the file clipboard's
  paste; in the two fields it pastes the text clipboard as text, plan 0050
  section 3's review fix).

## Tests

- `test/FileXferSpec.hs`: codec round trips (including the spec's example,
  padded and not, 19-digit mtimes), malformed input as `Left` and never an
  exception, base64, path sanitising, path lists and drops (multi-line raw
  paths with quotes), gating (0.30 and later; 0.29.2, 0.24, 0.23 refused),
  the zlib stream, the reply parser (ST and BEL, split reads, oversized, a
  following key intact, OSC 52 unaffected, a stall after the ESC with and
  without `stretchWaits`), the hub (menu rows only when supported, dialogs,
  the remembered folder, Esc order, a click on the StopTransfer hint through
  `hintPressAt`, Esc in a text document left alone, Esc again while
  cancelling, the quit question, the drop offer) and the engine against a
  fake kitty: a download tree with a name clash, a 2 MB text file and a
  link; refusal; upload with a clash and a missing path; cancel mid-upload
  and mid-download; a hostile listing (including a 5000-byte name) that
  writes nothing outside the folder; an upload that arrives short and one
  that sends more than listed; a dangling symlink as a taken name; an
  unreadable download source.
- `docs/plans/bench/pty_transfer.py`: download, upload, declined,
  cancel_download, cancel_upload, silent (graphics without XTVERSION, a
  non-kitty XTVERSION, kitty 0.23 and 0.29, no replies: no OSC 5113 byte at
  all), drop, hint_quit (the hint is a button; Ctrl+Q asks, cancels, exits
  within 3 s), esc_stall (replies arriving as a lone ESC, 120 ms, the rest),
  work_both (a transfer and a 4 GB copy at once: one Esc button, both
  cancel rows, Esc stops the copy then a hint click the transfer, Ctrl+Q
  asks once and exits promptly leaving nothing behind).
- `docs/plans/bench/xfer_rate.py`: upload throughput (and, with
  `--esc-at`, how late an Esc queued behind the data is read), directly on
  a pty or through ssh to a private sshd on 127.0.0.1 (`--ssh`; throwaway
  keys, `-F none`, nothing in `~/.ssh` used). Not a pass/fail check.
- `FileXferSpec` `workTests`: the same with a run and a transfer in the
  model (Esc order in the grid and the explorer, the path field first, a
  paste into the path field is no drop, the menu rows, one quit question).

## Before moving to `completed/`

Done in kitty 0.51.1, locally and over ssh (above). Not done: kitty 0.30.0
in a real window, and a drop dragged from a real desktop file manager.
