# The CMeDit Manual

This guide is built into CMeDit. Read it like any other document.
Use Ctrl+F to search for a key, a file format or the name of a setting.
F3 finds the next match. Shift+F3 goes back. Ctrl+W closes the manual.

The manual is read-only. Ctrl+Shift+S saves an ordinary Markdown copy.
Opening Help → Manual again returns to the same page while it is open.

## The basics

Type where you want text to appear. CMeDit is modeless. The arrow
keys move the cursor and Shift extends a selection. Click to move,
drag to select and double-click to select a word. Esc clears a selection.

F10 puts the keyboard in the menu bar. Use Left and Right to change
menus, Down to open one and Enter to choose. Esc returns to your work.
Alt plus the marked letter opens a menu directly. For example, Alt+F
opens File. An item can be absent when the current view cannot use it.

F1 opens the keyboard reference. Close is selected first. Press Tab,
then Enter, to open this guide. On smaller screens use Page Up, Page Down
or the mouse wheel to scroll the card. Ctrl+Shift+P opens the command palette.
You can also use Ctrl+P and type `>`. Start typing a command name to
narrow the list. This helps if your desktop intercepts a shortcut.

The last two rows show the document, messages, position and key hints.
Hints change with the focused view. Click a shortcut or its label to use
it. Groups of movement keys are reminders only.
A dot by a file means it has unsaved changes. Numbers in the position
readout start at 1. A tab or a wide character can occupy several cells.

## Working with files

- Ctrl+N creates an untitled document.
- Ctrl+O opens the file browser. Type a name to find it. Use Ctrl+L
  to enter a path, and a period to show or hide dot files.
- Ctrl+P finds a file by name. The list includes open files, recent
  paths and names found while walking the current workspace. Type a
  few letters from the path or filename. Matching letters are underlined.
  Use Up and Down to select a file. As more names arrive, the selection
  stays on that file while it remains in the displayed results.
- Ctrl+S saves the current file. Ctrl+Shift+S lets you choose a path.
- File → Save All writes eligible changed files with names.
- Ctrl+W closes a document. Ctrl+Q quits the editor. Both check for
  unsaved work and let you cancel.
- Ctrl+Tab lists the other open documents with the last one first.
  Press Ctrl+Tab again to cycle through them, type to filter, or press
  Enter to switch. Alt+1 through Alt+9 pick a tab.
  Alt+. moves forward and Alt+, moves back. Ctrl+PageDown and
  Ctrl+PageUp also move between files. Alt+0 returns to the last one.

Open a path a second time to return to its existing document. A path
that does not yet exist becomes a new file when you save it. For example,

```sh
cmedit +20 notes.txt
cmedit README.md src/main.rs
cmedit --readonly report.txt
cmedit .
```

Text files use UTF-8. A byte order mark (BOM), the line ending style and
the presence of a final newline are tracked separately from the text.
A new document normally gets a final newline. Existing files can keep
their missing final newline. Mixed line endings can be normalised on save.
The View menu lets you change the line endings and the UTF-8 BOM.

If another program changes a file, check the status line. Clean files
can reload automatically. File → Revert reads a file again. If a save
would overwrite a changed or existing file, check the name and choose
carefully. Use Save As to keep both versions.

## Crash recovery and sessions

CMeDit keeps its settings and session data apart from your files. On Linux it uses
`$XDG_CONFIG_HOME/cmedit` and `$XDG_CACHE_HOME/cmedit`. With the
usual defaults these are under `~/.config` and `~/.cache`.

A journal stores text drafts as you work. After an unexpected exit you
may be offered unsaved text on startup. Check the file on disk before
saving recovered work, especially if it has been edited elsewhere.
If a draft cannot fit in the available address space, CMeDit leaves its
journal on disk so you can try again with more memory.
The first checkpoint takes about two seconds. A crash can lose recent
edits. Image edits have no text journal. Export them as you go.

Use `cmedit --restore` to reopen the previous workspace. You can
also enable `restore-session` to restore when starting without paths.
A clean exit can keep snapshots of eligible text files. When a file
has changed since the last session, you can choose the latest version
or the snapshot as you left it. Restoring a snapshot leaves the file on
disk alone until you save. Ctrl+S replaces the version you reviewed.
If the file changes again, the editor asks before replacing it. Crash
recovery also asks before overwriting a file changed since the draft.

