# CMeDit

*A play on **CMD** and "**C Me Edit**".*

A terminal text editor written **from first principles in Haskell**. It is
modeless — you type and the characters appear — and everything else is where you
would expect it: a drop-down menu bar across the top, a row of shortcut hints
along the bottom, real mouse support (click, drag-select, scroll, resize) and
the system clipboard behind Ctrl+C/X/V.

No TUI framework is used. Everything — raw-mode terminal control, the input
parser, the diff renderer, the menus and dialogs — is built directly on VT/ANSI
escape sequences and the POSIX `termios` API.

**Website:** <https://appmakernetwork.com/cmedit/> ·
**Release white paper:** [*CMeDit: A Text Editor That Exists*](https://appmakernetwork.com/cmedit/whitepaper.html)

```
  File   Edit   Find   View   Help
  1 The quick brown fox jumps over the lazy dog
    and then keeps running across the whole field
  2 short line two
  3 third line here

   ● demo.txt   [2/3]                  Ln 2, Col 1   INS  UTF-8  LF
 ^S Save  ^O Open  ^F Find  ^G Go To  ^Z Undo  ^X Cut  ^V Paste  ^Q Quit  F10 Menu
```

## Features

- **Drop-down menu bar** (File / Edit / Find / View / Help) with keyboard
  (F10, Alt+letter, arrows) and mouse navigation, accelerator hints, and
  separators.
- **Text selection** with Shift + any cursor key, Ctrl+A (select all), mouse
  drag, and double-click (word) / triple-click (line), shown with a highlight.
- **Real system clipboard**: Ctrl+C / Ctrl+X / Ctrl+V go through `xclip`,
  `wl-copy`/`wl-paste`, `xsel`, or `pbcopy`/`pbpaste`, with an OSC 52 escape
  fallback that works over SSH.
- **File-tree Open dialog**: Ctrl+O opens an interactive, lazily-loaded
  directory tree — expand/collapse folders, type-ahead jump, `..`/Backspace to
  go above the root, Enter to open, mouse and `.` to toggle hidden files.
- **Fuzzy quick open (Ctrl+P)**: a "Go to File" palette over the open folder
  (or the active file's directory). Type to fuzzy-filter — matches favour
  filenames, word boundaries and consecutive runs, and the matched letters are
  underlined — while a background walk streams the tree in (same pruning as
  the workspace search, so `node_modules` and friends never slow it down).
  With an empty query your recently-used files lead the list. Enter opens
  (restoring the remembered cursor position), Esc or a click off the box
  dismisses. Typing **`>`** turns it into a **command palette**
  (Ctrl+Shift+P opens it that way directly): fuzzy-search every menu command —
  context-pruned, with live labels like "View: Line Endings: LF" — and Enter
  runs it.
- **File explorer panel**: open a folder
  (`cmedit DIR`, **File ▸ Open Folder**, or **Ctrl+B**) to dock a persistent
  tree on the left. Click a file to open it, or navigate with the arrow keys
  and Enter; directories expand/collapse in place. Open files are highlighted,
  unsaved ones carry a `●`, and a `◆` flags a file that changed on disk since
  you opened it. The panel also **manages files**: `Ins` (or Ctrl+N) creates a
  file — end the name with `/` for a folder — in the selected directory (new
  files open ready to type), `F2` renames (open buffers follow the new path,
  even under a renamed folder), and `Del` deletes after a confirmation. **Drag the divider** to resize the panel, the **`«`** button
  (or dragging to the far left) collapses it to a single clickable strip, and
  the **`✕`** button closes the folder (after a confirmation). Ctrl+B toggles
  focus between the panel and the editor. Files show their size when large, and
  ones too big to edit are dimmed.
- **Folder view** (kitty or sixel terminals): `cmedit DIR` and **File ▸ Open
  Folder** also open the folder as the first document, a grid of icons and
  image thumbnails under a breadcrumb path. Click or Enter opens a file or
  goes into a folder (the explorer follows), Backspace goes up, `/` searches
  everything under the folder with the Ctrl+P matcher, `+`/`-` zoom, `.`
  shows hidden files, and a right click gives the explorer's file menu.
  **View ▸ Folder View** and the explorer's **Open in Folder View** open one
  on demand; `folder-view = false` turns it off.
- **File transfer over the terminal** (kitty 0.30+, its OSC 5113 protocol):
  **Download to This Computer…** and **Upload Here…** on the folder view's and
  the explorer's right-click menus copy files and folders between the machine
  CMeDit runs on and the one kitty runs on, even over ssh; dropping files from
  the desktop onto the folder view offers to upload them. Streamed in chunks
  with zlib, never overwriting (`-copy` names), Esc cancels. Not offered on
  other terminals.
- **Safe file opening**: binary files are detected and refused with a clear
  message instead of being decoded into junk (which used to hang on large
  blobs), files above a size cap are refused up front, and legitimately large
  text/image files load on a background thread with a **loading spinner** so the
  UI never freezes.
- **Multiple open files ("windows")**: pass several on the command line, open
  more with Ctrl+O, or start new buffers with Ctrl+N (each in its own window).
  Switch with the **Window** menu (Alt+W), Alt+1…9, or Alt+. / Alt+, . Alt+0
  returns to the previous document. Window ▸ Switch Documents (Ctrl+Tab
  where supported) filters open documents in recent-use order. Quitting
  with a few unsaved files prompts for each; with a large batch (more than 8) it
  asks once — **Save All**, **Discard All**, or **Cancel**.
- **Background Save All** writes the current versions of eligible text files
  and CSV tables while you continue editing. The status bar shows progress.
  Edits made during the write stay unsaved. Wait for the batch to finish
  before closing, renaming or saving again.
- **CSV table mode**: `.csv`/`.tsv` files open in a navigable spreadsheet grid
  (column letters, row numbers, cell editing, multi-line cells, insert/delete
  rows & columns, and undo — with the header row frozen while you scroll, since
  spreadsheets almost always have one; View ▸ Freeze Header Row or
  `freeze-header = off` in the config turns that off). Select a rectangle of cells
  (Shift+navigation or drag) to copy/cut/delete it; copy yields a mini-CSV, and
  paste fills, spreads, or overwrites a matching block. Saving — or toggling
  back to text with Alt+T or the View menu — writes proper RFC-4180 CSV with
  quoting, preserving the file's line ending. **Alt+S sorts by the current
  column** — numeric-aware, case-insensitive for text, empties last; press it
  again to flip descending. The frozen header row stays pinned, the cursor
  follows its row, and one undo restores the previous order. Alt+Up/Down
  inserts rows and Alt+Shift+Left/Right inserts columns. Alt+Left/Right
  navigates history.
- **Formatted view for RTF**: `.rtf` files open as the document rather than as
  `{\rtf1\ansi...`. Bold, italic, underline, strike-through and text colour map
  onto the terminal's own attributes; paragraphs wrap to the window with their
  real alignment, indents and hanging bullets; `\'hh` and `\uN` escapes, curly
  quotes and dashes decode properly, and font tables, style sheets, embedded
  pictures and every other `{\*\...}` destination are skipped rather than shown.
  **Alt+T** toggles to the raw markup, which edits and saves like any other text
  file (with the control words syntax-highlighted). You can **select text with
  the mouse** (double-click for a word, triple for a line, Shift+click to
  extend, or Shift+arrows) and **Ctrl+C** copies it, so quoting a paragraph out
  of a document you are reading is one gesture; **Ctrl+A** takes the whole
  thing and **Esc** clears. The formatted view is
  read-only by design: it is a projection of the buffer and is never written
  back, so the parts of a document it does not model cannot be lost on save.
- **Reader bookmarks** work in PDFs, formatted documents, e-books,
  pictures and paged logs. Press F2 to add or remove a mark, Shift+F2 for
  the next mark and Ctrl+F2 for the previous one. These commands are also
  in View. Alt+Left takes you back. A normal exit keeps the last 100
  reading positions and 256 bookmarks in `reading` beside the config file.
  An explicit search destination takes precedence over the saved position.
- **PDF reading view**: opening a `.pdf` (detected by magic bytes, so the
  extension does not matter) shows the *document* — the text, reflowed to the
  window, with headings and bold/italic runs picked out — rather than refusing
  it as binary. Columns are detected and read in order, paragraphs are put back
  together and re-wrapped to your terminal's width (hyphens introduced by the
  original line breaks are undone), tables and other positioned lines keep their
  columns, and `[` / `]` turn the page, with **Ctrl+G** jumping straight to a
  page number. It reads compressed streams and object streams, simple and CID
  fonts, `/ToUnicode` maps, the standard-14 fonts' built-in metrics and Type3
  fonts, all from scratch on GHC's boot libraries — no Poppler, no rasteriser.
  You can **select text with the mouse** (double-click for a word, triple for a
  line, or Shift+arrows) and **Ctrl+C** copies it — looking something up and
  pasting the answer elsewhere is most of what a PDF gets opened for. **Ctrl+F**
  searches the document you are reading, with F3 / Shift+F3 stepping through the
  hits and every match highlighted while the dialog is open; the hit becomes the
  selection, so finding something and copying it are one gesture.
  The view is read-only: there is no serialiser back to PDF and there could not
  be. Encrypted files say so rather than showing noise. **Alt+T** switches to
  the **page view**: the pages themselves, drawn by the from-scratch vector
  rasteriser in real pixels on kitty/sixel terminals (as a half-block
  thumbnail elsewhere), with PgDn/PgUp, zoom (+/-, Ctrl+wheel, drag), and the
  next page drawn in the background so turning to it is instant.
  `pdf-view = auto|page|reflow` (default: pages when the terminal shows pixels).
  **W** switches to **fit width**: every page as wide as the window in one
  continuous column, scrolled smoothly past visible page breaks (pages are
  drawn once in bands and, on kitty, only re-placed as you scroll; a few dozen
  bytes per band per step). **S** makes a drag **select text** instead of
  zooming: the characters inside the box are highlighted as you drag and
  Ctrl+C copies them as plain text in reading order (Ctrl+A takes the page).
  `pdf-fit = page|width`, `pdf-drag = zoom|select`. On a pixel terminal a drag
  box (here or over any picture) is a thin line over the picture, which stays
  sharp while you drag; the pointer is a crosshair where a drag zooms and an I-beam
  where it selects, and Ctrl+drag (or a middle drag) pans a zoomed picture or
  the fit-width column with a grab hand.
- **Paged view for huge files**: a file too large to load as an editable buffer
  (over 100 MB) used to be refused outright. It now opens in a read-only paged
  viewer whose memory does not depend on the file's size — a 281 MB, 4-million
  line log, or a 120 MB file that is one single line, both sit at around 30 MB
  resident. One streaming pass indexes a byte offset every thousand lines, and
  only a window of lines around the viewport is ever decoded, so scrolling,
  Ctrl+Home/End and **Go To Line** (jump straight to line 2 000 000 of a log)
  are all instant. Select lines by dragging or with Shift+Up/Down.
  Ctrl+C copies the current line or up to 128 selected lines from the
  decoded window. Syntax highlighting still applies per visible line. Turn it
  off with `paged-view = off` to get the old refusal back.
- **SVG pictures**: an `.svg` / `.svgz` opens as the picture it draws, in the
  image view (fit, wheel and drag zoom, half-block or ASCII cells, kitty/sixel
  pixels where the terminal has them), re-rasterised from its vector scene at
  every zoom so it stays sharp. The picture is a view of the text, which stays
  the document: **Alt+T** edits the source (highlighted) and back redraws it;
  Save, undo, Revert and crash recovery all work on the text. Text is drawn
  with the installed system fonts; large pictures render in the background.
  `svg-view = source` opens the markup instead. The rasteriser, the SVG
  front-end and the font readers are all from scratch (plan 0034).
- **Image view mode**: opening a `.bmp`, `.gif`, `.jpg`/`.jpeg`, `.png`,
  `.webp`, or `.ppm`/`.pgm`/`.pbm` (detected by magic bytes) shows a read-only,
  scaled rendering of the picture — useful for glancing at images over SSH where
  a real viewer isn't an option. Drawn in real pixels on kitty and sixel
  terminals, otherwise with Unicode half-block glyphs in 24-bit colour (two
  pixels per cell); press **`a`** to step through pixels, an ASCII ramp and
  half-blocks (just the last two without pixel graphics). **Drag a rectangle** to zoom into that region (still aspect-fit), or
  turn the **scroll wheel** to zoom in and out around the point under the
  pointer; a single click or **Esc** snaps back to the whole image. The
  image re-scales to fit on resize, and an undecodable file reports a clear error
  rather than opening as binary. Every decoder (BMP, GIF LZW, JPEG — both
  baseline and progressive — with hand-rolled Huffman+IDCT, PNG with a
  from-scratch `inflate`, WebP — both lossless VP8L and lossy VP8, boolean
  arithmetic decoder, loop filter and all — JPEG XL — lossless modular and
  lossy VarDCT, ANS entropy coding, the weighted predictor, every DCT size,
  the restoration filters, patches, splines, noise and layered frames — and
  Netpbm) is written from first principles using only GHC boot libraries.
- **Full Graphics Mode** keeps the menu, status and hint bars, explorer
  and scrollbars graphical when you switch between text, pictures, folders,
  PDF pages, formatted documents, tables and large-file previews. Enable it
  from **View ▸ Full Graphics Mode** on a Kitty graphics terminal with
  known cell dimensions. The native window enables it by default. Pictures
  keep their own zoom controls. The native folder view shows file icons,
  thumbnails and Quick Look previews. Both the native window and Kitty
  Full Graphics Mode draw graphical workspace search results, folder path
  suggestions, loading indicators and dialogs. Opening a dialog keeps the
  current view visible underneath.
- **Editing pictures**: on a terminal that shows pictures in pixels
  (kitty graphics or sixel), press **`e`** on a picture (or **Edit ▸ Edit
  Image**) for a toolbar of pen, highlighter marker, line, arrow, box, oval,
  text, numbered-badge, **Clone (`s`)** and **Heal (`h`, spot auto-heal or
  from a sampled source via `Alt+click`/`g`/right-click; acts on the picture
  as shown, merging touched drawings in one undo step)** tools, a colour
  palette plus any `#rrggbb` or right-click eyedropper (**Pick Colour Here**),
  sizes and a fill toggle — draw with the mouse (pixel-precise where the
  terminal reports pixels), right-click (or `Shift+F10`) for a context menu
  with Rotate 90°/180°, Flip Horizontal/Vertical and **Resize…** (Lanczos-3 /
  Mitchell with aspect lock), Ctrl+Z / Ctrl+Y across one unified undo/redo
  history, Esc when done. Image editing opens with the floating Workshop
  palette. Press **Tab** or click **Tab Tools** to switch between the palette
  and the text toolbar. Clicking **×** on the palette returns to the toolbar.
  Drag the palette by its title bar or press Esc during a drag to put it back.
  CMeDit remembers your choice and position for the session. Small windows
  use the text toolbar when the palette won’t fit. Crop has its own toolbar.

  The **Workshop palette** has two columns of icons. Click either colour to
  open its colour card. Drag in the colour field or along the hue strip.
  Release to keep the colour or press Esc during the drag to cancel.
  You can also click a swatch, the hex value or the eyedropper. The front
  swatch is the drawing colour. Click the card’s × to close just the picker.
  Press **W** or click the swap arrows to exchange the colours. On short
  screens the controls shrink to one row each. On narrow screens clicking a
  swatch opens the hex dialog directly.

  - **T** selects Text. Click the **T** button again for **Text properties**.
    Click **T** once more or the card’s **×** to fold it away, even while
    typing. Choose Sans, Serif, CMeDit Fine or CMeDit Mono, bold and italic,
    size, alignment, outline colour and width. **Kerning** uses the font’s
    letter pairs. **Spacing** adjusts all gaps in percent of the font size.
    The click anchors left, centred or right-aligned lines. Justify spreads
    words to the longest line’s width, leaving the final line aligned left.
    The insertion bar blinks while you type and stays out of the saved image.
    Use **Shift+Enter** for a new line and **Enter** to place the label.
    Use the **arrow keys** to move through the text and **Home** or **End**
    to reach either end of a line. With **T** active, **Ctrl+click** a label
    to edit it at the clicked position. **Enter** applies the change, **Esc**
    cancels it, and **Ctrl+Z** undoes a placed change in one step. Clearing
    the label and pressing **Enter** removes it. Only text still editable in
    the session can be reopened. To restyle a placed label without typing,
    select it with **V**, then click **T**.
  - **V** selects a drawing. Drag to move it, use the wheel or **[ ]** to
    resize, choose a colour to recolour it, **J** to duplicate, **Delete**
    to remove, or **Esc** to deselect. Click the stroke of an outlined shape.
  - **D** erases the topmost drawing you click. This works on drawings
    still editable in the session. Reopening a saved image loads flat pixels.
  - **B** blurs a rectangle and **I** pixelates it. Set the radius or block
    size with **[ ]**, then drag over the area. Filters merge drawings they
    touch into the image. **Ctrl+Z** restores the pixels and drawings together.
    Blur and pixelation are visual effects. Use an opaque cover for sensitive
    information and verify the exported file before sharing.

  **`x` crops**: drag a frame (or its edges and corners), turn it with `[` `]`
  (1°) and `{` `}` (0.1°) up to 45° to straighten a horizon — the frame
  shrinks to stay inside the picture — and Enter cuts it out, smoothly
  resampled when turned and pixel-exact when not; a crop is one undo step
  like a drawing. **Ctrl+C copies the picture** (with its edits) to the
  clipboard as a PNG on any terminal (`wl-copy` or `xclip`); **Ctrl+S**
  writes it back to a PNG or JPEG after asking first, and **Save As**
  writes a PNG or JPEG by the name's extension (other formats are edited
  and then saved as one of those). Both encoders are written from scratch
  too.
