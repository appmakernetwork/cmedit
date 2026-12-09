# 0047 — Graphical folder view

**Status:** ✅ done (2026-12-09)

## Goal

A file-manager style view of a directory, presented in the text area as an
open document: a breadcrumb path along the top, a grid of tiles (icon or
thumbnail over the file name), click to open a file or enter a directory,
the explorer's right-click menu, and a search field that ranks files under
the folder with the Ctrl+P fuzzy matcher. Pixel terminals only (kitty
graphics or sixel); the explorer panel on the left stays exactly as it is.

## Shape

- `Cmedit.Icons` (leaf, cold): a bundled library of SVG icons (folder,
  parent folder, and one per file family the editor reads), the classifier
  `iconKindFor`, and `iconImage`, which rasterises an icon through
  `Svg.parseSvg` + `VecView.rasterVec` at a given pixel size. Also a
  one-cell glyph and colour per kind for the cell fallback.
- `Cmedit.Thumb` (leaf over the decoders): `thumbnailFile` reads the least it
  can and decodes at the smallest scale the format allows (JPEG DCT scaling
  1/8, Netpbm/BMP row/column skipping, SVG rasterised straight at thumbnail
  size), then box-reduces to fit. Hostile input bounded; `Left`, never an
  exception.
- `Cmedit.DirView` (pure, cold): the model — directory, entries, selection,
  scroll, tile geometry from the cell pixel size, hit-testing, the search
  (a `QuickOpen` rooted at the folder), breadcrumbs.
- Hub/EditorDoc: `edDirView`/`docDirView` ride the zipper like the other
  views. `edPath` stays `Nothing`; `isPristine` is false for a folder view,
  so opening a file never replaces it. Read-only rules as every view:
  `dirViewDisabledActions` pruned from menus and guarded in `runAction`;
  `computeCursor` is `Nothing`; scroll bar taught twice; hint bar buttons.
- Driver: `EffDirViewList` lists on the loop (like the explorer), thumbnails
  and icon rasters run as background jobs posting to a queue keyed by
  (path, size, mtime, pixel box) so stale results are dropped; a bounded
  LRU cache of thumbnails. The overlay is modelled on the PDF strip: on
  kitty each tile's picture is uploaded once under its own id and only
  re-placed as the grid scrolls; on sixel the visible tiles are re-sent when
  the frame key changes, with their cells damaged first.
- Opening: `cmedit DIR` and File ▸ Open Folder open the explorer as before
  and, on a pixel terminal with `folder-view` on (the default), the folder
  view as the first document. At startup the capability replies are not in
  yet, so the request waits in `edDirPending` and is honoured or dropped at
  the DA1 fence. The explorer's context menu gains Open in Folder View; the
  View menu gains Folder View.
- Entering a directory in the view selects (and expands the path to) it in
  the explorer when the explorer is open and the directory is under its root.

## Not in scope

PDF/DOCX first-page thumbnails, drag and drop, multi-select, sort options.

## Outcome

Built as shaped above; the notes are `docs/architecture/folder-view.md`.

- **Modules:** `DirView` (pure model and all geometry), `DirOverlay` (driver
  pictures), `Icons` (36 kinds, own SVGs, lettering as paths), `Thumb`
  (reduced decodes; `Image.decodeJPEGThumb` skips progressive AC scans that
  cannot reach a 1/8 picture, byte-identical to `decodeJPEGScaled` over a
  748-file corpus at four scales).
- **Thumbnail cost at a 128 px box** (best of 3, whole process, -N4):
  6000x4000 JPEG 113 ms / 19 MB peak (full decode + scale 190 ms / 111 MB);
  progressive 134 ms (456 ms); interlaced PNG 27 ms (271 ms); BMP 11 ms,
  PPM 16 ms (~110 ms). WebP, JXL and GIF have no reduced decode (about 1 s
  and up to 170 MB for a 6000x4000 WebP), so the driver decodes at most one
  of those at a time (`App.heavyThumb`).
- **JPEG, second pass:** an EXIF-embedded thumbnail is used when its aspect
  matches (letterbox bars cropped) and the box is at most 1.25x its size:
  6000x4000 camera file 109 -> 2 ms, reading only the first 64 KiB. Baseline
  files with restart markers decode at 1/8 in up to four restart-aligned
  bands in parallel (110 -> 40 ms at -N4, byte-identical); the 1/8 decode
  no longer stores AC coefficients it never reads (7-14%). A plain baseline
  file without restart markers stays ~100 ms (pure Huffman; speculative
  parallel Huffman decoding not attempted).
- **Tests:** `DirViewSpec`, `IconsSpec` (226), `ThumbSpec` (163, hostile
  input and non-regular files included); 8 843 passing at -O1, the same suite
  at -O0; `make windows-check` clean.
- **Live (`docs/plans/bench/pty_folderview.py`, 5 scenarios):** kitty (ids
  from 3000000000, one upload per icon kind and thumbnail, a placement per
  tile, a menu deletes placements and closing it re-places with no upload,
  into a folder and back, `/` search and opening a hit), sixel (one sixel
  per tile, a selection move re-sends two, no pixels outside the grid), a
  dumb terminal (no folder view), the context menu's Duplicate, and the explorer following the view (two levels expanded, the deepest selected).
- **Accepted limits:** a file rewritten at the same size keeps its
  thumbnail for the session; non-interlaced PNG thumbnails still decode the
  whole picture (96 MB for 6000x4000); not tried on a real kitty/WezTerm/
  foot window, only through the PTY harness.