Journals and snapshots can contain file contents. Disable these writes
with `journal = off` or `--no-journal` when appropriate. Recent paths,
search history and reading positions can still be stored.

## Editing

The basic commands work on selections. With no selection, Copy takes the
current line. Cut also works on a whole line. On the last line of a
multiline document, a whole-line cut copies it and moves to the beginning
without removing it. Use Ctrl+Shift+K to delete that line.

    Ctrl+Z           Undo
    Ctrl+Y           Redo
    Ctrl+X           Cut
    Ctrl+C           Copy
    Ctrl+V           Paste
    Ctrl+A           Select all
    Ctrl+D           Duplicate line or selected lines
    Ctrl+Shift+K     Delete line or selected lines
    Alt+Up/Down      Move lines
    Alt+J            Join lines
    Ctrl+/           Toggle a comment where supported
    Ctrl+Space       Complete a word
    Insert           Switch insert and overwrite

Use Home and End for the current line, Ctrl+Home and Ctrl+End for the
document, and Ctrl+Left or Ctrl+Right for words. Use Shift with movement
keys to extend the selection. Tab inserts indentation according to your
settings. Select multiple lines to indent together. Shift+Tab unindents.

Press Ctrl+Space to complete the current word. A unique match is
inserted immediately. With several matches, keep typing to narrow the
list, use the arrows or repeat Ctrl+Space to cycle, and accept with
Tab, Enter or a click. The wheel scrolls the list. Escape dismisses it.
The search starts near the caret and can include other open text files.

Right-click selected text or press Shift+F10 to see Cut, Copy and Paste.
This also works when the selection contains a link. Read-only text
offers Copy. Without a selection, right-click the caret to offer Paste
when the clipboard contains text. An ordinary right-click elsewhere
moves the caret, or opens a link if you click one.

CMeDit keeps an internal clipboard. It can also use available desktop
helpers. Copying can fall back to the terminal's OSC 52 on supported
terminals. Pasting never asks a remote terminal to reveal its clipboard.
Use your terminal's own paste shortcut when working over SSH.
Bracketed paste accepts up to 32 MiB. CMeDit reports when it inserts
only the first part. If it runs out of room while receiving a paste, it
discards that paste and keeps your selection. Open and Save As reject
path pastes that would exceed 128 KiB.

Edit → Filter Selection Through Command runs a shell command with the
selected text as input. If there is no selection it uses the document.
Successful UTF-8 output becomes one undo step. A failed command or an
edit made while the command ran leaves your current text in place.
Only run commands you trust.

## Find and replace

Ctrl+F finds text. Ctrl+R opens Replace. The in-file search is literal.
Paste a multiline search term or replacement to work across lines.
Tab moves between fields, checkboxes and buttons. Space toggles a
focused checkbox. You can choose case-sensitive and whole-word matches.

Use Up and Down at the ends of a search field to recall earlier terms.
F3 repeats the last search and Shift+F3 goes in reverse. In a read-only
document you can find and copy text without changing it.
Find accepts up to 1 MiB of text. You can still use Replace on a larger
selection. The previous Find term stays available for F3. A replacement
over 1 MiB is used once and left out of the next dialog.

## Find and replace in files

Press F4 or Ctrl+Shift+F to search the workspace. F6 or Ctrl+Shift+H
opens the replacement panel. Use Tab to move between fields. Enter
starts a search or opens the selected match. F7 returns to results.
F11 visits the next result. Shift+F11 goes to the previous one.

    Alt+C            Match case
    Alt+W            Match whole words
    Alt+X            Use regular expressions
    Alt+D            Search inside documents
    Alt+H            Show or hide the replacement field
    Ctrl+Enter       Stage replacements in the selected text file
    Alt+R            Stage replacements in the replacement panel

The search starts at the open workspace. With no workspace, it uses
the active file's folder or the working directory. F7 restores the
previous results, including their original root. F4 or F6 can change
that root. Run the search again after changing its scope.

In Files, enter patterns separated by commas or newlines. Use `*.py`
for file names anywhere, `src/**/test?.py` for a path at any depth
under src, and `!**/generated.py` to remove generated.py. Matching
ignores case. An Excl pattern can also skip an entire directory by name.