- **Archive listings**: opening a `.zip` — or anything built on it, a `.jar`,
  `.whl`, `.apk` (detected by magic bytes, not by name) —
  shows its contents as a read-only file tree with sizes, compression savings
  and timestamps, instead of refusing it as binary. Only the archive's table of
  contents is read, never its members, so this costs two short reads however
  large the file is, and encrypted archives list fine — names and sizes are not
  the part that is encrypted, and members that are get flagged. The listing is
  an ordinary read-only buffer, so Find, word wrap, Go To Line and copying all
  work on it as usual; the archive itself can never be written to.
- **Office and e-book reading views**: a `.docx`, `.xlsx`, `.odt`, `.ods` or
  `.epub` is a ZIP full of XML, so instead of stopping at the listing cmedit
  reads it.
  A **Word document** shows as a document — headings, bold/italic/underline,
  colour, alignment, indents, bullets and tables on tab stops, reflowed to your
  window. A **workbook** opens in the spreadsheet grid, with `[` / `]` turning
  the sheets and **Ctrl+G** jumping to one by number; gaps in a sheet are real
  and are shown, shared strings and inline strings are resolved, and formulas
  show the value Excel last calculated. Where a workbook was written by a
  *library* rather than by Excel — `openpyxl`, `xlsxwriter`, `pandas.to_excel`
  — there is no cached value to show, and those cells used to come up blank;
  cmedit now **evaluates the formula itself**: around fifty functions (`SUM`,
  `AVERAGE`, `IF`, `COUNT`/`COUNTIF`, `MIN`/`MAX`, `ROUND`, `SUMIF`,
  `VLOOKUP`, the text and maths families), the full operator set, ranges
  including whole columns, cross-sheet references and chains of formulas. A
  value the file already gives is **never** recomputed, so nothing cmedit works
  out can contradict the program that wrote the file; a formula it cannot parse
  or has no function for is left blank and counted, and the status bar reports
  both totals. Number formats are still not applied, so a date reads as its
  stored serial number, and the status bar says so. **OpenDocument** files —
  `.odt` and `.ods`, what LibreOffice writes — go through the same two views,
  with one difference in their favour: an `.ods` stores each cell's *displayed*
  text as well as its value, so dates and currencies read as
  `15/01/2024` and `$1,234.50` rather than as the numbers underneath them.
  (`.odp` and `.odg` are positioned shapes rather than documents, and fall back
  to the listing.) **Ctrl+Shift+S** exports
  the sheet you are looking at as a CSV file (and, in the document views, the
  document as plain text) — an export, not a Save As: it writes a copy and
  leaves the workbook itself open and untouched. An **e-book** shows its chapters in
  reading order, with `[` / `]` turning chapters and **Ctrl+G** going to one by
  number; the container, package document and spine are followed properly, so
  the chapters are the ones the book actually orders. The document views
  **select and copy** exactly as the RTF and PDF ones do — drag, double-click a
  word, triple-click a line, Shift+arrows, Ctrl+A, then Ctrl+C — and a
  workbook copies a rectangular block of cells the way a CSV file does.
  Everything the readers do
  not model is skipped rather than mis-rendered, all three are **read-only**
  (there is no serialiser back to any of these formats, and could not be), and
  **Alt+T** shows the archive listing underneath — with Alt+T again coming back
  (for a Word document, Alt+T switches to its pages instead, below, and
  View ▸ Archive Contents shows the listing).
  Any failure at any stage falls back to that listing with a note saying why, so
  a damaged file still opens. Only the members a format needs are ever
  decompressed, so a 1 GB `.docx` full of photographs costs the members its
  text lives in and no more.
