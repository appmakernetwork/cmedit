# CMeDit

*A play on **CMD** and "**C Me Edit**".*

A terminal text editor written **from first principles in Rust**, with no
third-party crates. It is modeless: you type and the characters appear.
There is a menu bar across the top, a row of shortcut hints along the
bottom, real mouse support and the system clipboard behind Ctrl+C/X/V. It
also reads CSV, images, SVG, PDF, Word, spreadsheets, e-books and archives.

No TUI framework is used. Raw-mode terminal control, the input parser, the
renderer, the menus and every file decoder are part of this project.

**Website:** <https://appmakernetwork.com/cmedit/> ·
**White papers:** [*CMeDit: A Text Editor That Exists*](https://appmakernetwork.com/cmedit/whitepaper),
about the Haskell editor, and [*CMeDit: A Specification That Used to Be a Text
Editor*](https://appmakernetwork.com/cmedit/whitepaper-2), about the move to Rust

## Coming from 0.17 or earlier

Versions up to 0.17.0 were written in Haskell. From 0.18.0 CMeDit is the
Rust port of that editor. It reads the same settings, recent files, sessions,
bookmarks and crash drafts from the same places, and takes the same
command-line options. The [coverage map](docs/parity/README.md) lists where
the two differ.

0.18.0 left out background notifications, the window title, `n` and `p` in
PDFs, two Terminal menu entries and Yarn Plug'n'Play linting. 0.18.1 has
them again. One default differs: workspace copies of ESLint and Stylelint
run only with `lint-local = on`.

The Haskell editor is kept at tag
[`v0.17.0`](https://github.com/appmakernetwork/cmedit/releases/tag/v0.17.0)
and on the `haskell` branch:

```sh
git switch haskell                              # in this checkout, or
git worktree add ../cmedit-haskell haskell      # beside it
```

## Run it

On Linux, use Rust and Cargo with edition 2024 support, a C compiler, `ar`
and Make. The tested toolchain is Rust 1.99.0 on x86-64 Linux. Cargo has no
third-party dependencies.

```sh
make
./cmedit
./cmedit +18 src/editor.rs
./cmedit README.md Cargo.toml
./cmedit --line-numbers --wrap .
./cmedit --restore
./cmedit --text-render=kitty src/main.rs
./cmedit --gui --prose README.md
./cmedit --help
```

`cargo run --release -- README.md` also works. The default interface needs
a terminal. On Linux, `--gui` opens a native Wayland or X11 window and works
without a controlling terminal. In terminal mode, redirecting stdout writes
converted text. Use
`--convert` for explicit conversion and `--sheet N` for a one-based sheet.

```sh
./cmedit --convert report.docx > report.txt
./cmedit --convert --sheet 2 budget.xlsx > sheet2.csv
```

## A quick tour

Type to edit. Shift extends a selection. **Ctrl+S** saves and **Ctrl+Q**
quits, asking about unsaved changes. **F1** shows help and **F10** opens
the menu. Menus and the command palette offer alternatives when the terminal
intercepts a shortcut. Some modified keys require an extended keyboard
protocol. The bottom row changes with keyboard focus. Click a single
shortcut or its label to run it. Grouped keys like ↑↓←→ are reminders.

While the menu bar has focus, the underlined letters open menus and
choose commands. Arrow keys skip separators. **File** lists up to six
recently closed files, checking for external changes when it opens.
Reopening a recent text file restores the last saved cursor position.
The editor also reads lists that contain paths alone.
**Revert** appears for unsaved changes or a change on disk. **Window**
lists open documents with a tick on the active one and a dot on edits.
On narrow screens, the command name gets priority over the shortcut.

**F1** opens a keyboard reference. Press **Tab**, then **Enter** to read
the [built-in manual](docs/manual.md), also available under **Help → Manual**.
Use **Ctrl+F** to search it and **Ctrl+W** to close it. The manual opens as
a read-only Markdown tab. **Ctrl+Shift+S** creates an editable copy.
**View → Theme** previews colours as you move between buttons. Escape
restores the original theme. Use Settings to keep a default.

| Task | Keys |
| --- | --- |
| New, open, save as, close | Ctrl+N, Ctrl+O, Ctrl+Shift+S, Ctrl+W |
| Open by name or run a command | Ctrl+P, or Ctrl+P then `>` for commands |
| Switch documents | Ctrl+Tab, Alt+, and Alt+., Alt+1 through Alt+9, Alt+0 for the last tab |
| Navigate | Ctrl+G for line, Ctrl+] for matching bracket, Alt+Left/Right for history |
| Undo and redo | Ctrl+Z, Ctrl+Y |
| Cut, copy, paste, select all | Ctrl+X, Ctrl+C, Ctrl+V, Ctrl+A |
| Duplicate, move, join or delete lines | Ctrl+D, Alt+Up/Down, Alt+J, Ctrl+Shift+K |
| Comment or complete a word | Ctrl+/, Ctrl+Space |
| Find or replace in this document | Ctrl+F, Ctrl+R, F3, Shift+F3 |
| Find or replace across files | F4, F6, F7 for results, F11 or Shift+F11 to step |
| Look up a declaration | F12 or Ctrl+click an identifier |
| Text context menu | Right-click selected text or use Shift+F10. Right-click the caret for Paste if the clipboard has text |
| Open a web link | Ctrl+click an HTTP or HTTPS URL or right-click an unselected link |
| Move through diagnostics | F8, Shift+F8 |
| Focus the terminal or return to the editor | Ctrl+backtick |
| New terminal, terminal activity | Ctrl+Shift+backtick, F9 in the editor or Shift+F9 anywhere |
| Toggle a bookmark, next or previous | F2, Shift+F2, Ctrl+F2 |
| Show the explorer, wrap, show numbers | Ctrl+B, Alt+Z, Alt+L |
| Settings | File → Settings or Ctrl+, |

**Whole-line cut.** Ctrl+X and Ctrl+K copy a whole line if nothing is selected.
CMeDit 0.17.0 has an unusual last-line case that the port preserves. On the
last line of a multiline file, the text stays in place and the cursor moves
to column one. Use Ctrl+Shift+K to delete that line, or select the text
before cutting.

**Files.** Ctrl+O opens the browser. Ctrl+L in the browser accepts a path.
Type to move to a matching name, use arrows to expand folders and press
`.` to toggle hidden entries. In the explorer, F2 puts the cursor at the
end of the current name. Type to append or press Ctrl+A to replace it.
Insert creates an entry. Delete asks for confirmation with Cancel selected.
**Confirming deletion of a folder removes everything in it.** Right-click
opens context actions. Copies and moves support directories and offer
conflict choices for occupied destinations. Escape cancels a running
transfer. Save All batches named writable text documents.

**Folder view.** Open a directory in the native window or on a terminal
with pixel graphics. Ctrl+1 shows the grid, Ctrl+2 shows details, Alt+S
cycles the sort order and Alt+Shift+S reverses it. Type a name to select
it or press Ctrl+L and Tab to complete a path. Alt+Left and Alt+Right
navigate history. F5 refreshes the listing.

- The grid, Details and Quick Look use the original CMeDit file artwork.
  The grid opens at 96 px. Use `[-][+]` in the header or press `-` and `+` to
  resize the icons. On narrow screens the header drops zoom first, then
  Search and finally Back and Forward. The footer switches between Grid
  and Details even on terminals without Ctrl+number support. Folder names
  use CMeDit Fine Bold, with cell labels for names the face cannot set.
  Files can acquire thumbnails after their type icons appear.
- The grid and Details show a scrollbar at the right edge when there are
  more rows than fit. Drag the thumb, click the track or roll the wheel.
  Scrolling keeps the selection in view and leaves marked files intact.
- **`/` or Ctrl+F** searches relative paths in the current folder and its
  subfolders. The best 256 hits stay in the grid or details list, in
  relevance order. Tab or Down moves to the hits. Enter opens one and Esc
  returns to the listing. While typing, clipboard shortcuts edit the query.
  This uses the same scan limits and skipped directories as Ctrl+P.
- **Space** opens Quick Look. Step between entries with the arrows or wheel.
  PgUp and PgDn turn PDF pages. Enter opens the file. Escape closes the
  preview and leaves existing marks in place. OpenDocument text and
  spreadsheets show their contents here. The icon grid can still show
  the embedded thumbnail.
- **F2** selects a file's stem for renaming. Insert starts a new file and
  Ctrl+Shift+N starts a new folder on terminals reporting that shortcut.
  Enter or Tab commits the name. Escape cancels without creating anything.
  A name collision keeps the field open.
- Ctrl+click marks several items. Ctrl+X, Ctrl+C and Ctrl+V move or copy
  them. For collisions, choose Keep Both, Replace when available, Skip
  or Cancel. Replacing a folder removes its existing contents. Delete
  asks for confirmation before removing a folder and everything inside.
- Right-click a directory to open a terminal there. Enable **Follow
  Terminal Folder** to follow local OSC 7 directory reports from the active
  shell. A series of shell directory changes takes one Back step to undo.
  The menu setting lasts for this session. Use `folder-follow-terminal = on`
  for future sessions.
- **Git badges** show `U` for untracked, `M` for modified with unstaged
  edits, `A` for staged and `!` for a conflict. A dot on a folder signals
  changes inside it. Git-ignored items are dimmed. Pause over a tile or
  Details row for an explanation, or select the item with the arrow keys
  to see its Git state in the status bar. Turn off **Folder Git badges**
  in Settings (Ctrl+,) or set `folder-git = off` to stop the checks.
- `folder-font = terminal` uses cell labels. It also uses cell menus
  outside Full Graphics Mode. `folder-view = off` keeps the explorer as
  the directory view.

On a graphics terminal, opening a cell menu over a folder leaves the
uncovered part of each icon and filename visible. On Sixel terminals,
moving focus to the explorer or cutting an entry keeps the icon visible.
The Sixel encoder uses the original editor's 252-colour palette.

When the terminal identifies as a supported Kitty version, the context menu
also offers **Download to This Computer** and **Upload Here**. These transfer
files through the terminal, including when the editor runs over SSH.
A drop can supply up to 100 paths. An explicit upload accepts up to
256 paths. Review the paths and the terminal's permission prompt. This
is a separate operation from copying within the editor's filesystem.

**Word completion.** Ctrl+Space completes from nearby words and other
open text files. Repeat Ctrl+Space to cycle, type to narrow, scroll or
click a result. The dropdown stays anchored to the prefix. The scan
stops at 100 suggestions, 100,000 lines or 4 MiB of source text.
The PTY tests cover cycling, mouse selection after scrolling and undo.

**Quick Open.** Ctrl+P searches the workspace or active file's folder.
Recent files lead the empty list. Type a few letters to see matches
with the matching characters underlined. After you move the selection,
the picker follows that file as more results arrive. Type `>` for
commands. Ctrl+Tab lists the other open documents in recent order.
Press it again to move down, then Enter to switch. See the
[ranking checks and timings](docs/parity/README.md#quick-open).

**Syntax highlighting.** The editor and Quick Look use the same rules
for SQL, Python, Markdown, HTML and XML, JavaScript and TypeScript, CSS,
shell, JSON, YAML, TOML, INI, FreeMarker, Jinja, Haskell, CSV and TSV
source, RTF markup and ZIP listings. Rust and C-family modes have a
smaller keyword set. Highlighting skips lines above 20,000 characters.
After a large jump the first frame can use local context while a
background scan checks for earlier multiline comments and strings.
[Syntax comparisons](docs/parity/README.md#syntax-highlighting) check
the tokens and all six theme palettes against CMeDit.

**Search.** Local find supports multiline text, case sensitivity, whole
words and input history. In workspace search, Tab moves through the fields.
Alt+C toggles case matching, Alt+W whole words and Alt+X regular expressions.
Enter runs the search or opens a highlighted result. **Alt+D** or **[Doc]**
adds PDF, DOCX, RTF, ODT, XLSX, ODS and EPUB up to 64 MiB. Open a hit to
select the text on its page, in its chapter or in its paragraph. A workbook
hit selects the matching cell on the right sheet. In readers, F3 and
Shift+F3 search across pages and chapters. F7 returns to the result list.

F4 and F6 search under the open workspace or, without one, the active
file's directory. Files outside that root stay out even when open.
Use comma-separated patterns such as `src/**/*.rs, !**/generated.rs`.
The [scope checks](docs/parity/README.md#workspace-search-scope) cover
case folding, directory pruning and file selection.

In the replacement panel Ctrl+Enter stages one selected file. Alt+R
acts on all eligible text files and reports skipped documents. For up
to 50 files, review the changed buffers and use Save or Save All. A
newly staged CSV opens as text. Alt+T switches to its table.

**Over 50 files**, the confirmation offers to write closed files
directly to disk. Those writes have no Undo. Each save checks the disk
version again. A conflict can leave some files saved and others skipped.
Open tabs keep their edits unsaved and undoable. Both paths have a
128 MiB budget for the original and replacement text together.

The scan reads snapshots of open buffers and skips large disk files,
hidden directories, build output and directory symlinks.

F12 uses declaration patterns for Python, JavaScript/TypeScript, SQL,
Haskell, shell, Ruby, Go, PHP and Rust. Use Home or End to reach either
end of the list, type to narrow it, and press Enter to jump. The picker
can show 2,048 sites. It checks the destination again before opening it.
[Definition checks](docs/parity/README.md#definition-lookup) cover the
reference languages, unsaved changes, long lines and stale results.

**Tables.** CSV and TSV open as a grid. Alt+T switches to the source.
Arrow keys move, Shift+arrows select a rectangle, typing replaces a cell
and Enter or F2 begins editing its current value. Escape cancels an edit.
Alt+Up/Down inserts a row, Ctrl+Delete removes one and Alt+S sorts by the
current column. Quoted commas, doubled quotes, embedded newlines and ragged
rows are supported. Cell edits immediately update the underlying text.
Enter or Tab groups a cell edit into one undo step. Escape restores the
original field and row length, keeping redo history. Restoring the saved
values of a row also restores its optional quotes. Editing the source
directly still lets you change the quoting deliberately. Sorting recognises
dates, times, amounts, percentages and grouped numbers when all non-empty
values agree on a format. Mixed columns recognise ordinary numbers,
including scientific notation, and use Unicode case folding for text.
Empty cells stay last in either direction. In a mixed column `NaN` stays
in the text group to give sorting a consistent order.
Ctrl+A selects the grid. Copy and Cut check the full rectangle, including
empty positions in short rows, against the 12 million cell and 32 MiB
clipboard limits. A rejected cut preserves the file and clipboard. Close
an unterminated final quote in source view before moving the field away
from the end or appending to that row.
Drag the header borders to change column widths and the gutter `+` to
expand a multiline row. Double-click to reset. The bottom scrollbar pans
through wide columns without moving the active cell. The right scrollbar
accounts for multiline rows and the frozen header. Live Find highlights
individual cells and counts each once in tables up to 20,000 grid
positions and 4 Mi characters. F3 can search larger tables as well.
Large fields are clipped for display one physical line at a time.
Searching still reads complete values. Ordinary typing, Escape and undo
in a neighbouring cell reuse the surrounding record's index.

### Documents and images

Use `[` and `]` to change pages, chapters or sheets, and Ctrl+G to jump.
`p` and `n` also change pages and chapters.
Ctrl+Shift+S exports text or a sheet from a read-only container.

**PDF and DOCX.** Alt+T switches between pages and reflowed text. With
`pdf-view = auto` and `docx-view = auto`, supported documents show pages
on pixel displays. Set either option to `page` or `reflow` to choose the
initial view. Word pagination runs in the background. A request for a
later page can wait for layout while the editor remains responsive.
Word list items keep their indentation when the number is hidden.
Linked lists continue numbering across paragraphs and honour explicit restarts.
Page numbers follow the section's format unless a field asks for Roman,
alphabetic or decimal numbering. Page totals update when pagination
finishes. Title and author fields use the document's own properties,
falling back to their saved text when properties are unavailable.
The page view supports right, centred and decimal tab stops. Tab leaders
are visible on the page and omitted when you copy a selection.
Underlines can have their own colour, weight and pattern. Word's double
strike, dotted and wavy rules follow the font's baseline and thickness.
Shared table borders use the stronger of the two neighbouring rules.
Thin borders, column dividers and footnote separators stay visible when
zoomed out. A split table row closes at the foot of the page.
Inline equations follow the text baseline. Display equations use their
own alignment, with space for roots, fractions, scripts and large operators.
Word charts use the values saved inside the document. The editor never
opens a linked workbook. It can draw columns, bars, lines, areas, pies,
doughnuts, scatter plots, bubbles, radar charts and combined plots with
a second scale. Reversed category axes keep all labels that fit.
Some 3D charts are drawn flat. Unsupported or oversized charts use a
placeholder. See [chart comparisons](docs/parity/rendering.md#word-charts).

In Word's reflowed view, ordinary paragraphs have a blank line between
them. Lists use bullets and hanging indents, and table cells use tab stops.
Headings, colours, emphasis, alignment and page rules follow the formatted
reader. Ctrl+C copies the displayed lines. Export and `--convert` keep
paragraph spacing without the screen wraps. Bookmarks remember the source
character at the top of a wrapped page.

In page view, `w` alternates between one page and a continuous column fit
to width. Use `+` and `-` to zoom or drag a rectangle around a detail.
Press `a` to switch between ASCII, colour cells and pixels without
moving the page. Kitty can reuse the current continuous page strips.
Press `s` to select text by dragging and Ctrl+C to copy. Ctrl+F searches
the reading view. `0` resets the zoom. The settings `pdf-fit = width` and
`pdf-drag = select` change the initial layout and tool for both formats.
Word selections keep raised footnote numbers and scripts with their
source text. The [layout checks](docs/parity/rendering.md) cover all
98 test pages, including 588 selections and their highlights.
In a PDF, dragging over part of a ligature selects just those letters.
An accent stays with its base letter. A superscript keeps its position
on the page and copies with the original line. The reader uses the
document's Unicode mappings for composite fonts and skips unmapped
glyph numbers when copying. When an unembedded font resolves to a large
supported CID-keyed CFF collection, the viewer reads the outlines needed
on that page. If the prediction misses an outline, it discards the
incomplete page and retries with the full font.

Embedded PDF pictures use up to 600 dpi of their placed size, capped
at eight million pixels per picture. A larger placement can request
more detail. Zooming out averages the pixels of a scan and respects
transparency. If a clipped page has room for the reduced image alone,
the renderer recalculates column weights as it goes. This keeps the scan
visible within the page memory limit. `make pdf-raster-bench` compares
three synthetic scans with the Haskell renderer and requires identical
RGBA pixels. Large opaque 8-bit Flate scans in device gray or RGB can
be read in bands, without holding the full decoded stream alongside a
second RGBA copy. Colour keys, masks and predictors use the general
decoder. The viewer keeps any partial coverage introduced by filtering.

Repeated table rows can share character data on the same page. The
[Word benchmark](docs/parity/rendering.md#word-layout-measurements)
measures time and peak memory through the last page.
Page layout is approximate. Font substitutions, complex scripts and
unsupported document features can affect the result.

**Archives.** ZIP listings show a tree of folders and members with
uncompressed sizes, space saved, timestamps and encryption notes.
Reading a directory does not unpack its members to disk. Ctrl+F searches
the listing and Ctrl+Shift+S exports it as text. When opening a large
deflated member, the reader keeps a 64 KiB input buffer alongside the
unpacked contents.
[Archive checks](docs/parity/README.md#archive-listings) compare the
generated text with CMeDit.

**Other documents.** OpenDocument text supports inherited automatic
styles, lists, explicit spaces, line breaks and tab-separated table rows.
An EPUB scrolls as one book. Use `n` or `]` to advance a chapter and
`p` or `[` to return to the chapter start or the preceding chapter.
Ctrl+G jumps by chapter number. Selection can cross a chapter boundary.
Unreadable chapters are reported when the book opens. Alt+T toggles
the archive listing where available.
In RTF it toggles between the formatted reader and editable markup,
including unsaved edits. Undo, Redo, Save, Save As, Save All and crash
recovery use the original markup. Use `+LINE` when opening a file to
jump straight to that line of the markup. The reader displays paragraph
indents, alignment, legible document colours, headings, bullets and page
rules. Arrows and Space scroll. Drag or hold Shift while moving to select.
Ctrl+C copies the displayed lines and `--convert` exports unwrapped text.

**Workbooks.** Excel and OpenDocument sheets keep their saved answers.
If a formula has no stored value, the reader can calculate arithmetic,
ranges, cross-sheet references and 58 functions. Unsupported formulas
stay blank. The calculation budget covers the first 50,000 uncached
formulas in workbook order. Other limits can stop calculation earlier.
The status bar and `--convert` diagnostics report computed
and missing answers. Switching between sheets preserves each selection,
scroll position and manual sizing. Export writes displayed values to CSV.
[Workbook checks and limits](docs/parity/README.md#workbook-calculation)
cover the Haskell comparison and read-only behaviour.

**SVG.** Alt+T switches between the picture and its source. Edit a UTF-8
SVG, then switch back to render the changed buffer. Use `svg-view = source`
to start in the editor. Gzip-compressed SVGZ and UTF-16 SVG open read-only.
The static renderer can use embedded images and local references within
the document directory. It does not run scripts or download resources.
Labels and their underlines can follow curves. The renderer handles
`textLength`, letter spacing, kerning and `text-rendering="geometricPrecision"`.
It reads modern RGB and HSL syntax, HWB, Lab, OKLCH and Display P3
colours and draws in eight-bit sRGB. It can soften and tint shadows,
use solid fill and stroke colours as filter inputs, expand or erode a
shape and shade a surface with a distant diffuse light.

For short labels in large supported CJK fonts, the editor reads the
character outlines it needs. Available fonts still affect the result.
Check the warning line on complex drawings. Bidirectional text, shaping,
ICC profiles and effects that sample the backdrop have
[known limitations](docs/benchmarks/svg/accuracy.md).

**Images.** PNG, JPEG, JPEG XL, WebP, BMP, GIF and Netpbm support `0` to fit,
`w` to fit width, `1` for actual size, `+` and `-` to zoom, arrows to pan
and `a` to change rendering modes. Kitty and sixel need positive terminal
replies. Colour half-blocks and ASCII work without a graphics protocol.
GIFs play in the terminal and in a native window. Entering the picture
editor pauses playback. Edits keep the current frame pinned. WebP handles
both VP8L and VP8 with alpha, and JPEG XL handles modular and VarDCT files.
For animated WebP and JPEG XL you see only the first displayed frame.
Large BMP and binary Netpbm files with supported headers can load a few
rows at a time. Lossy WebP uses a sliding window for filtering. Eligible
lossless JPEG XL tiles go straight into the displayed image.
For ordinary PNG files of 128 KiB or more, the viewer can feed the
decoder from a reusable 64 KiB block. PNG uses CPU detection for
vectorised Sub and Paeth filters on x86-64.
The inflater checks for BMI2 to accelerate bit shifts, PCLMULQDQ for
CRC-32 and AVX2 for Adler-32. Portable routines handle other processors.

**Recovered pictures.** If a PNG omits every chunk checksum or a JPEG
has damaged scan data with single-symbol tables, the editor can sometimes
display a recovered image. Check the warning when opening the file.
Missing JPEG data can appear as grey or incorrect colours. These pictures
can only be saved to a different path. The regular decoder and embedded
images retain strict checks.

Kitty can stretch a bounded raster to its full display size. On a large
screen the editor limits still-image uploads to 2,097,152 pixels
and vector previews to 1,200,000 pixels. Hit testing and selection use the displayed size.
Fit-width pages normally reuse tiles. Above this pixel budget the
renderer sends one scaled image to avoid seams. Image and page viewports
are limited to 4,096 pixels per side. Sixel needs one sample per display
pixel, so its viewport also has to fit the sample budget.

**Kitty transport.** CMeDit probes compressed inline graphics and local
image sharing independently. On Linux a terminal with shared access can
receive pixels via private objects in `/dev/shm`. Other builds probe
delete-after-reading temporary files. The local path takes priority,
then zlib when useful, then direct inline data. Ignoring the local probe
leaves the ordinary inline path available. `--stats-on-exit` reports
graphics placements and wire bytes. The same transport covers graphical
text, folder tiles, previews, PDF strips and images decoded by the terminal
panel. A local transfer holds at most 256 objects and 64 MiB at a time.
The panel still refuses child requests to open named objects.

**Large photos.** A JPEG can open at a reduced scale. Zoom into a detail
and the editor decodes a sharper image in the background. You can start
drawing during refinement. The editor rescales annotations and their undo
history when the sharper image arrives. Export and edits that change the
underlying pixels wait for the finest supported scale. Press **Esc** to cancel.
If the file changed on disk, use **File → Revert** to reload it first.
Photos over the 40 million pixel or 20,000 pixel per side display limit
remain reduced. Check the scale in the status bar before exporting.
On x86 machines with AVX2, the decoder selects vectorized inverse
transforms and colour conversion automatically. Other CPUs keep the
portable path. Large JPEGs are decoded on up to four cores. See the [JPEG measurements](docs/benchmarks/jpeg.md)
and [image checks](docs/parity/images.md) for timings and limits.

### Picture editing

Press **E** in a Kitty or sixel picture view. The floating palette uses
the original CMeDit Workshop icons. Drag it by the dotted grip at the
top or press **Tab** to switch to a single row. Press **E** again to return
to viewing. The following keys work while the canvas has focus.

| Task | Keys or gesture |
| --- | --- |
| Pen, marker, line, arrow, rectangle, oval | P, M, L, A, R, O |
| Text or numbered marker | T or N and click. Enter places text. Ctrl+click reopens a label. |
| Move, duplicate, erase, fill | V and drag, J to duplicate a selection, D and click, F |
| Choose a colour | 1–8 select presets. `c` and `C` cycle in opposite directions. `#` opens the hex field. |
| Constrain a shape | Hold Shift or Ctrl while drawing for 45° lines and arrows, squares or circles. |
| Size or zoom | Brackets or wheel for size, Ctrl+wheel for zoom |
| Blur or pixelate a rectangle | B or I and drag |
| Clone or heal a blemish | S or H. Alt+click sets the source. Backspace clears it for automatic healing. |
| Crop and straighten | X and drag, turn outside a corner, Enter to apply or Escape to cancel |
| Rotate, flip, resize, sample a colour | Right-click on the image |
| Undo, redo, copy PNG | Ctrl+Z, Ctrl+Y, Ctrl+C |

Click the active Text or Number tool again for its properties card. A
text outline is one round-joined stroke along every letter, drawn under
all of them, with half its width outside the letters. Auto draws it in
black or white at 55% opacity, as in the original. A number badge draws
bold digits in black or white, whichever contrasts with the disc, inside
a contrasting ring. The Number card sets the next number and a digit
outline of its own. Text settings do not change badges. With the Number
tool, the pointer previews the badge it would place, and the wheel sets
its size as it does for brushes.

When zoomed in so an image pixel is larger than a screen pixel, drawings
and drafts are rasterised at the picture's own resolution and enlarged.
The view then shows the pixels a save will write. The brush ring and
the crop frame stay at screen resolution.

The palette uses the active colour slot for both shortcuts and the
eyedropper. Escape during a colour adjustment restores the previous colour.
Escape while dragging the palette returns it to its original position.

Clone copies the sampled texture. Heal fits that texture to the colour
around the stroke while keeping the original transparency. With no source
selected, Heal looks for a nearby match. If none fits, it interpolates
from the surrounding pixels. A brush that covers the whole picture needs
an explicit source. Press Escape to cancel a job.

**Ctrl+Shift+S** exports PNG or JPEG, including on a cell-only terminal.
Opaque PNGs are saved as RGB. A transparent pixel keeps the alpha channel.
Large exports can use up to four cores. A PNG may use different compression
for different parts of the picture while preserving the same pixels.
The first in-place save asks before replacing the original. JPEG is lossy.
Exports flatten drawings and omit original metadata. The open tab keeps its
drawing and undo state until closed. **Unsaved picture edits do not have a
crash journal.** Save working copies as you go.

### Commands and diagnostics

On POSIX, **File → Open Terminal Panel** starts the configured shell. Use
the Terminal menu to search scrollback, open output in an editor tab, send a
selection, collect diagnostics or control a foreground job. **Open Scrollback
as Document** copies everything the terminal still holds into a tab.
**Open Terminal Here (Host Split)** asks tmux, zellij, WezTerm, kitty or
Windows Terminal around the editor for a pane in the same folder. It is also
in the File menu when one of them is detected. kitty needs `allow_remote_control`.
Bash, Zsh and fish integration tracks command boundaries and exit status.
For a recognised command, Rerun on Save can repeat it after writing a file.
Enable this only for a command you intend to repeat.

**Terminal Activity** opens with F9 in the editor, Shift+F9 from the
panel or the `≡` button in the terminal header. Restarting an exited shell
keeps the command history in the same tab. Output links to the old
scrollback are cleared. Ctrl+F searches the live Markdown report. Ctrl+Shift+S saves a
copy while the report stays open. On a command row, Enter jumps to its
output, `c` copies the command and `r` reruns it. An estimated or unverified
command is typed for review. Only a verified command at an empty prompt
can run immediately. Press `k` to interrupt the current command or `K` to
confirm a forced stop.

The report shows up to 40 recent commands per terminal. Press `e` for
an editable CSV of the last 200 finished commands in each open terminal
and up to eight closed terminals. Unsaved generated reports and tables
stay out of session snapshots and recovery journals. Save the CSV to keep
it. Linux process samples include CPU, resident memory and the process
tree. Brief jobs may finish between samples. Without shell integration,
command lines and times are estimates.

Change the shell, focus key, panel height, scrollback and notification
delay in Settings. Applications running inside the terminal can display
inline Kitty or sixel graphics on a compatible terminal. The editor
decodes these into bounded images and owns the outer placements. Requests
from the child to read files or shared memory are rejected. Menus and
unsupported displays use a coloured cell fallback. The native window
does not currently advertise graphics to programs inside the panel.

Inside the panel the following commands talk to the enclosing editor via a
private socket. Its child environment also sets `EDITOR` and `VISUAL` to
`cmedit --wait`. Use `--nested` to start another editor instead.

```sh
cmedit +18 src/main.rs
printf 'item,count\napples,2\n' | cmedit -
cmedit --wait notes.txt
```

**Edit → Filter Selection Through Command** passes the selection or whole
document through a shell command. Successful UTF-8 output replaces the input
in one undo step. A failed command or a result for an older buffer leaves
the current text intact.

Diagnostics keep syntax and selection colours under the underline.
Graphical text and supported terminals show a wave coloured by severity.
Other terminals use a plain underline. The active line number keeps its
highlight even when the line has a diagnostic.

The Linux build recognises Ruff, Flake8, ESLint, Stylelint, Pyright and
ShellCheck. Installed tools run against eligible named files after an idle
interval or on save. Pyright is opt-in and runs on save. Set `lint = off`
to disable external checks. Project-local JavaScript tools require
`lint-local = on`, including the ones a Yarn Plug'n'Play workspace resolves
through `.pnp.cjs`, which run with `node`. Enable that option only in trusted
workspaces. Even tools
on PATH can load project configuration and plugins. With lint enabled,
Settings can query installed PATH tools outside the workspace for their
version. Local packages and detected package-manager wrappers remain
listed with their version unchecked.

### Terminal display

The terminal window's title names the active document, with a dot for unsaved
changes, and gets its old text back on exit. While the window is in the
background, a finished search, background load, disk-wide replacement, file
transfer or long terminal command posts a desktop notification (OSC 9). That
needs a terminal that reports focus and supports OSC 9.

A zero-width joiner or variation selector keeps a cell of its own, as in
the reference. A terminal that draws it with the previous glyph can shift
the rest of that row by one column until the row is repainted.

Terminal cells are the default. On Kitty-compatible terminals, **View →
Full Graphics Mode** switches to cached graphical text rows, menus and
dialogs. It also draws file icons in the explorer and file pickers, plus
text in Details, Quick Look, paged files, tables and document readers.
Menus and dialogs appear over pictures, tools, thumbnails and pages.
Use Ctrl+= to enlarge document text, Ctrl+- to reduce it and Ctrl+0 to
reset. The explorer, menus and scrollbars keep their physical size.
Graphical scrollbars are continuous tracks. Dragging continues outside
the track until release. In fit-width page view the thumb follows the
position within a page. Search results have their own track below the
search fields, and scrolling a formatted reader keeps its selection.
If the terminal itself handles zoom, CMeDit checks the new cell size.
When the host supplies only the size of the text area in pixels, CMeDit
derives a cell size from the grid. It still requires an explicit graphics
reply before sending pictures.
Set `text-render = kitty` for future sessions or use `--text-render=kitty`
for one launch. If graphics are unavailable the editor uses cells. At
normal zoom an aligned row with an unsupported character can use native
terminal text. At other zoom levels and while scrolling between rows,
the editor keeps the row at its graphical position. If no font can
draw a character, a replacement symbol occupies only its original space.
This does not change the file. Bundled CMeDit Mono and Fine faces work offline. Use
`--text-font system` or `--text-font "Family Name"` to change the graphical
text font. Font lookup runs in the background. Graphical text accepts
windows up to 512 columns, 240 rows and 8,388,608 pixels, with cells
4–32 px wide and 8–64 px high. Individual image and page limits still
apply. The child terminal keeps its own character grid.

On leaving pixel mouse mode the editor restores SGR cell reporting
before checking the new mode. A bare Esc waits 25 ms under normal
conditions. Once a mouse report has started, its bytes can arrive
up to a second apart, even during a redraw or file load. Interrupted
or oversized reports are discarded without typing their coordinates.
The editor reasserts mouse and bracketed paste reporting on focus return.
In graphical mode, two clicks in the same cell count as a double-click
even when the pointer moves a few pixels.

**View → Prose View** or `--prose` enables proportional text with measured
line wrapping. In Markdown, move the cursor onto a line to see and edit
its delimiters. Moving away restores the styled preview. Set
`prose-live-preview = off` to keep delimiters visible. The underlying
source is preserved. Prose works in the native window and in graphical
text mode on Kitty. Very long lines fall back to ordinary text rendering.

## Preferences and recovery

File → Settings previews display changes. Use Up/Down or Tab and Shift+Tab
to move through the sections and the Save and Cancel buttons. Left/Right
cycles values. Enter or Space changes the focused setting. Click a value
or press Alt+Down to open its list, then press Enter to choose. Click a
switch to toggle it. Ctrl+S saves the page. Escape closes an open list or
discards the preview. The writer preserves comments and
unrecognised lines. A minimal config might look like this.

```ini
theme = midnight
tab-width = 4
indent = spaces
line-numbers = on
word-wrap = off
restore-session = on
terminal-height = 30%
terminal-scrollback = 10000
terminal-integration = on
terminal-notify-after = 10
```

Set `debug-stats = on` or use Advanced → Live statistics for average and
peak frame time, resident memory on Linux and the count of background
jobs started. The counters refresh on redraw at most once per second.

The available themes are `auto`, `dark-terminal`, `light-terminal`,
`cherry-blossom`, `flashbang`, `midnight` and `graphite`. The [settings table](src/settings.rs)
defines all exposed options. Command-line flags override startup preferences.

In Auto and the two terminal themes, graphical text, menus, the status bar
and Git marks follow the terminal's background and 16 ANSI colours. The
editor reads them again on focus return. Missing replies use CMeDit's
fallback colours. The four named themes keep their own RGB palettes.

- Config and history use `$XDG_CONFIG_HOME/cmedit` or
  `~/.config/cmedit`. The settings file is named `config`.
- Draft journals and session snapshots use `$XDG_CACHE_HOME/cmedit` or
  `~/.cache/cmedit`. They may contain plaintext. Recovery is best effort.
  The first checkpoint waits about two seconds. A sudden crash can lose
  edits made since the last checkpoint. Saving a recovered draft asks
  before overwriting a file that changed on disk. As in earlier versions, a
  draft containing a NUL character is not recovered. One can arrive by
  paste or in a file whose first NUL comes after 8 KiB.
- During a clean session restore, **As You Left Them** opens snapshots
  as unsaved edits. Ctrl+S writes over the disk version you reviewed.
  Another change on disk triggers a fresh confirmation.
- `--no-journal` disables recovery and snapshot writes. File paths, search
  history and reading positions can still be saved. It is not a private mode.
- Copy and paste use an internal mirror and available desktop helpers
  (`wl-copy`/`wl-paste`, `xclip`, `xsel`, `pbcopy`/`pbpaste`) or the Windows
  Unicode clipboard. Copy can fall back to OSC 52 for up to 64 KiB. Paste
  never queries the terminal for clipboard contents.
  If a large Cut cannot fit in the clipboard, the selection and previous
  clipboard stay intact. Bracketed paste accepts up to 32 MiB. An allocation
  failure while receiving a paste discards the rest through its terminator.
- Text IO expects UTF-8. A UTF-8 BOM and LF, CRLF or CR conventions are
  tracked. Mixed line endings can be normalised on save. UTF-8 is decoded
  in bounded chunks. Large files and selected rich formats load in a
  cancellable worker. The default sparse, read-only pager handles text
  above 100 MiB. It can also open smaller text when the editable buffer
  would exceed a small Linux address-space limit. With paging disabled,
  the editor reports the failed open. A CSV that fits as text but cannot
  fit its table index remains editable as text.
- A recovery draft is read in blocks, including its literal line breaks.
  If it cannot fit, the editor keeps the journal on disk for a later
  recovery attempt. A large selection can be replaced even when it exceeds
  Find's 1 MiB limit. Replacement text over 1 MiB is used for one command.

## Verification

`make test`, `make test-full`, `make lint`, `make pty`, `make soak` and
`make soak-long` run local checks. PTY tests require Python 3 on POSIX.
`make formats` and `make images` also use Pillow for disposable fixtures.
`make fuzz` runs three fuzzers built with overflow checks and debug
assertions. `make format-fuzz` mutates document, font, archive, image, RTF
and terminal files, including decompressed PDF streams. It reports each
panic location and keeps reproducers in `target/fuzz`. `make editor-fuzz`
feeds seeded key, mouse, paste and resize sessions through the editor,
including picture editing. It replays every frame on the integrated VT and
compares it with a full redraw. `make text-fuzz` generates regex, syntax,
CSV, formula, config, session, journal and terminal-sequence inputs. Set
`FUZZ_COUNT`, `EDITOR_FUZZ_COUNT` or `TEXT_FUZZ_COUNT` for longer runs.
`make windows-check` checks the preinstalled `x86_64-pc-windows-gnu` Rust
target. The release executable also linked with MinGW-w64 on Linux.
Native Windows execution remains unverified.
`make pty-desktop` checks the window title, notifications, scrollback, PDF page
keys, host splits and Yarn Plug'n'Play linting against stand-ins for tmux and
Yarn. ESLint 9 from a real Yarn 4.5 workspace was run once by hand. Splits in
real tmux, zellij, WezTerm, kitty and Windows Terminal have not been tried.

The [artwork and fonts](assets/README.md) are embedded, so builds need
neither the Haskell checkout nor installed fonts. `make check-artwork`
compares the bundle, filename mapping and rasterisation with the reference.
The nine CMeDit faces are built from [`fontgen/`](fontgen/README.md), which
has diverged from the reference's generator. `make check-joins` checks every
flat stroke end of every glyph in Mono, Mono Italic, Sans, Fine and Fine
Italic, Regular and Bold, and reports any end left partly inside the stroke
it joins (a spur or a notch). Its fixes include Fine's 2, 4, 7, Z, z, Σ, Ω,
ð, Ł and ẞ; √, ♪, ♫, ♂, ∟ and ↵; Mono's Bold digits, slab serifs, Y, z,
fractions and Greek. The same pass found that Fine Italic's accented
letters used Mono's mark zones and pens, that Latvian ģ ķ ļ ņ ŗ took a
cedilla hook instead of a comma, and that ď's caron touched its stem.
Deliberate overlaps (the overshoot where an arch springs from a stem) are
listed in the checker with their reasons. `make check-fonts` rebuilds the
faces byte for byte and compares them with `assets/`; `make fonts`
replaces them. The joins were also inspected on rendered sheets in both
weights. No terminal or GUI screenshot comparison of the new faces has
been made beyond the test suite.
`make terminal-artwork` uses real Kitty and Ghostty windows on a private
Xvfb display to check folder icons, header zoom, dragging both scrollbars across
text and table views, folder scrolling, Git hover tips,
resizing, mixed-script scrolling and editing, font zoom, palette layering, mouse input, and PDF and Word
pages under menus. It requires Git, xdotool,
Pillow and util-linux `script`. Set `KITTY`
or `GHOSTTY` to an executable path if needed. Run
`python3 -B tools/terminal_artwork.py --only ghostty --output target/shots`
to capture one set of windows. Add `--mouse-cycles 25` to exercise
repeated switches between editing a picture, opening a menu, starting a
new document and using Find. This has been exercised on Linux with
Kitty 0.41.1 and Ghostty 1.3.1. Different terminal fonts, palettes and
scaling can still change the appearance.

`make terminal-sixel` runs the folder checks in a private XTerm with
VT340 emulation and 256 colour registers. It checks dropdown edges,
focus, cut and cancel, switching to Details, and scrolling away and
back. `make parity-sixel` compares the encoded bytes with Haskell.
`make terminal-sizes` repeats the folder checks in Kitty, Ghostty and
XTerm at 9 through 13 points. It also runs the mixed-script scroll,
click and save test on both Kitty graphics hosts. To select one terminal,
run `python3 -B tools/terminal_artwork.py --font-sweep --only kitty`.

On POSIX terminals, a resize wakes the input loop through the same
nonblocking socket as graphical workers. The periodic check still covers
hosts without that signal. Tests resize between pieces of a mouse or
keyboard report, during graphics mode and while a shell is open.
`make reader-bench` measures startup, paging and reflow on four document
formats in a Linux PTY and verifies the exported paragraphs first.

To measure folder browsing on Linux, build both editors and run
`python3 -B tools/folder_bench.py --runs 5 --output target/folders.json`.
Add `--baseline /path/to/previous/cmedit` to compare a previous Rust
build. The test opens 100 directories in a 120×40 PTY and measures
60 selection changes after six warm-up keys. It acknowledges Kitty
graphics and compression. Timings end at the terminal frame boundary
and exclude the terminal emulator's display time.

### Original Haskell assertions

Rust runs **all 10,412 assertions** from the pinned Linux reference suite,
including the generated Word corpus. **10,412 pass (100%).**
The [module report](docs/parity/results.md) links each of the 45
Haskell modules to its original IDs. A generated loop can contribute many
IDs, including 884 literal-search cases. A single assertion may also check
hundreds of inputs. The pass rate measures this suite.

Run `make test-original` to write `target/original.tsv` with each ID, label,
Rust source location, result and diagnostic. The normal Cargo suite runs the
same checks offline. It rejects a new difference, a changed diagnostic or
an unexpected pass. `make test-original-strict` requires a pass for
every ID. The [exception list](tests/original/known.tsv) is empty.

The most recent Linux checks included the pinned Haskell fixtures, PNG
and JPEG comparisons, picture and folder interactions in Kitty and
Ghostty, and private X11 and Wayland displays.
The [verification notes](docs/parity/README.md#recent-changes-and-remaining-differences)
explain the test adaptations and separate replay results. Windows has a cross-build check. Native Windows
and macOS runs are still outstanding.

Run `python3 -B tools/original_summary.py --check` to verify the published
totals after a Linux run. `make audit-original` also rebuilds the reference
suite from the pinned Git commit, checks generated fixtures byte for byte
and compares every ID and label. Open `target/original.html` after the
audit to search results, diagnostics and both sets of source locations.
See the [test notes](tests/original/README.md) for requirements and
known limitations.

### Comparison with the reference

With the reference checkout beside this one and its GHC boot libraries
available, use `make verify` to include the cross-language and upstream PTY
checks. Set `REFERENCE=/path/to/cmedit` to change its location. Use
`make parity-extended` for the larger differential runs. `make parity-width`
compares all Unicode scalars and replays cursor, clipping and wrapping cases.
`make parity` also compares cursor movement, word wrap, indentation and scrolling
across different window sizes. `make parity-rtf` compares [formatted text
and layout](docs/parity/README.md#formatted-text). `make parity-csv` replays table edits. [Table comparison notes](docs/parity/README.md#table-replays)
explain the remaining short-row and quoting differences.
Run `make pty-terminal`, `make pty-folders`, `make pty-transfer`,
`make pty-picture` and `make pty-strips` to exercise each interactive area
separately. `make parity-retouch` checks final pixels for five retouch
operations against Haskell and replays each successful undo and redo.
The terminal suite includes nested picture placement and
fallback. `make pty` also checks narrow dialogs, theme preview, searching
the manual and saving a byte-identical Markdown copy. `make parity-about`
compares About animation cells with Haskell at seven widths. On Linux,
`make pty-transport` checks exact SVG bytes over all three transports, compares
text and PDF overlays and runs the eight original scenarios, including cleanup after SIGTERM.
PTY tests use
simulated terminal replies on a real PTY. Physical terminal checks are
still needed. `make pty-svg pty-pdf pty-docx`
runs the document scenarios.

The [session memory study](docs/benchmarks/session/README.md) tracks a
running editor across file opens, tab closes, Undo, Replace and terminal
resizes. Its [interactive comparison](docs/benchmarks/session/comparison.html)
separates resident memory from virtual address space and first opens
from repeated opens. On Linux with glibc, the editor asks for unused
heap pages back after a large tab closes, a large redo is discarded or
a large file list shrinks. Switching tabs keeps the document available.

Across [1,024 graphical opens](docs/benchmarks/session/README.md#what-happens-after-hundreds-of-opens)
in one editor per build, the highest anonymous memory sampled after a
close fell from 19.39 to 4.04 MiB compared with the PDF follow-up.
The final readings were similar at about 3.7 MiB. The same sequence
completed under a 64 MiB address-space limit, with peak resident memory
of 53.97 MiB. The editor came within 48 KiB of the address-space limit.

The Linux `make pty` checks include a terminal that ignores all probes.
Under a 40 MiB address-space limit the editor recovered a 12 MiB paste
after SIGTERM, saved it byte for byte and preserved a separate 48 MiB
draft that could not fit. The [archive stress test](docs/benchmarks/session/README.md#zip-listings-on-small-hosts)
checked 96 combinations of file and address-space limit. The earlier
build aborted on 70 allocation failures. The updated build opened 51
listings and reported insufficient memory in 45 cases. A second file
opened in all 96 updated processes.

On the session build, `make verify parity-extended` passed, including
934 tests in each of the debug and release suites, with 13 ignored in
each. The ZIP comparison matched 2,200,379 listing bytes across 509
archives. The CSV comparison stopped 252 of 10,032 sessions at the
known Undo difference where CMeDit restores the original short row.
The JPEG tests covered 141 files at four scales and raw output.
`make verify-rendering png-parity` passed, including 356 PNG files
on one and multiple cores. `make image-fuzz` ran 26,400 mutations.
`make fuzz FUZZ_START=5401` completed 105,600 format mutations, 200,000
editor steps and 40,000 text cases. The [session report](docs/benchmarks/session/README.md)
gives the remaining measurements and reference differences.
The limits apply to these Linux binaries and fixtures. The Windows check
is a cross-build check. Native Windows and macOS memory use remains untested.

The [PDF display study](docs/benchmarks/pdf/README.md) checks first-frame
pixels under a Linux 40 MiB address-space limit, opening time, editor
CPU, peak resident memory and a separate Poppler raster comparison.
The Noto Serif CJK regression is covered at 80×24, 96×30 and 120×40.
The two smaller views previously differed from the uncapped page and
the largest could abort while allocating a canvas. The tests include a real PTY
ignoring all probes, simulated Kitty and Sixel replies, selection and
zoom. The updated build completed 48 consecutive PDF opens and closes
under the limit.

On Linux with glibc, interactive sessions now keep the initial 128 KiB
mapping threshold unless the user sets arena, mapping, trim or top-pad
options. In the PDF follow-up's [six sessions per build](docs/benchmarks/pdf/README.md#memory-after-closing)
without a process limit, median RSS after 48 PDF closes fell from
28.4 to 12.1 MiB. Reopening took about 0.39 ms longer on average.
After a grayscale filter optimization, overall CPU per open and close
was similar. For fresh launches, the median per-file change in opening
time was under 1% on both one and four CPUs. A separate test using
60 distinct filenames finished at 12.34 MiB RSS after 1,020 closes.

The allocator follow-up passed `make`, `make test`, `make lint`,
`make windows-check` and `make pty-pdf pty-svg pty-picture pty-docx`.
The PDF target checks anonymous memory after repeatedly opening and
closing a large scan. Results depend on the installed fonts, viewport,
allocator and PDF.

The earlier format fuzz run used seeds 4801–5400 and completed 105,600
cases, including 15,000 PDF mutations.

The PDF regression test `page_and_body_clips_fit_the_layer_budget_at_zoom`
checks nested rectangular clips, fractional edges and a separately drawn
footer. A local eight-page PDF rendered without skips at 48, 60, 75, 90,
120 and 180 dpi. On a 151×36 PTY, page 1 showed no partial-picture warning
at page zooms of 100%, 125% and 156% or width zooms of 100% and 80%, both
with simulated Kitty replies and with all probes ignored. This check did
not cover physical terminals or arbitrary nonrectangular clips.

`make pty-jpeg` drives the large-photo viewer,
including a complete JPEG to PNG round trip. `make png-parity`, `make jpeg-parity`
and `make jxl-parity` compare decoded pixels. `make parity-inflate` checks
the shared DEFLATE decoder against Haskell, zlib and Rust's single-symbol
loop. The DEFLATE tests cover all match lengths, 32 KiB back-references,
truncation and output caps. [Linux measurements](docs/benchmarks/inflate.md)
cover raw and zlib throughput, peak memory and output capacity. They
exclude file I/O, PNG filtering and document layout.
See [image checks](docs/parity/images.md) for the optional fixture tools
and the [coverage map](docs/parity/README.md) for the larger raster,
layout and font comparisons.

`make gui-test` uses Xvfb, xdotool and Pillow with XCB to run a private
X11 session. `make gui-wayland` also needs Weston. Both use disposable
configuration and avoid sending keystrokes to the logged-in desktop.

`make verify-rendering` compares document rasters, font hints and layout
with the reference. See [rendering results](docs/parity/rendering.md) for
the extra tools and the comparison tolerances.

The [SVG follow-up](docs/benchmarks/svg/README.md) compares this
renderer with the previous measured build, `d716243`. All 80
four-font label tests met the visual threshold against both Firefox and
resvg, up from 62. Five previously blank grids now show their filtered
shapes. All 15,094 colour samples matched the expected RGBA values.
The [accuracy results](docs/benchmarks/svg/accuracy.md) include the
remaining differences with Firefox on nested text lengths, Rec. 2020,
linear Display P3 and missing filter references.

All 17 original SVG fixtures were within the Haskell limit. At 256 pixels
2,401 of 2,404 icon paths passed the direct Haskell check. Three paths
needed [independent lighting and font checks](docs/parity/rendering.md).
At the same size 1,948 of 1,971 distinct scorable icons passed against
both resvg and librsvg, unchanged from the previous release.

The same 35 standard exports matched the previous build's pixels.
On four CPUs the [SVG test](docs/benchmarks/svg/README.md#speed-on-the-standard-35-files)
showed median per-file speedups of 3.0× over resvg 0.45.1 and 7.4×
over librsvg 2.60.0, including PNG encoding. The [terminal runs](docs/benchmarks/svg/README.md#a-complete-terminal-picture)
cover Chafa 1.14.5 and timg 1.6.0. Seven SVGs with Noto CJK text used
a median of 79% less peak resident memory per file than the previous
build on a paced OpenSSH link. Display time there changed little.
With a 40 MiB address-space limit, 210 local and 210 OpenSSH opens
matched the standard drawings' uncapped frames. Peak editor RSS
reached 28.8 MiB locally and 28.7 MiB over SSH. In a separate 40 MiB
process, all 164 pages of the four-style Noto sweep matched the full
font reader. These are Linux tests, with no native Windows, macOS,
physical screen timing or live network measurements.

Run `make check-svg-fidelity` for offline validation with Python, Pillow
and NumPy. The [reproduction instructions](docs/benchmarks/svg/method.md)
cover physical core selection, disposable homes and checks of the actual
pictures sent through a PTY and over OpenSSH.

The SVG follow-up passed `make test`, `make lint`, `make windows-check`,
`make verify parity-extended`, `make verify-rendering` and
`make test-original`. The debug and release suites each passed 882
tests with 13 ignored by default. All 10,412 original assertions ran
and passed. The editor and both SVG adapters built byte-identically
offline from an empty Cargo cache. Replaying the 126 timed SVG inputs
on one to four CPUs matched all 504 PNG exports and their decoded
pixels. The Windows check is a cross-build. The PTYs used real processes
with simulated terminal replies. In the [40 MiB viewport check](tools/svg_fidelity/viewport.py),
127 lettering and filter cases matched uncapped RGBA frames. All
127 produced visible half-block rows with every probe ignored.
The shell integration
test needed a shorter private `TMPDIR` on this host because the
longer one put its Unix socket beyond the path limit.

The checked parser build completed 105,600 mutations starting at
seed 2,401, then another 20,400 SVG and 1,200 CFF mutations starting
at seed 3,001. The two runs included 43,800 SVG cases. These runs
check for crashes and assertion failures, separately from visual
quality. The folder suite also covers a refresh completing during a
drag. The listing now waits until release to avoid losing the drop.

The [earlier picture performance study](docs/benchmarks/pictures/README.md)
separates parsing and drawing SVG from exporting PNG and from displaying
a file on a terminal. It compares two versions of resvg, librsvg, Chafa,
timg and the Rust photo libraries. The [interactive results](docs/benchmarks/pictures/comparison.html)
include one-core and four-core tests, OpenSSH with and without stream
compression, and a record of resident memory after closing pictures.
Run `make check-picture-bench` to check the recorded data and generated
reports offline with Python, Pillow and NumPy. See
[how to reproduce the tests](docs/benchmarks/pictures/method.md).

The earlier picture release passed `make test`, `make lint`,
`make windows-check` and `make verify parity-extended`, including
the 60,000- and 600,000-operation soak tests. The debug and release
suites each passed 823 tests with 13 ignored by default. The SVG
PTYs checked editing, zoom, resize, ignored probes and a switch from
cells to graphics under a 64 MiB address-space limit. With a 40 MiB
process limit, 210 local opens and 210 one-core OpenSSH opens matched
complete, uncapped renders. The highest editor peak RSS was 29.2 MiB
locally and 29.0 MiB over SSH. With a 48 MiB limit two editors retained
10.9 and 11.4 MiB RSS after 100 opens and closes each.
OpenSSH ran over authenticated local pipes with 10 Mbit/s throughput
and 40 ms round-trip delay. Native Windows and macOS,
physical screen paint time and real network conditions remain untested.
The Windows check is a cross-build.

`make test-original verify-rendering png-parity jpeg-parity pty-jpeg`
passed its acceptance criteria. The original suite executed all 10,412
assertions. PNG checks matched 356 RGBA hashes on one and multiple
cores. The JPEG suite covered 141 files at four scales and raw output.
A 28 MP JPEG exercised full-resolution refinement, revert, tab switches
and the silent-terminal fallback. In this separate PTY check, the
initial fit peaked at 20 MiB. Zooming far enough to request all pixels
peaked at 134 MiB. The SVG limits above apply only to those drawings.
All 17 SVGs were within the Haskell visual limit. One of 2,404 icon
paths exceeded that limit because of lighting.
The [independent checks](docs/benchmarks/pictures/README.md#where-svg-still-differs)
show where colour, text and other effects still differ. The broader
audit also recorded two PDF raster differences from Poppler, a font
bounding box outside tolerance, two CFF advance discrepancies and
one skipped font.

The checked release builds completed `make image-fuzz` with 26,400
mutations and 4,021 standalone retries. The `make format-fuzz` run
starting at seed 601 covered 105,600 mutations, including 23,400 SVG
cases. Additional SVG runs covered 93,600 mutations of the 39 project
fixtures and icons, then 2,040 mutations of the 34 uncompressed
benchmark drawings. These runs include deliberately malformed inputs.
The release editor and both picture adapters built offline from an
empty Cargo cache and matched the measured binaries byte for byte.
Offline checks of all Cargo targets passed on Linux and when
cross-compiling for Windows GNU. Replaying all 35 drawings with
one, two, three and four available
cores matched all 140 PNG files and their decoded pixels.

`make format-bench` compares two Rust release builds with available
command-line tools on Linux. See the [file format report](docs/benchmarks/formats/README.md)
and [reproduction instructions](docs/benchmarks/formats/method.md#reproduce)
for the inputs, output checks and optional PTY and heap measurements.
The [interactive comparison](docs/benchmarks/formats/comparison.html)
shows elapsed time, CPU time, peak resident memory, retained document
memory and export sizes. Open the [CSV of medians](docs/benchmarks/formats/measurements.csv)
in table view to inspect individual results.

The earlier [image opening study](docs/benchmarks/opening/README.md) measures
JPEG and PNG decoding separately from launching a viewer. It checks
55 full-size JPEGs against Rust's `image` crate, including a build with
all default features, and compares first pictures with Chafa and timg
on real Linux PTYs with Kitty graphics and with all probes ignored.
Its [independent SVG checks](docs/benchmarks/opening/README.md#what-does-this-say-about-svg-maturity)
cover installed icons at 64 and 256 pixels, wallpapers and feature tests.
The newer picture study repeats these checks after the renderer changes.
External Rust decoders are built only in separate benchmark projects.

In the earlier four-core file format run, writing a 10.5 MP bitmap as PNG took 44 ms
and peaked at 44 MiB, down from 328 ms and 75 MiB at `b5f9d45`. Building
an editable 432,000-row CSV table fell from 244 ms to 74 ms and from
63 MiB to 39 MiB peak memory. These figures include process startup
and use warm files. ImageMagick produced a smaller PNG, and specialist
tools were faster on some images and curved SVG paths. On 3.1 million
short lines the smaller index saved 6.2 MiB of live heap. In the
[typing follow-up](docs/benchmarks/formats/measurements.md#typing-follow-up),
median latency rose by 11–12 microseconds per key on that file.

The earlier file format changes passed `make verify parity-extended` and
`make verify-rendering`. The debug and release builds each passed 764
tests, with 13 ignored in each default run. The separate original suite
passed all 10,412 assertions. Additional checks covered 38 DEFLATE streams,
356 PNGs, 141 JPEGs, 509 archive listings, 10,032 CSV and TSV files, and
mutations of images, documents, archives and text. Real Linux PTYs checked
a 28 MP JPEG with graphics replies and with every probe ignored, including
the half-block fallback. The [rendering checks](docs/benchmarks/formats/method.md#independent-checks-and-limitations)
record differences from resvg on four SVGs and Poppler on two PDF image
planes. The Windows check cross-compiles the targets. Native Windows
and macOS execution remain untested for these changes.

`make benchmarks` measures text, CSV, folder navigation, formatted reading
and graphical page loads. It also builds an offline chart. Run
`make picture-memory bench-workbook bench-wide` first to include picture
editing, formula conversion and the extremely wide CSV case. Set
`BENCH_DIR` to keep a separate set of results. `make image-bench` adds
decoder comparisons in the default directory. See the
[December editor measurements](docs/benchmarks/editor-c2e011d/README.md) and
[interactive comparison](docs/benchmarks/editor-c2e011d/comparison.html)
for the Haskell reference and earlier Rust results.
These comparisons require Linux and the reference checkout's optimized
`cmedit` binary. Use [`make jpeg-bench`](docs/benchmarks/jpeg.md#reproduce)
to compare two Rust builds directly with the reference photo. See the
[verification notes](docs/parity/README.md) and
[benchmark report](docs/benchmarks/README.md) for scope and reproduction.

## Project

The editor is a deterministic state machine with typed effects. The IO driver
applies effects between keys and repaints once per input batch. The renderer
uses ANSI/VT directly. The text buffer is a persistent UTF-8 AVL rope. Rust
handles parsing, drawing and document logic. A C shim owns the POSIX
terminal ABI. The native Linux window uses the original project's direct
Wayland and X11 protocol clients. OS-specific calls stay under `src/platform`.

This project is distributed under [GPL-3.0-only](LICENSE). Source-derived
Unicode tables, keyword lists, test cases and algorithms retain the original
project's licence. See the [third-party notices](NOTICES.md) for the VP8
and glyph tables. The Haskell source baseline is recorded in
[reference.txt](docs/parity/reference.txt).