The scan works line by line. Only files under the root are eligible.
The search can use current unsaved text for files open in the editor.
It skips binary files, large files on disk and selected directories such
as build output. It has limits on traversal, matches and staged files.
Check the result counts and warnings before assuming a search is complete.

Alt+D or the [Doc] button includes PDF, DOCX, RTF, ODT, EPUB, XLSX
and ODS files up to 64 MiB. These readers take extra time, so the option
starts off. Page, chapter, paragraph and cell labels identify each hit.
Press Enter on a hit to select the text in reading view or move to the
matching cell on its sheet. F3 and Shift+F3 continue a literal search
across pages and chapters. A spreadsheet cell is searched separately,
even if it contains a line break. Search never joins two cells together.

Workspace replacement skips these documents and reports how many were
left alone. It asks before staging more than ten text files. Up to fifty
files open as changed buffers. Review the edits and save when satisfied.

Above fifty eligible files, Write to Disk saves closed files directly.
Those writes cannot be undone. An open tab keeps its changes unsaved
and supports Undo. If another program changes a file, a conflict can
leave earlier files saved. Read the result before repeating the search.

## Navigation and diagnostics

Ctrl+G takes a line number. Ctrl+] moves to a matching bracket where
available. Alt+Left and Alt+Right move through navigation history.
F2 toggles a bookmark in a text document. Shift+F2 and Ctrl+F2 move
between bookmarks. In a reader, a bookmark records a reading position.

Press F12 on an identifier or Ctrl+click it to look for its declaration.
Supported languages include Python, JavaScript, TypeScript, SQL, Haskell,
shell, Ruby, Go, PHP and Rust. Declaration matching is heuristic.
Open files contribute their current edits. The disk scan uses the open
workspace, or the active file's directory when there is no workspace.
Use Home and End to move to the first or last result, type to filter,
then press Enter to jump. Alt+Left returns to the previous location.
Repeat F12 if the destination changed while the results were open.
Ctrl+click a web address to open it with the desktop browser.

F8 moves to the next diagnostic. Shift+F8 moves back. The editor can run
Ruff, Flake8, ESLint, Stylelint, Pyright and ShellCheck when installed.
Pyright is opt-in and runs on save. Configure the individual tools in
Settings. `lint = off` disables external checking. Project configuration
and plugins can affect installed tools. Enable `lint-local` only for
workspaces you trust. It covers `node_modules/.bin` and Yarn Plug'n'Play. When lint is enabled, Settings can query the
version of installed PATH tools outside the workspace.

## The file explorer

Ctrl+B opens or focuses the explorer. Open a directory as a workspace
with File → Open Folder or from the command line. Use the arrows to
walk the tree and Enter to open an item. F2 puts the cursor at the end
of the name. Type to append or use Ctrl+A to replace the name. Insert
creates an entry. Delete asks for confirmation with Cancel selected.
Deleting a directory removes everything in it.
The context menu lists the actions available for the current item.

## The folder view

On a graphical terminal or in the native window, opening a directory
can also display its contents as a document. The explorer and the folder
view share a selection. Set `folder-view = off` to prefer the explorer.

- Ctrl+1 selects the icon grid. Ctrl+2 selects the details list.
- When more rows are available, drag the scrollbar on the right,
  click its track to jump or use the mouse wheel. The selection stays
  in view. Files you marked with Ctrl+click stay marked.
- Alt+S cycles the sort order. Alt+Shift+S reverses it. Details headers
  also select a sort. Folders can be kept first in either direction.
- Type a name to select it. Use Ctrl+L to enter a path, Tab to complete
  it and F5 to refresh.
- Press / or Ctrl+F to search file paths in this folder and below.
  The grid or list shows up to 256 hits in relevance order. Check the
  parent folder to tell identically named files apart. The scan skips
  hidden directories and common build trees, and stops at 50,000 files.
- Ctrl+X, Ctrl+C and Ctrl+V act on text while the search field has focus.
  Press Tab or Down to work with the files, Enter to open, or Esc to
  return to the unfiltered listing. F2 renames a hit in its own folder.