- **Word page view**: a `.docx` can also be shown as its *pages*, typeset
  from the document by cmedit itself — styles, numbering, tables, headers and
  footers, pictures, shapes, charts and equations, in the document's fonts or
  the closest installed ones — and drawn with the same machinery as the PDF
  page view: true pixels on kitty and sixel terminals, a half-block thumbnail
  elsewhere, PgDn/PgUp, zoom, the continuous fit-width column (**W**) and box
  text selection (**S**, then Ctrl+C). Word files do not record their page
  breaks, so the pages are laid out in the background: page 1 shows as soon
  as it is ready, the status bar counts the rest as they arrive
  (`Page 3/37…`), and a jump past them lands when they get there. **Alt+T**
  switches between the pages and the reflowed text on the same paragraph.
  `docx-view = auto|page|reflow` chooses how a `.docx` opens: `auto`, the
  default, shows the pages when the terminal draws pixels and the text
  otherwise, and always the text for a right-to-left or complex-script
  document (Hebrew, Arabic, Thai, the Indic scripts, …), which the page view
  cannot lay out yet.
- **Six themes plus auto**: `theme = light-terminal` in the config (or
  View ▸ Theme to pick one live, with preview) swaps the syntax palette for one readable on
  light terminal backgrounds; dark-terminal and light-terminal keep your
  terminal's own background, while the other four are 24-bit themes that
  paint their own background on every cell, so they look the same whatever
  the terminal's colours: `cherry-blossom` is light pink (after GymMaster's),
  `flashbang` is a blinding pure white, `midnight` is a deep navy, and
  `graphite` is a neutral near-black with orchid keywords and gold function
  names.
- **Syntax highlighting** for SQL (PostgreSQL), Python, JavaScript/TypeScript
  (`.js/.mjs/.jsx/.ts/.tsx`), CSS/SCSS/LESS, HTML/XML, FreeMarker (`.ftl`),
  Jinja, shell, Markdown, JSON, YAML, TOML, INI/conf and CSV — including
  multi-line constructs (PG dollar-quoted bodies, Python docstrings, JS
  template literals, fenced code, HTML/Jinja comments).
- **Find / Replace / Go to Line** dialogs, with match-case and whole-word
  options, find-next (F3) / find-previous (Shift+F3), and replace-all. While
  the dialog is open every match in view is highlighted and a live count
  ("12 matches") updates as you type; F3 reports "Match 3 of 17" on the
  status bar. Up/Down in the fields recall **previous search/replace terms**
  (kept across sessions in `~/.config/cmedit/history`), and a seeded term is
  replaced by the first character you type — press an arrow first to edit it
  in place instead.
- **Workspace-wide Find in Files**: **F4**
  opens a search panel over the whole open folder; **F6** adds the
  replace field. Results are grouped by file with match counts and snippet lines
  you can select with the keyboard or **click** to jump straight to that spot in
  the file. Toggle match-case, whole-word and **regular-expression** search, and
  narrow the scope with include / exclude globs (e.g. `*.hs`, `!dist/**`).
  Replace across the workspace **stages** its changes: every affected file is
  opened as an unsaved tab (with regex `$1` group substitution), the explorer
  expands to reveal the changed files (marked `●`), and you review and persist
  them with Ctrl+S or **File ▸ Save All** — nothing is written to disk until you
  do (very large replaces fall back to writing straight to disk). The search runs
  on a background thread with a spinner and stays fast on trees of thousands of
  files
  — it prunes `.git`/`node_modules`/build dirs, skips binaries and huge files,
  and can be superseded instantly by the next search.
