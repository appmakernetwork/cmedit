# 0052: Pictures and the kitty keyboard protocol in the terminal panel

**Status:** ✅ done (2026-12-11). Built on 2026-12-06 as a follow-on to plan
0046 (the integrated terminal panel), in the `cmedit-gfx` worktree on top of
0.15.0, where it was left uncommitted (it built and passed 8649 tests
there). Merged into main after plans 0047–0051 and reviewed; the review
fixes are below. **Kind:** capability.

## What it does

Programs running in the terminal panel get what a modern terminal gives
them, wherever the terminal outside can show it:

- **Pictures**: the kitty graphics protocol (direct transmission only,
  formats 24/32/PNG, `o=z`, placements, deletes with every selector,
  quiet levels) and sixel (`Cmedit.Sixel`, VT340 palette, HLS/RGB,
  raster attributes, DECSDM, ?8452). The emulator keeps pictures and
  placements in `Cmedit.VtImage`'s bounded store; the driver shows them on
  the real terminal (`App.termGfxOverlay`: kitty uploads and placements,
  or sixel repaints with damage) or as half-blocks when something covers
  the panel or the outer terminal has no pictures.
- **Host answers**: DA1 offers sixel (`?62;4;22c`) only when pictures
  can be shown; the kitty query, XTSMGRAPHICS, DECRQM 80/8452, CSI 14t/16t
  and pixel winsize follow the real terminal's cell size.
- **The kitty keyboard protocol** for the child (flag stack per screen,
  `CSI u` encoding in `VtKeys`), masked to what the editor itself
  receives (presses only).
- **SGR-Pixels mouse** (?1016), **OSC 22** pointer shapes, **OSC 12**
  cursor colour, XTVERSION.

Design and invariants: `docs/architecture/terminal.md` ("Pictures",
"Showing them", "The host", "Kitty keyboard protocol for the child").

## Merge with main (0.15.0 → 0.17.0)

- `Gfx.kittyPlaceCells`: main's (folder view) kept; the panel's cropped,
  layered placement became `kittyPlaceCellsCrop`.
- `Drv` gained `drvTermGfx` in both constructors (terminal and `--gui`);
  `drvTheme` now holds the cursor colour last sent, since the panel's
  program may set its own.
- The panel's overlay, damage and pixel-mouse wants joined main's folder
  view and text overlays in `renderTuiFrame`.
- **Kitty id clash**: the panel allocated ids from 2 100 000 000 up to
  4 000 000 000, across main's text overlay (2.1e9–2.4e9), folder menus
  (2.5e9–2.6e9), Quick Look (2.7e9–2.8e9) and folder tiles (3e9–4e9). Now
  `termGfxFirstId..termGfxLastId` = 2 800 000 000..3 000 000 000, and
  `VtGfxSpec` checks every overlay's range is disjoint and fits 32 bits.
- **`--gui`**: the native window reports kitty pixels for its own chrome
  but never composites a panel picture, so `EditorTerm.termHostGraphics`
  keeps the panel from offering pictures there (as the folder view's
  `dirPixelsReady` does).

## Review fixes

A Fable review of the merge found no blocker (no file reads, no raw bytes
to the real terminal, no crash in 60 000 fuzz steps, no interference with
the editor's own images). Fixed:

1. **A placement stopped scrolling once its top row left the region**
   and hung at the top of the screen. `imgScroll` now moves every
   placement with any row in the region (kitty's rule) and drops it when
   none is left.
2. **Every region scroll rebuilt the whole placement list**: 1024 tall
   placements and a flood of line feeds cost 19 s per MiB (2 frames a
   second in the editor). Region scrolls are now deferred and summed per
   region with the running total's lowest and highest values, which
   decide drops exactly, and applied when the store is next read or the
   feed ends. Measured at -O2, fed in 4 KiB chunks, 1024 placements:

   | 1 MiB of | before | after | no pictures |
   |---|---|---|---|
   | LF, alternate screen | 19.2 s | 0.10 s | 0.11 s |
   | `x\n`, alternate screen | — | 0.11 s | 0.24 s |
   | SU/SD alternating, alternate screen | — | 0.08 s | 0.04 s |
   | `x\n` in a primary-screen region | — | 0.08 s | — |
   | SU/SD alternating in a region | — | 0.08 s | — |

   (— : not measured before the fix.)

   Tests compare the deferred path with one scroll per feed over fixed and
   seeded random scripts, and pin the extremes (a picture that leaves and
   would come back is gone); planting the old one-step rule fails three.
3. `z` from the child reached the real terminal unclamped; clamped to
   int32 when parsed.
4. `a=d,d=i` without an id, `d=n` without a number and `d=r` from 0 took
   sixel and id-less pictures (id 0); id and number 0 now name nothing.
5. A drag owed to the child reported pixels beyond the grid; clamped as
   the cell is.
6. `pty_term_gfx.py` checks the new id range.

## Verification

`make test` and `make test-full` (10275 tests), `make windows-check`;
PTY: `pty_term_gfx` (kitty, sixel, silent host, hints, pixel mouse),
`pty_term`, `pty_term_couple`, `pty_hints`, `pty_textoverlay`,
`pty_gfx_transport`, `pty_folderview`, `pty_transfer`. Not run in a real
kitty or sixel terminal window.