- Alt+Left and Alt+Right move through folder history.
- Space opens Quick Look. Step with arrow keys or the wheel. PageUp
  and PageDown turn PDF pages. Enter opens the item. Esc closes the
  preview and keeps existing marks.
- F2 selects a file's stem for renaming. Insert begins a new file.
  Ctrl+Shift+N can create a directory. Enter or Tab commits a name.
  Esc cancels. An occupied name leaves the field open.
- Ctrl+click marks multiple entries. Ctrl+X, Ctrl+C and Ctrl+V move
  or copy them. Check the collision choices before continuing. Esc
  cancels an active transfer. Replacing a folder removes its previous
  contents. Choose Keep Both to preserve them under separate names.

In a Git repository, pause over a tile or a row to see what its badge
means. You can also select a file with the arrow keys to read its Git
status at the bottom of the screen.

- U means untracked. Git has not started tracking this item.
- M means modified. Some changes have not been staged for commit.
- A means staged. The staged changes are ready for the next commit.
- ! means a merge conflict needs resolving.
- A dot on a folder signals changes inside it. The browser dims
  Git-ignored items and items you cut for pasting.

To hide Git badges and stop status checks, turn off Folder Git badges
in Settings (`Ctrl+,`) or set `folder-git = off`. Set
`folder-font = terminal` to use terminal labels and menus.

Right-click a directory to start a shell there. View → Follow Terminal
Folder follows local shell directory reports for the current session.
Use `folder-follow-terminal = on` to enable it on later starts.

With a compatible Kitty terminal you may see Download to This Computer
and Upload Here. These transfer files through the terminal, including
over SSH. Review the destination and the permission prompt. Moving or
copying within the editor's filesystem is a separate operation.

## Views and themes

Alt+Z toggles word wrap. Alt+L toggles line numbers. Use View to show
whitespace markers or to choose a theme. The theme picker previews each
choice. Enter applies it for this session. Esc or Cancel restores the
previous theme. Save the theme in Settings to keep it on the next start.

Auto follows the terminal background when the terminal reports it.
Dark Terminal and Light Terminal use the terminal's own background.
Cherry Blossom, Flashbang, Midnight and Graphite paint their own colours.

View → Full Graphics Mode draws graphical text on supported Kitty
terminals. Ctrl+= enlarges text, Ctrl+- reduces it and Ctrl+0 resets it.
Unsupported rows fall back to cells. The built-in fonts work offline.
Select a family with `--text-font "Family Name"`.

Prose View uses measured proportional text in a native window or in
graphical text mode. Markdown preview hides formatting delimiters away
from the cursor line. Move onto the line to edit the original syntax.
Set `prose-live-preview = off` to keep delimiters visible. Very long
lines or unsupported characters can cause a fallback to ordinary text.

## CSV tables

CSV and TSV files can open as a grid. Alt+T switches between the table
and its source. Quoted separators, doubled quotes, ragged records and
embedded line breaks are supported. A record can span several lines.

    Arrow keys       Move one cell
    Shift+arrows     Select a rectangle
    Tab, Shift+Tab   Move forward or back
    Enter, F2        Edit an existing field
    Type             Replace a field
    Esc              Cancel a cell edit
    Delete           Clear the selected cells
    Alt+Up/Down      Insert a row above or below
    Ctrl+Delete      Delete a row
    Alt+Shift+Left   Insert a column on the left
    Alt+Shift+Right  Insert a column on the right
    Alt+Backspace    Delete a column
    Alt+S            Sort by the current column

Use View → Freeze Header Row to keep the first row visible. Drag column
boundaries to change the width or double-click to fit. Tall rows show
a plus sign beside their last visible line. Drag it to expand the row
or double-click to toggle. Shift+wheel moves across columns.

Ctrl+F searches cell values and highlights matching cells. Repeated
matches in the same field count once. F3 steps to the next matching cell.
In large tables the editor skips the live count to keep typing responsive.

Copy a rectangle to move several fields
at once. Inspect the source with Alt+T if the file uses unusual quoting.
Edits update the source immediately. Enter or Tab records one undo
step for the field. Escape restores the original row, including its
length if you started typing beyond its last field.