- **Search inside documents (Alt+D)**: the same panel can look inside **PDFs,
  Word and OpenDocument files, workbooks and e-books**, decoding each one
  through the very reader that would display it — so anything found is
  something you can then go and look at. Off by default, because decoding one
  document costs roughly what grepping a hundred source files costs (measured:
  0.22 s → 1.1 s once forty PDFs join a source tree).
  Hits are addressed by something intrinsic to the document rather than by a
  line number — these views reflow to your window, so a stored row would point
  somewhere else in a wider one: a PDF says `p.7`, an e-book `ch.3`, a Word or
  OpenDocument file a paragraph, a workbook the cell (`B4`). Enter opens the
  document at that unit and highlights the term there. A workbook is searched
  cell by cell, so a phrase spanning two columns is deliberately not a match.
  **Replace never touches a document**: none of these formats can be written
  back, so they are excluded from every replace path and the panel reports how
  many it left alone rather than skipping them silently.
- **Line operations**: duplicate the current line or selected lines (Ctrl+D,
  or Shift+Alt+↑/↓ to copy up/down), move them up/down with Alt+↑/↓ (held moves
  undo as one step), delete the line (Ctrl+Shift+K), and join lines (Alt+J,
  collapsing the seam whitespace to a single space) — all in the Edit menu.
- **Toggle comment (Ctrl+/)**: comments or uncomments the current line or
  selection using the file type's own syntax (`#`, `//`, `--`, …; HTML/CSS
  wrap the span in a block comment), aligned at the block's indentation with
  blank lines skipped.
- **Bracket matching**: the `()[]{}` pair at the cursor is highlighted, and
  Ctrl+] (Find ▸ Go to Bracket) jumps between the two — bounded scanning, so
  an unmatched bracket in a huge file never stalls a repaint.
- **Word completion (Ctrl+Space)**: completes the identifier at the cursor
  from the words of every open buffer, nearest occurrences first — no language
  servers, works offline. Type to narrow, Tab/Enter accepts, a single
  candidate inserts immediately, and the whole thing is one undo step.
- **External-linter integration**: cmedit auto-detects `ruff`, `flake8`,
  `eslint`, `stylelint`, `pyright` and `shellcheck` on your `PATH` (and
  `eslint`/`stylelint` in the workspace's `node_modules/.bin`, or run through
  `.pnp.cjs` in a Yarn Plug'n'Play workspace), then lints the
  active file automatically about half a second after you stop typing —
  buffer content goes to the tool over stdin, so unsaved changes are checked,
  with the workspace root as the working directory so project configs like
  `pyproject.toml` or `eslint.config.mjs` apply. Saving re-lints immediately.
  `pyright` is save-time-only and off by default (it's slow), and `flake8` is
  skipped when `ruff` is installed and enabled. Problems show as colored
  squiggly underlines (curly where supported), tinted line numbers, and an
  "nE mW" count on the status bar (click to jump); resting the cursor on one
  shows its message. **F8** (or Find ▸ Next Problem) cycles through them.
  Prose View also shows these underlines and line-number colours, including
  on wrapped code and in the native window.
  File ▸ Settings has a **Linting** section with a master switch and a row
  per linter showing install status and, if missing, the install command.
- **The terminal panel works with your documents**: with bash, zsh or fish
  each finished command gets a ✓/✗ mark (Ctrl+Shift+↑/↓ jump between
  commands); file names and URLs in the output open on Ctrl+Click; compiler
  errors from a failed command join the problem list (F8/Shift+F8 walk them
  across files); `cmedit file`, `$EDITOR` (`git commit` waits for the tab to
  close) and `cmd | cmedit -` open here instead of nesting an editor, over a
  private socket that can only open files and show text. Send Selection,
  Edit ▸ Filter Selection Through Command, Rerun on Save and Open Output as
  Document carry text both ways.
- **Navigation history (Alt+←/→)**: every long-distance jump — Go to Line,
  find, Go to Definition, a search result, a bracket jump, Ctrl+Home/End,
  opening or switching files — records where you were; Alt+Left walks back
  through those locations (across files) and Alt+Right forward again, like a
  browser. Also in the Find menu (Go Back / Go Forward).
- **Line endings and BOM are switchable**: View ▸ Line Endings flips LF ⇄ CRLF
  and View ▸ UTF-8 BOM toggles the byte-order mark (both written on the next
  save, and both keep the file marked modified until then). The **status bar
  is clickable** too: `Ln, Col` opens Go to Line, `INS/OVR` toggles overwrite,
  and the `UTF-8`/`LF` cells switch encoding/line endings directly.
- **A terminal panel that knows what runs in it**: **Ctrl+`** (or File ▸ Open
  Terminal Panel) opens your shell under the document (tabs, scrollback,
  mouse selection), and the Terminal menu joins the menu bar. While a command runs
  the panel's header shows its name, elapsed time, CPU, memory and a memory
  sparkline; a right-click on the header interrupts, terminates, kills, pauses
  or resumes it; and a long command that finishes while you are elsewhere is
  announced on the status bar (`terminal-notify-after`). **Terminal Activity**
  (`F9`) is a live report, an ordinary read-only document you can search and
  save: per terminal the running command with its process tree, every recent
  command with duration, exit status, peak and average memory and CPU time,
  the heaviest commands and per-program totals. On a command's line `Enter`
  jumps to its output, `r` reruns it, `c` copies it, `k` interrupts and `e`
  opens the history as a CSV table. Process figures are Linux only.
- **Crash recovery**: unsaved changes are journalled every couple of seconds to
  `~/.cache/cmedit/journal` (a directory created mode `0700`; a very large file
  a little less often, and always on a background thread), so an SSH drop, a
  closed terminal or an OOM kill does not take the last hour with it. The next
  time cmedit starts it lists what it found and offers to **Recover**,
  **Discard** or **Keep for later**; recovered files come back as unsaved
  buffers, so nothing is written over your file until you save it. A journal is
  deleted as soon as its document is saved or closed, and on a clean exit. The
  journal holds file *content* in your cache directory — and, so a restored
  session can offer your files back as you left them (below), a clean exit also
  writes a copy of every open document (up to 4 MB each) to
  `~/.cache/cmedit/snapshots`. One switch covers both: `journal = off` in the
  config (or the row turned off in File ▸ Settings) and cmedit caches no file
  content anywhere — no journals while you work, no snapshots when you quit.
  That is the setting to reach for if you edit secrets.
- **Session restore, per workspace folder**: `cmedit --restore` reopens the
  files you had open in *this* folder last time — in the same order, with the
  same cursor positions, the same workspace folder and the same file in front.
  Each folder gets its own session file under `~/.config/cmedit/sessions`, so
  alternating between two projects in two terminals no longer has the second
  one overwrite the first one's list; `--restore` takes the session for the
  directory you start in, or — if that folder has none — the most recently
  written session of any folder, with the status line naming the folder it
  came from (a folderless session has none to name).
  A run with no folder open keeps using `~/.config/cmedit/session`, and older
  session files still restore. Put `restore-session = true` in the config (or
  turn on "Restore session on start" in File ▸ Settings) to have a bare
  `cmedit` do it; naming files on the command line still just opens those, and
  files named alongside `--restore` open on top of the restored session.
  Session files hold paths, cursors and the times the files were last seen —
  never file content. The **File menu also lists your last few project-folder
  sessions**
  ("website (6 files)", up to four): choosing one restores it into the running
  editor, adding its folder and files to what you already have open — an
  already-open file is switched to, not duplicated — and closing nothing.
- **Files that moved while you were away**: if a restored file changed on disk
  since the session ended, a **"Files Changed Since This Session"** dialog
  lists them (◆) and offers **Latest on Disk** (the default; Esc means it too,
  and it is a no-op since the files are already open at that version) or
  **As You Left Them**, which brings back the contents from the session's clean
  exit as *unsaved*, modified buffers marked ◆ — nothing is written over the
  newer file until you save it yourself. One answer covers the whole list.
  Files over 4 MB, and sessions that ended in a crash (or ran with
  `journal = off`), have no saved copy: those are annotated in the list, stay
  at their newest version, and if none of the listed files has a copy the
  dialog just reports what changed with a single button. Files deleted since
  the session are skipped with a note ("Restored 4 of 5 files"). Restore
  composes with crash recovery: restore runs first and the journal is applied
  last, so unsaved changes from a crash come back *in* the restored files and
  always have the final word.
- **Undo / redo** with sensible coalescing of typing runs.
- **A settings page and config file**: File ▸ Settings (`Ctrl+,`) lists every
  option — tab width, indent style, auto-indent, theme, word wrap, line
  numbers, whitespace markers, the save-time cleanups, the CSV header
  freeze, the crash-recovery journal and session restore — as arrow-key value pickers grouped by topic, with a one-line hint
  for the highlighted row. In Full Graphics Mode, click an on/off switch
  to toggle it. Click a value or press **Alt+Down** to open its list.
  Use the arrow keys to browse, Enter to choose or Esc to close the list.
  Left and Right still cycle values directly. Changes apply **live**
  behind the dialog. Save writes them back to `~/.config/cmedit/config` surgically (your comments and
  unknown lines survive), and Cancel/Esc reverts everything. The same file can
  be edited by hand (`key = value` lines; command-line flags override it, and
  a bad line is reported on the status bar rather than ignored). The File menu lists recently-opened files, and re-opening one —
  same session or the next — puts the cursor back where you left it
  (`~/.config/cmedit/recent`).
- **Word wrap** (Alt+Z), **line numbers** (Alt+L) and **whitespace markers**
  (Alt+W), toggleable from the View menu.
- **Insert / overwrite** mode (Insert key), auto-indent, and tab/space
  indentation with Tab / Shift+Tab to indent and outdent selections.
- **Scrollbars**: a right-edge vertical track and proportional thumb
  whenever the text, CSV table or search results overflow, and a bottom-edge
  horizontal one for text/CSV that overflows sideways — click anywhere on
  either to jump, or drag the thumb. Both can be hidden from Settings
  (File ▸ Settings…).
- **Resizing**: handles SIGWINCH and adapts to any terminal size; horizontal
  scrolling for long lines when word wrap is off — including with the mouse
  (Shift+wheel, or a horizontal wheel/touchpad): it pans long lines, steps
  across CSV columns, and slides the workspace-search result snippets.
- **Unicode**: UTF-8 throughout, with a compact `wcwidth` so wide (CJK/emoji)
  and zero-width (combining) characters line up; tab stops are honoured.
- **Performant**: a persistent `Seq Text` buffer (so undo snapshots share
  structure), and a double-buffered diff renderer that only repaints rows that
  changed and flushes each frame in a single write. Opens multi-megabyte files
  instantly.

- **Terminal-native, with graceful fallback everywhere**: at startup cmedit
  probes the terminal — device attributes, `XTVERSION`, the background colour
  (OSC 11), cell pixel geometry, a behavioural `REP` probe, and a kitty
  graphics query — and upgrades itself feature by feature. On terminals that
  answer: frames are committed atomically via **synchronized output** (no
  tearing, mode 2026), vertical scrolling uses **hardware scroll regions**
  (a one-line scroll costs a few bytes instead of a band repaint — including
  over SSH), repeated cells compress with **REP**, the image view renders at
  **true pixel resolution** via the **kitty graphics protocol or sixel**
  (aspect-corrected using the terminal's real cell size), the bracket-match
  highlight becomes a **curly underline**, `theme = auto` follows the
  terminal's **light/dark background** (re-checked on focus, so a system
  theme switch follows you), the mouse **pointer shape** tracks what it's
  over, the cursor colour matches the theme, the window **title is
  pushed/popped** instead of clobbered, and finishing a long search or load
  while the terminal is unfocused posts a **desktop notification** (OSC 9).
  URLs in your text and the file names in the explorer, search results and
  status bar are **real hyperlinks** (OSC 8) — hover underlines them and
  Ctrl+Click opens the target — in any terminal that supports links, and
  invisible everywhere else.
  A terminal that answers none of the probes simply gets the portable
  escape stream cmedit always emitted — every upgrade is opt-in by evidence.

## Building

Everything depends only on libraries that ship with GHC, so no network or
package index is required.

```sh
make          # builds the optimized ./cmedit binary (ghc --make)
make check     # typechecks the editor and tests only, in seconds
make test      # builds (at -O1) and runs the test suite
make test-full # the same suite at -O0, before releases
make run      # build and launch
make release  # release assets: static tarball, .deb and .rpm (packaging/RELEASING.md)
```

### Windows

CMeDit has a native Windows port: the same codebase with a Windows
implementation of the platform layer (`platform/windows/Cmedit/Term.hs`,
hand-rolled kernel32 FFI — no extra packages). On Windows, with GHC (via
[ghcup](https://www.haskell.org/ghcup/)) and `make` (via MSYS2):

```sh
make windows        # builds cmedit.exe
```

It needs a console that speaks VT — Windows 10 1809 or later; **Windows
Terminal is recommended** (and is the Windows 11 default). Legacy conhost
gets the portable fallback path like any other minimal terminal. On any
other OS, `make windows-check` typechecks the whole program against the
Windows platform layer without linking, which is how the port is kept
honest from Linux. (WSL and `ssh` from Windows Terminal run the POSIX
build unchanged, and are still great ways to use CMeDit from Windows.)

`cabal build` / `cabal run cmedit` also work in environments whose Hackage index
cache has been built. On a fully offline machine prefer `make`, which drives
`ghc --make` directly and needs no index.

Requirements: GHC 9.0+ and a clipboard helper (`xclip`, `wl-copy`, `xsel` or
`pbcopy`) for full clipboard integration (OSC 52 is used otherwise).

## Usage

```
cmedit [OPTIONS] [FILE|DIR...]

  A DIR argument opens as a workspace folder in the explorer panel;
  `cmedit .` opens the current directory that way.

  -h, --help              Show help and exit.
  -v, --version           Show version and exit.
  -t, --tab-width N       Tab width in columns (default 4).
      --tabs / --spaces   Indent with tabs / spaces (default tabs).
      --line-numbers / --no-line-numbers   (default: hidden)
      --no-auto-indent
      --readonly
      --restore           Restore this folder's session (or the newest one).
```

Run `cmedit --help` for the full key map and the list of config-file keys
(defaults are read from `~/.config/cmedit/config`; flags override them).

## Key bindings

| Action | Keys |
| --- | --- |
| New / Open / Save / Save As / Save All | Ctrl+N / Ctrl+O / Ctrl+S / Ctrl+Shift+S / File ▸ Save All |
| Go to file (fuzzy) | Ctrl+P |
| Command palette | Ctrl+Shift+P, or `>` in Ctrl+P |
| Open folder / Toggle explorer | File ▸ Open Folder / Ctrl+B |
| Close file / Quit | Ctrl+W / Ctrl+Q |
| Undo / Redo | Ctrl+Z / Ctrl+Y |
| Cut / Copy / Paste | Ctrl+X / Ctrl+C / Ctrl+V |
| Duplicate line / copy up/down | Ctrl+D / Shift+Alt+↑/↓ |
| Move line up / down | Alt+↑ / Alt+↓ |
| Delete line / Join lines | Ctrl+Shift+K / Alt+J |
| Toggle comment | Ctrl+/ |
| Word completion | Ctrl+Space |
| Select all | Ctrl+A |
| Find / Find next / prev / Replace | Ctrl+F / F3 / Shift+F3 / Ctrl+R |
| Find in Files / Replace in Files | F4 / F6 |
| Search inside documents (in the search panel) | Alt+D |
| Search toggles (in the panel) | Alt+C case, Alt+W word, Alt+X regex, Alt+R replace-all |
| Go to line (page in a PDF, chapter in an e-book, sheet in a workbook) / Go to bracket | Ctrl+G / Ctrl+] |
| Go back / forward (history) | Alt+← / Alt+→ |
| Resume workspace results | F7, then F11 / Shift+F11 for next / previous visible matching line |
| Switch by name / last document | Ctrl+Tab (where supported) or Window ▸ Switch Documents / Alt+0 |
| Switch open files | Alt+. / Alt+, , Alt+1…9, or the Window menu (Alt+W) |
| Word wrap / Line numbers | Alt+Z / Alt+L |
| Table view (CSV) / formatted view (RTF) / page view (PDF, DOCX) / archive contents (XLSX, EPUB) | Alt+T |
| Previous / next page (PDF, DOCX page view), chapter (EPUB), sheet (XLSX) | `[` / `]` |
| Add or remove bookmark / next / previous | F2 / Shift+F2 / Ctrl+F2, or View |
| Zoom in / out, reset, fit width on pictures and rendered pages | + / - / 0 / W |
| Select / copy in a reading view (PDF, RTF, DOCX, EPUB) | drag, double/triple-click, Shift+arrows / Ctrl+C |
| Export a sheet as CSV / a reading view as text | Ctrl+Shift+S |
| Sort CSV column (table view) | Alt+S |
| Find in the table view (searches cells, moves the cell cursor) | Ctrl+F / F3 / Shift+F3 |
| Menu | F10, or Alt+letter, or click |
| Move by word / to document ends | Ctrl+Left/Right / Ctrl+Home/End |
| Extend selection | hold Shift with any movement key |

## Converting from the command line

Every reading view turns an awkward format into text a terminal can show, so
the same work makes cmedit a converter — and a converter is what you want when
the terminal is not there:

```sh
cmedit report.docx > report.txt      # .pdf .odt .epub .rtf too
cmedit book.xlsx   > book.csv        # .ods too; --sheet N picks another sheet
cmedit paper.pdf | grep -i abstract
```

No flag is needed: the editor draws on stdout, so a redirected stdout cannot
mean "open the editor" and can only mean "give me the text". The converted
content goes to **stdout** and one line describing it to **stderr** — which is
the only arrangement that survives a redirect:

```
report.docx: DOCX, 96 paragraphs → 8032 characters
book.xlsx: workbook, sheet 1 “Sales” → 42 rows, 5 columns as CSV  (of 3; --sheet N for the others)
```

`--convert` forces it when stdout *is* a terminal. An image (no text) or a file
too large to load (already plain text) says so and exits non-zero.

## Architecture

The editor core is **pure**: `update :: Key -> Editor -> (Editor, [Effect])`.
Anything touching the outside world (clipboard, files, quitting) is returned as
an `Effect` for the thin IO driver to perform. Rendering is pure too —
`renderEditor :: Editor -> Screen` builds a grid of styled cells, and
`renderFrame` diffs it against the previously displayed frame. This keeps the
logic unit-testable without a terminal.

Design notes for each subsystem (the invariants and traps behind the code)
are in [`docs/architecture/`](docs/architecture/README.md).

| Module | Responsibility |
| --- | --- |
| `Cmedit.Types` | Shared types: keys, mouse, colours, styles, cells |
| `Cmedit.Link` | OSC 8 hyperlink targets: URL recognition in text, `file://` URIs, link ids |
| `Cmedit.ConfigFile` | The `~/.config/cmedit` config file + persisted recent-files list |
| `Cmedit.Lint` | External-linter catalogue (ruff/flake8/eslint/stylelint/pyright/shellcheck): invocation + output parsing into diagnostics |
| `Cmedit.Term` | The platform layer (`platform/{posix,windows}`, one module two implementations): raw mode, window size, resize/terminate wiring, walker stat, safe (non-blocking for the runtime) file calls for moves, copies and deletes (`RawFile`, `removeFileSafe`, `renamePathSafe`), ptys and the private control-socket directory (POSIX; stubs on Windows) |
| `Cmedit.Ansi` | ANSI/VT escape-sequence builders (incl. queries, sync output, scroll regions) |
| `Cmedit.Caps` | Terminal capability model: probe-reply folding, fingerprints, colour parsing |
| `Cmedit.Gfx` | Kitty-graphics and sixel encoders (base64, quantiser, RLE) for the pixel image view |
| `Cmedit.Input` | Bytes → key events (escape sequences, mouse, paste) |
| `Cmedit.Width` | `wcwidth`, column↔cell mapping, word wrapping |
| `Cmedit.Clipboard` | System clipboard via helpers + OSC 52, base64 |
| `Cmedit.TextBuffer` | `Seq Text` buffer, edits, movement, file I/O |
| `Cmedit.EditorState` | The editor model: state records, effects, layout, small queries |
| `Cmedit.EditorEdit` | Core editing: movement, undo, primitives, line ops, file properties |
| `Cmedit.EditorDoc` | Document lifecycle, zipper, view modes, recents and navigation history |
| `Cmedit.Commands` / `Cmedit.EditorCapabilities` | Shared command bindings and view restrictions |
| `Cmedit.EditorPicker` | Quick Open and folder search ownership, focus and geometry |
| `Cmedit.EditorReader` / `Cmedit.Reading` / `Cmedit.ReadingFile` | Reader actions, bounded bookmarks and position storage |
| `Cmedit.EditorSave` / `Cmedit.WorkspaceJobs` | Save revisions, batch completion, file walks and worker IO |
| `Cmedit.EditorFind` | Find/replace engine, live match feedback, workspace search model |
| `Cmedit.Editor` | The dispatch hub: `update`, key/mouse handlers, menus (re-exports the rest) |
| `Cmedit.Menu` / `Cmedit.Dialog` | Menu and dialog data + pure helpers |
| `Cmedit.TermPanel` | The terminal panel's pure model: terminals as tabs, height, focus, maximise, scroll offsets and selections (global UI state like the explorer) |
| `Cmedit.EditorTerm` | The terminal panel in the hub: toggling, focus and keys, mouse and selection, the header and its signal menu, Terminal Activity, the driver's callbacks |
| `Cmedit.TermDrv` | The panel's driver half: live ptys, a reader and a non-blocking writer thread per pty, the process sampler worker, the control-socket server, host splits |
| `Cmedit.TermTypes` | Leaf types shared by the emulator, the sampler, the statistics and the hub |
| `Cmedit.Vt` / `Cmedit.VtScreen` | The terminal emulator: a chunk-safe byte parser and the screen model (grid, modes, alternate screen, scroll regions, scrollback), following xterm |
| `Cmedit.VtKeys` | Keys, mouse, bracketed paste and focus reports encoded for the child as its modes ask |
| `Cmedit.VtImage` | Pictures in the terminal emulator: the store, kitty graphics commands and payloads, and the geometry that turns a placement into half-block cells and pixel pieces |
| `Cmedit.Sixel` | Sixel decoder (VT340 palette, HLS/RGB registers, raster attributes), bounded and total |
| `Cmedit.ProcStat` | Linux `/proc` process-tree sampling (memory, CPU, I/O, threads), bounded per process |
| `Cmedit.TermStats` / `Cmedit.TermReport` | What ran in each terminal (command boundaries from shell marks, memory and CPU from samples) and the live Terminal Activity document built from it |
| `Cmedit.EditorCouple` | The terminal panel's coupling in the hub: finished commands, control-socket requests, errors → problems, Send/Filter, Rerun on Save, output as a document |
| `Cmedit.TermCouple` | Pure coupling model: command blocks from shell marks, link and error recognition in output, `cmedit` client arguments |
| `Cmedit.ShellInteg` | Shell-integration snippets for bash/zsh/fish and how to start each shell with them |
| `Cmedit.CtlProto` / `Cmedit.CtlClient` | The control socket's wire format (open a path or show text, nothing else) and the client a `cmedit` inside the panel runs |
| `Cmedit.Browser` | Lazy file-tree model for the Open dialog |
| `Cmedit.Search` | Workspace find/replace model: matching, globs, result tree |
| `Cmedit.DocText` | Reading-view documents flattened to searchable text, each line addressed by page/chapter/paragraph/cell |
| `Cmedit.Definition` | Go-to-definition: per-language definition shapes + picker dialog model |
| `Cmedit.QuickOpen` | Ctrl+P go-to-file picker: fuzzy matcher + ranked-list model |
| `Cmedit.DirView` | The folder view's pure model: listing, selection, tile grid geometry, breadcrumbs, header hit-testing, search over the Ctrl+P matcher |
| `Cmedit.DirNav` | The folder view's typed path, pure: the path field, `~` and relative paths, Tab completion (common prefix, candidate list), what Enter found |
| `Cmedit.InlineEdit` | Naming in place in the folder view, pure: the one-line field (selection, words, paste cleaning), stem selection, name rules per platform, suggested new names, what a commit asks the driver for |
| `Cmedit.GitStatus` | The folder view's git badges: `git status --porcelain=v1 -z` parsing, mapping records onto a folder's tiles (own state, aggregate inside folders, whole untracked/ignored folders), and the bounded, time-limited run |
| `Cmedit.DirOverlay` | The folder view's pictures (driver state): kitty uploads and per-tile placements, sixel tiles with damage, thumbnail wants and LRU cache |
| `Cmedit.FileOps` | Moving and copying files, pure: the file clipboard, paste/drop rules (never into itself), clash plans and answers, free `-copy` names, progress and report text, the drag state machine |
| `Cmedit.FileCopy` | Moving and copying files, IO: rename with a copy-then-delete fallback across filesystems, part-name copies renamed into place, links copied as links, Replace set aside until it succeeds, cooperative cancel |
| `Cmedit.FileXfer` | kitty's file transfer protocol (OSC 5113), pure: bounded command codec, unpadded base64, terminal-side path sanitising, dropped-path and path-list parsing, streamed zlib bodies, the hub's transfer state |
| `Cmedit.XferEngine` | File transfer sessions as a background job: Download to This Computer (scan, name probing, windowed chunked streaming) and Upload Here (listing, safe placement, temporary then rename), cancel, progress |
| `Cmedit.Icons` | Bundled SVG icon library (folder, parent, one per file family), name → kind classifier, rasterised icons, cell-glyph fallbacks |
| `Cmedit.Thumb` | Fast thumbnails: JPEG at 1/8 DCT scale (progressive AC scans skipped), first interlace pass of PNG, row/column-sampled BMP/PNM, SVG straight at size |
| `Cmedit.QuickLook` | The folder view's Quick Look, pure: kind dispatch, the request and its result, panel geometry, header and footer text, text preview decoding and wrapping |
| `Cmedit.Preview` | Quick Look loaders and document thumbnails, IO: PDF and DOCX first pages, EPUB covers, ODF/OOXML package thumbnails, text mini pages, folder summaries, all bounded and failing soft |
| `Cmedit.Regex` | From-scratch linear-time regex engine — Thompson NFA / Pike VM (for regex search) |
| `Cmedit.Syntax` | Per-language lexers (one token per character) |
| `Cmedit.Csv` | CSV parse/serialise + spreadsheet table model |
| `Cmedit.Inflate` | Hand-rolled DEFLATE (RFC 1951), shared by PNG and PDF's compressed streams |
| `Cmedit.Deflate` | Hand-rolled RFC 1950 zlib + DEFLATE compressor (constant Huffman code, sent as a dynamic block) for kitty `o=z` graphics transport, and sync-flushed pieces for streamed file transfer |
| `Cmedit.Image` | From-scratch BMP/PNM/GIF/PNG/JPEG (baseline+progressive)/WebP (VP8L+VP8) decoders + image→cell scaler |
| `Cmedit.ImageEncode` | From-scratch PNG and baseline JPEG encoders (RGBA in, file bytes out) for saving and copying pictures |
| `Cmedit.ImageEdit` | The image view's edit mode: annotation model, crop sessions and snapshots, one undo/redo history, tools, toolbar and crop bar layout, drawing through the rasteriser, flattening for save/copy |
| `Cmedit.ImageCrop` | Crop frames in source pixels: turned-frame fit (shrink about the centre), move/resize/new-frame geometry, handle hit-testing, and the resampler (exact row copy at 0°, premultiplied bilinear when turned, parallel bands) |
| `Cmedit.ImageRetouch` | Clone stamp, healing brush (Poisson/multigrid blend) and spot healing (automatic source search), conservative read/write bounds, live clone preview, and bounded `Patch` extraction/application |
| `Cmedit.ImageTransform` | Bit-exact whole-picture turns/flips (`Turn`, `inverseTurn`) and separable premultiplied-alpha resize (Lanczos-3 down, Mitchell up) with aspect-ratio helpers |
| `Cmedit.Jxl` | From-scratch JPEG XL decoder: container, headers, frames, VarDCT reconstruction, features, blending, XYB→sRGB |
| `Cmedit.JxlBits` / `JxlEntropy` | JPEG XL bit reader; ANS/prefix codes, LZ77, hybrid integers, clustered contexts |
| `Cmedit.JxlModular` / `JxlVarDct` | JPEG XL modular mode (MA trees, weighted predictor, RCT/palette/squeeze); DCT family, dequantisation, gaborish, EPF, HF coefficients |
| `Cmedit.JxlPar` | The decoder's one parallel primitive: ordered, deterministic, cancellation-safe worker jobs (`parOrdered`) |
| `Cmedit.Geom` / `Cmedit.Scene` | Plane geometry and the vector display list shared by the rasteriser and its front-ends |
| `Cmedit.Raster` (+ `RasterCore`, `RasterGeom`, `RasterFilter`, `RasterPrescale`) | From-scratch anti-aliased vector rasteriser: scene → RGBA at any size and crop (`RasterPrescale`: the streaming image reduction, with a heap-check safe point per source row so a collection or a kill never waits for a whole picture) |
| `Cmedit.Svg` (+ `SvgTree`, `SvgCss`, `SvgPath`) | SVG → scene: the element tree, CSS cascade, paths, paint servers, text layout; plus the font/image pre-pass |
| `Cmedit.Font` (+ `FontTT`, `FontCFF`, `FontT1`, `FontCore`) | TrueType/OpenType/CFF/Type 1 font programs → glyph outlines |
| `Cmedit.FontHint` | TrueType bytecode interpreter (FreeType v40 grey semantics, y only): hinted outlines at a pixel size |
| `Cmedit.FineFont` (+ `FontFineData`, `FontFineStylesData`) | CMeDit Fine, the editor's own reading face embedded in the binary (Regular, and Bold, Italic, Bold Italic unpacked on first use) with a bounded glyph-mask cache; the folder view's label and context-menu pictures |
| `Cmedit.GlyphCache` | Bounded single-size glyph coverage masks and RGBA blitters shared by `FineFont`, `TextStrip` and `ProseStrip` (plan 0049) |
| `Cmedit.FontMonoData` (+ `FontMonoStylesData`) | CMeDit Mono embedded (Regular, and Bold, Italic, Bold Italic unpacked on first use): the default face of Full Graphics Mode |
| `Cmedit.TextStrip` | Full Graphics Mode (plan 0049): a text row → a content-addressed RGBA strip (hinted glyphs, undercurls, the pixel cursor, fallback faces) |
| `Cmedit.ProseStrip` | Prose View (plan 0049): proportional, mixed-size Markdown lines → strips, with word wrap and hit-testing |
| `Cmedit.ChromeGfx` | Full Graphics Mode's chrome as pictures in Fine: menu bar, status and hint bars, explorer, scroll bars, and the z = 2 popups |
| `Cmedit.TextOverlay` | Full Graphics Mode's kitty driver state: strip, chrome and popup uploads and placements, smooth scrolling and zoom |
| `Cmedit.GuiSurface` (+ `GuiPlatform`, `cbits/cmedit_gui.c`) | The `--gui` window: an incremental RGBA backbuffer composited from strips, chrome and the cell grid, presented over raw Wayland or X11 |
| `Cmedit.FontSys` | Which installed font file substitutes for a requested family (pure ranking) |
| `Cmedit.FontProvider` | Driver-side system-font discovery and a bounded on-demand font cache; the SVG `Face` adapter (and the PDF page view's font source) |
| `Cmedit.VecView` | The vector-picture view model: virtual pixel grid, crop → device matrix, exact-size rasters, render keys |
| `Cmedit.Pdf` | From-scratch PDF reader: object scan, filters, content-stream interpreter, fonts, and page→document reconstruction |
| `Cmedit.Pager` | Read-only paged view of files too large to load: sparse line index + windowed reads |
| `Cmedit.Rtf` | RTF parser + document layout for the read-only formatted view of `.rtf` files |
| `Cmedit.Zip` | ZIP central-directory reader, single-member extraction, and the file-tree listing shown for an archive |
| `Cmedit.Xml` | Small non-validating XML pull parser (entities, CDATA, local-name matching), shared by the three container readers |
| `Cmedit.Docx` | `word/document.xml` → the formatted view's paragraph model, each paragraph tagged with its canonical `<w:p>` ordinal for page ↔ reflow place-keeping |
| `Cmedit.Opc` | OPC packaging for the Word page view: part names, content types, relationships resolved by central-directory lookup (external targets never fetched), the shared body-part resolver, `.odttf` de-obfuscation |
| `Cmedit.XmlNs` | Namespace-URI XML for the OOXML parsers: resolved event stream, bounded strict element trees with `mc:AlternateContent` already resolved to one branch, query and unit helpers |
| `Cmedit.DocxParse` | A Word package → the resolved `DocModel`: which parts to read, the streamed body, fields, notes, sections, objects (memoised per part under a document-wide object budget), the canonical paragraph ordinal |
| `Cmedit.DocxStyle` | Styles, theme, settings and font table as partial property records merged along the style cascade, theme colours resolved as read |
| `Cmedit.DocxNum` | List numbering: `numbering.xml` definitions and the document-order counters that finish every list label |
| `Cmedit.DocModel` | The page view's resolved document IR (sections, blocks, runs, tables, floats, notes, object IRs) in integer `Twip64` units (1/64 twip), with the bounds, walkers and `forceDocModel` |
| `Cmedit.TextShape` | Text shaping: face chains and fallbacks, per-glyph `Twip64` advance quantisation, `w:kern`-gated kerning, UAX #14 + CJK line-break opportunities |
| `Cmedit.DocLayoutTypes` | The typesetter's shared types: `PageStart` checkpoints and their progress key, `LayoutEnv`, `PageLayout`, `PaintEnv` |
| `Cmedit.DocLayout` | The typesetter: `layoutPage`, one page from one checkpoint to the next, and the checkpoint unfold (`pageStarts`); paragraphs, columns, headers/footers, footnotes, keep rules |
| `Cmedit.DocLayoutTable` | Table layout: grid and auto-fit column widths, rows, merged cells, collapsed borders, splitting rows across pages, repeated header rows |
| `Cmedit.DocLayoutFloat` | Floating objects: positioning against their reference boxes, text-wrap exclusions, page-space geometry helpers |
| `Cmedit.DocPaint` | A laid-out page → scene plus the page's `PageGlyph`s: glyph outlines, rules, cropped pictures, object renderers placed by one `CTransform` each |
| `Cmedit.DocObject` | What the object renderers share: the `ObjResult` they return and the `TextKit` measure/draw callback they set text through |
| `Cmedit.DocxDraw` | DrawingML, VML and cached-SmartArt drawings: shapes, groups, fills, outlines, pictures, text boxes (laid out through a callback) → drawing commands |
| `Cmedit.DocxPreset` | The DrawingML preset- and custom-geometry guide evaluator (ECMA-376 §20.1.9–10), total and bounded |
| `Cmedit.DocxVml` | The VML parser: shapes, groups, paths, CSS styles, image data and OLE previews, `v:textpath` WordArt watermarks |
| `Cmedit.Chart` | DrawingML 2D charts: chart part → `ChartIR` → drawing commands (bar, line, area, pie, doughnut, scatter, bubble, radar; axes auto-scaled with bounded ticks; legends, data labels) |
| `Cmedit.MathLayout` | OMML equations: `m:oMath` → `MathIR` → a measured box of drawing commands (TeX-style constants from the font size) |
| `Cmedit.Xlsx` | Workbook, worksheets and shared strings → the read-only spreadsheet grid |
| `Cmedit.Formula` | Spreadsheet formula parser and evaluator, for the cells a workbook left uncalculated |
| `Cmedit.Epub` | Container/package/spine plumbing + a minimal XHTML → paragraph mapper |
| `Cmedit.Odf` | OpenDocument `.odt`/`.ods`: the automatic-style table, then the same two targets |
| `Cmedit.History` | Bounded `Seq` histories (`pushHist`): undo/redo, navigation trail, find history |
| `Cmedit.Journal` | Crash-recovery journal format, naming and the recovery decision (pure) |
| `Cmedit.HelpCard` / `Cmedit.Manual` | The F1 keyboard card and the built-in Markdown manual |
| `Cmedit.About` | The About box's animated wordmark (pure frame→cells generation) |
| `Cmedit.Render` | Model → cell grid, and the diff to escape codes |
| `Cmedit.PdfRender` (+ `PdfRenderFont`, `PdfRenderShade`) | PDF page → scene for the page view: the graphics state, text with PDF's own widths (substitute fonts stretched to them), forms/Type 3/patterns shared via `CTransform`, shadings and meshes, transparency, annotation appearances |
| `Cmedit.PageGlyph` | One positioned character of a rendered page (scene-space box, text, direction): the format-neutral unit of the page view's select tool |
| `Cmedit.PageStrip` | The page view's fit-width layout (PDF and DOCX): an anchor-based continuous column of pages, page bands rendered once and composited (or placed by source rectangle on kitty), screen ↔ page coordinates for the select tool, highlight tinting |
| `Cmedit.PdfObj` | The PDF object layer shared by the reading view and the page renderer: lexer, object scan, object streams, filters, content tokenizer, page tree, the document budget (`Fuel`) |
| `Cmedit.PdfImage` / `Cmedit.PdfFunc` / `Cmedit.Ccitt` | PDF image XObjects and inline images → RGBA (every colour space, masks, CMYK JPEG); PDF functions (sampled, exponential, stitching, PostScript calculator); CCITT fax G3/G4 |
| `Cmedit.Jobs` | Background-job supervision: one job per kind, newest cancels the previous, forked unmasked so a kill is immediate |
| `Cmedit.App` | IO driver: setup/teardown, reader thread, event loop |

## Tests

`make test` runs a hand-rolled suite (no external framework needed offline)
covering the text buffer, width/column mapping, the input parser, the editor
update function, every decoder and view. It is built at `-O1` so it runs in
about half a minute; `make test-full` builds the same suite at `-O0`, where
the memory-retention guards cannot be rescued by the optimiser, and is run
before releases.

## License

Copyright © 2026 Benjamin Marsh.

CMeDit is free software, licensed under the **GNU General Public License,
version 3** (GPL-3.0-only). You may use, study, share and modify it under those
terms; distributed derivative works must remain under the GPL. It comes with no
warranty. See the [`LICENSE`](LICENSE) file for the full text.

## Acknowledgements

CMeDit's decoders and renderers are written from published specifications
and papers, and are held to reference implementations by comparing *output*
(`docs/plans/bench/` has the harnesses), not by following their source. The
sources each one is written from:

- **JPEG.** ITU-T T.81, JFIF 1.02, and the Loeffler–Ligtenberg–Moschytz
  IDCT; it reproduces libjpeg-turbo's output exactly. This software is based
  in part on the work of the Independent JPEG Group.
- **WebP (lossy).** RFC 6386, *VP8 Data Format and Decoding Guide*: the
  bitstream, the boolean decoder, the prediction modes, the inverse
  transforms, the loop filter, and its tables of default probabilities and
  quantiser steps, which are the format's constants and are reproduced from
  the RFC. The RFC's code components are © 2010, 2011 Google Inc. under the
  BSD licence below. Colour conversion is ITU-R BT.601; output matches
  libwebp's bit for bit.
- **JPEG XL.** ISO/IEC 18181-1. The cosine transforms use the radix-2
  recursion of B. G. Lee (IEEE Trans. ASSP 32, 1984) in the self-recursive
  form of S. M. Perera and J. Liu (SIAM J. Matrix Anal. Appl. 39, 2018); the
  noise generator is S. Vigna's xorshift128+ seeded with SplitMix64, as the
  standard prescribes. The bounds on spline counts and on the area splines
  may paint are the level 10 limits of the standard's Annex M. Output is
  held to libjxl's.
- **CCITT fax (PDF).** ITU-T T.4 and T.6, and the `CCITTFaxDecode`
  parameters of ISO 32000-1.
- **PDF.** ISO 32000-1 and Adobe's *PDF Reference*, sixth edition, whose
  Appendix D is the source of the standard encoding tables. Glyph names are
  mapped to Unicode with values from the **Adobe Glyph List**
  (`glyphlist.txt`, © 2002–2019 Adobe, BSD licence below): it is the
  normative mapping the PDF standard itself refers to, so `Cmedit.PdfObj` and
  `Cmedit.FontCore` carry the subset of it they need. DeviceCMYK is converted
  with corner colours measured from pdftoppm's rendering
  (`docs/plans/bench/cmyk_measure.py`); pages are compared with poppler's.
- **Vector rasteriser.** Coverage is the signed-area accumulation buffer
  described by Raph Levien for font-rs (*Inside the fastest font renderer in
  the world*, 2016); compositing follows W3C *Compositing and Blending
  Level 1*. Filters follow W3C *Filter Effects Module Level 1* (and SVG 1.1's
  filters chapter): a large Gaussian blur is the three successive box blurs
  the specification describes, with the box widths chosen to match the
  Gaussian's variance as in P. Kovesi, *Fast Almost-Gaussian Filtering*
  (DICTA 2010). Output is compared with resvg's.

The two BSD-licensed sources named above carry this licence, with "Google"
and "Adobe" respectively as the copyright holder's name:

```
Copyright (c) 2010, 2011, Google Inc.  All rights reserved.
Copyright 2002-2019 Adobe (http://www.adobe.com/).

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

  * Redistributions of source code must retain the above copyright notice,
    this list of conditions and the following disclaimer.

  * Redistributions in binary form must reproduce the above copyright notice,
    this list of conditions and the following disclaimer in the documentation
    and/or other materials provided with the distribution.

  * Neither the name of Google (for RFC 6386) or Adobe (for the Adobe Glyph
    List) nor the names of its contributors may be used to endorse or promote
    products derived from this software without specific prior written
    permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Contributing

Contributions are welcome — see [`CONTRIBUTING.md`](CONTRIBUTING.md). Merging a
contribution requires agreeing to the [Contributor License Agreement](CLA.md),
which is handled automatically by a bot on your first pull request.