Sorting is stable. Use Alt+S again to reverse the order. Blanks stay
last and the cursor follows the row. A column containing only dates,
times, timestamps, money, percentages or numbers sorts by value.
The editor checks the whole column to resolve ambiguous dates, preferring
day/month/year when both orders fit. Mixed formats use a number and
text comparison.

## Reading documents

A formatted view is read-only. For PDFs and office documents,
Ctrl+Shift+S exports text or a sheet to a new file. Check the proposed
name and extension. Use Ctrl+F
to find text where supported. Use [ and ] to step between pages, chapters
or sheets, or p and n for pages and chapters, and Ctrl+G to jump to a number.

### Large text files

An input over 100 MiB normally opens in a read-only paged viewer.
It reads a window of lines around your position. Space and ] page down,
[ pages up. Ctrl+Home and Ctrl+End go to the beginning and end.
Very long lines and copying are limited. Use a smaller working copy
for editing and full-text search.

On Linux, the viewer can also open a smaller text file if the process
has a tight address-space limit. Turn off Large-file paging in Settings
to get an error instead. If a CSV fits as text but its table index is
too large, you can still edit and save the text.

### RTF documents

Alt+T switches between the formatted reader and editable markup. Preview
unsaved edits as often as you like. Ctrl+Z and Ctrl+Y update the preview
from the source. Save, Save As and Save All write the markup, including
pictures and other groups the reader hides. Use `+LINE` when opening an
RTF file to go straight to a source line.

Use Up and Down to scroll a line, Space or Page Down for a screen, and
Home or End to reach the top or bottom. Scrolling keeps the selection.
Drag or use Shift with the movement keys to select. Double-click a
word or triple-click a displayed line. Ctrl+A selects the whole view.
Ctrl+C copies the displayed lines without alignment padding. Esc clears
the selection. Changing the text width or tab size also clears it.
Use `--convert` to export paragraphs without the display's soft breaks.

### OpenDocument text and EPUB books

The same scrolling and selection controls apply here. OpenDocument
uses the automatic styles in the document. Paragraphs have a blank
line between them. Lists and table rows use tighter spacing.

In a book, use n or ] for the next chapter. Press p or [ to return to
the start of the current chapter, then again to reach the previous one.
Ctrl+G jumps by chapter number. Scrolling, dragging and Ctrl+A can cross
chapter boundaries. Find and workspace search keep the chapter number.
When a chapter could not be read, the opening message shows how many
were skipped. Ctrl+Shift+S exports the readable chapters in order.

### Reading PDFs and Word documents

Alt+T switches between laid-out pages and reflowed text. With automatic
view selection, a pixel display can show pages. Word documents can open
in reflow when scripts or layout require it. Word pagination can continue
in the background. A request for a later page can wait for layout.

Word's reflowed view uses the same scrolling, selection and copying
controls as the RTF reader. It represents numbered lists with bullets.
Use page view for the actual numbering and full table layout.
Ctrl+Shift+S exports paragraphs without screen wrapping.

Press A to cycle through ASCII, coloured blocks and pixels where supported.
The page position and scale remain the same when the display mode changes.
Press W in page view to alternate between a single fitted page and a
continuous column fitted to the width. Use + and - to zoom, 0 to reset,
or drag a rectangle around a detail. Press S to switch to text selection.
Drag to select, then Ctrl+C to copy. Ctrl+F searches the reading view.
Extracted reading order and page layout can differ from the original.

### Archives, workbooks and e-books

ZIP archives show a read-only tree. Each folder shows the number and
total size of files below it. Modified dates come from the archive,
and unusual compression methods and encrypted entries have notes.
Use Ctrl+F to find a member or Ctrl+Shift+S to save the listing as text.

The reader can recover some Office and EPUB files with missing ZIP
checksums, and PDF page text with a missing integrity check. A warning
means the data is unverified. Check the original before relying on a
conversion.

Office and EPUB files can
be read as formatted text, chapters or worksheets. Where available,
Alt+T shows the archive listing. Word documents use View → Archive
Contents for the listing because Alt+T switches their reading view.

In XLSX and ODS workbooks, [ and ] switch sheets. Ctrl+G jumps by sheet
number. Each sheet remembers its selection, scroll position and column
and row sizes while the workbook is open. Ctrl+Shift+S exports the
displayed cells of the current sheet as CSV.

The reader keeps answers saved by the spreadsheet. For cells missing
answers it can calculate arithmetic, ranges and common functions such
as SUM, IF, COUNTIF, INDEX and VLOOKUP, including across sheets.
The opening message reports how many answers it computed and how many
it left blank. A circular reference displays #CYCLE!. Unknown functions
and formulas beyond the work limits remain blank. Excel number formats
are not applied. ODS uses the displayed text when available.
Conversion writes these counts to standard error, keeping the CSV clean.

## Viewing images

PNG, JPEG, JPEG XL, WebP, GIF, BMP and Netpbm are supported. Use 0 to fit,
W to fit width and 1 for actual size. Use + and - to zoom, arrows to pan
and A to change display modes. Kitty and sixel graphics require terminal
support. Colour half-blocks and ASCII work on a cell display.

Kitty graphics can use local shared memory on Linux or temporary files
on other platforms after a successful probe. Remote sessions can use
compressed inline images. Run with `--stats-on-exit` to see the last
transport and how many bytes the editor sent through the terminal.

A large JPEG can open with a smaller preview. Zooming into it requests
a more detailed decode. Wait for refinement before judging an image.
Choose a drawing tool to start annotating during refinement. The drawing
and undo history follow the new scale. Export waits for the finest
supported scale. Esc cancels a pending request.
Very large photographs can remain reduced. Check the status bar before
exporting. GIF playback pauses while editing. Animated WebP and JPEG XL
display their first frame.

If opening a PNG or JPEG shows an integrity warning, the displayed
picture may be incomplete. Save a copy under a new name. The editor
blocks replacement of the original from recovered pixels.

### SVG pictures

Alt+T switches between a picture and its SVG source. Edit a UTF-8 SVG
and return to the picture to see it rendered again. SVGZ and UTF-16 SVG
open read-only. The static renderer does not run scripts or download
resources. A source view can be useful when an effect is unsupported.

## Editing images

Press E on a pixel display to enter picture editing. Drag the floating
tools by their title. Tab switches the layout. Press E to leave.

    P, M             Pen and marker
    L, A             Line and arrow
    R, O             Rectangle and oval
    T, N             Text and numbered marker
    V, D             Move and erase
    F, C             Fill and colour
    B, I             Blur and pixelate
    S, H             Clone and heal
    X                Crop and straighten

Place text with a click. Enter finishes the label. Ctrl+click reopens
it. Click the active Text or Number tool again for its properties: the
font, size and outline of text, or the next number and a digit outline
for badges. Use the wheel or brackets for brush size and Ctrl+wheel to zoom.
Alt+click sets the source for a clone or heal. A crosshair marks the
source. Drag to preview the copied texture. Heal fits the copied colours
to their surroundings on release. Backspace clears the source so Heal
looks for matching texture nearby. With automatic healing, the coloured
mask shows the brush coverage until the job finishes.

For a crop, drag a frame and turn it outside a corner.
Enter applies the change and Esc cancels. Right-click for transformations.

Ctrl+Z and Ctrl+Y step through picture edits. Ctrl+C copies a PNG when
an image clipboard is available. Ctrl+Shift+S exports PNG or JPEG.
Check the destination before replacing the original. JPEG is lossy.
Exports flatten drawings and omit original metadata. The open tab keeps
its layers and history until closed. Picture edits have no crash journal.

## The terminal panel

File → Open Terminal Panel starts a shell. Ctrl plus the backtick key
moves focus between the panel and the editor. Choose a different key in
Settings if your terminal intercepts this one. On older terminals
Ctrl+Space and Ctrl+backtick can send the same byte. In that case Ctrl+Space
switches focus while the panel is visible and completes words otherwise.

- Ctrl+Shift+backtick creates another terminal on supported keyboards.
- Drag the header to resize. Use its buttons to hide, maximise or close.
- Ctrl+PageUp and Ctrl+PageDown switch when there are several terminals.
- Shift+PageUp and Shift+PageDown move through terminal history.
- Select with the mouse. Ctrl+C copies selected text. With no selection
  it reaches the program as an interrupt. Hold Shift to select when the
  program uses the mouse.
- F10 opens the menu at a prompt. A full-screen program can use F10
  itself. Shift+F10 opens the panel header menu.
- F9 opens Terminal Activity from the editor. Shift+F9 works from the
  panel too. Plain F9 goes to the program when the panel has focus.

Programs in the panel can display direct Kitty images and sixel pictures
on supported terminals. A menu can temporarily replace the pictures
with coloured text cells. File and shared memory requests from child
programs are declined. The native window does not advertise panel images.

### Terminal Activity

Use Ctrl+F to search this live report and Ctrl+Shift+S to save a Markdown
copy. It keeps the cursor on the same command as the list changes. The
report includes recently closed terminals. Their command lines remain
available to copy after their scrollback is gone.

- Enter jumps to a command's output when the shell reported its location.
- `c` copies the entire command line, including any part cut off on screen.
- `r` reruns a verified command at an empty prompt. Check an estimated or
  unverified line before pressing Enter.
- `k` interrupts the command running in that terminal. `K` asks before
  forcing it to stop. Cancel is the default.
- `e` opens command history as an editable CSV table. Save or close an
  edited table before requesting a fresh one. Save As gives the table
  a file name and enables ordinary file recovery for subsequent edits.

The process tree and resource readings use Linux process samples. Very
short commands can appear with a duration and exit status alone. The
figures for an SSH command describe the local client.

### The terminal and your documents

Inside the panel, run `cmedit +18 src/main.rs` to open a file in the
surrounding editor. Use `cmedit --wait notes.txt` to return to the
command when the tab closes. The shell's EDITOR and VISUAL use this
workflow. Use `--nested` to start a separate instance.

```sh
printf 'item,count\napples,2\n' | cmedit -
```

Bash, Zsh and fish integration can record command boundaries, results
and working directories. Use the Terminal menu to find output, open a
selection or the whole scrollback in a new document, send selected text
or collect diagnostics. Open Terminal Here (Host Split) asks tmux, zellij,
WezTerm, kitty or Windows Terminal for a pane in the same folder.
With the window in the background, a long command, search or load posts
a desktop notification when it ends, if your terminal supports them.
Rerun on Save can repeat a recognised command after a save. Enable it
only for a command you intend to run again.

## Converting from the command line

Redirect output to convert a document to text. Use `--convert` to do so
even when output is a terminal. Workbook sheet numbers start at 1.
A number past the end selects the last sheet. The converter writes
the CSV without an extra final line break. Interactive Export As adds
a final line break and suggests a filename containing the sheet name.

```sh
cmedit report.docx > report.txt
cmedit --convert report.pdf > report.txt
cmedit --convert --sheet 2 budget.xlsx > budget.csv
```

## Configuration

Use File → Settings or Ctrl+, to open the settings page. Move with Up and
Down. Use Left and Right to cycle a value. Alt+Down opens a list.
Enter selects a list entry or saves the page. Esc closes a list or
cancels the page. You can also edit `~/.config/cmedit/config`.
Command-line options take precedence at startup. Here is a sample.

```ini
theme = auto
tab-width = 4
indent = spaces
auto-indent = on
line-numbers = on
word-wrap = off
whitespace = off
scrollbar-vertical = on
scrollbar-horizontal = on
trim-trailing-whitespace = off
final-newline = off
freeze-header = on
journal = on
auto-reload = on
restore-session = off
paged-view = on
folder-view = on
folder-font = fine
folder-git = on
folder-follow-terminal = off
folder-layout = grid
folder-sort = name
folder-sort-descending = off
folder-folders-first = on
text-render = terminal
text-font = builtin
prose-mode = off
prose-live-preview = on
svg-view = picture
pdf-view = auto
pdf-fit = page
pdf-drag = zoom
docx-view = auto
lint = on
lint-local = off
terminal-shell =
terminal-height = 30%
terminal-scrollback = 10000
terminal-integration = on
terminal-key = ctrl+`
terminal-notify-after = 10
```

An empty terminal-shell uses your shell. To choose a different shell,
use its full path, for example `terminal-shell = /bin/sh`.
Examples of terminal keys include Alt plus backtick,
`ctrl+shift+t`, `f12` and `shift+f5`. Notification time is in seconds.
Zero disables it.

Run `cmedit --help` for launch options. Use `--gui` on Linux for a
native window or start under a terminal for the cell interface.
