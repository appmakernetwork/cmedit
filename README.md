# CMeDit Rust

A working, experimental Rust port of Benjamin Marsh's modeless terminal text
editor. It runs beside CMeDit 0.17.0 under a separate name and keeps its own
settings, history, sessions and recovery files. Use a copy of important work
while evaluating it. The [coverage map](docs/parity/README.md) lists known
differences and remaining features.

## Run it

On Linux, use Rust and Cargo with edition 2024 support, a C compiler, `ar`
and Make. The tested toolchain is Rust 1.99.0 on x86-64 Linux. Cargo has no
third-party dependencies. The binary needs neither GHC nor a Haskell checkout.

```sh
cd ~/work/cmedit_rust
make
./cmedit-rs
./cmedit-rs +18 src/editor.rs
./cmedit-rs README.md Cargo.toml
./cmedit-rs --line-numbers --wrap .
./cmedit-rs --restore
./cmedit-rs --text-render=kitty src/main.rs
./cmedit-rs --help
```

`cargo run --release -- README.md` also works. Run the editor in a terminal.
When stdout is redirected, the program writes converted text. Use
`--convert` for explicit conversion and `--sheet N` for a one-based sheet.

```sh
./cmedit-rs --convert report.docx > report.txt
./cmedit-rs --convert --sheet 2 budget.xlsx > sheet2.csv
```

## A quick tour

Type to edit. Shift extends a selection. **Ctrl+S** saves and **Ctrl+Q**
quits, asking about unsaved changes. **F1** shows help and **F10** opens
the menu. Menus and the command palette offer alternatives when the terminal
intercepts a shortcut. Some modified keys require an extended keyboard
protocol.

| Task | Keys |
| --- | --- |
| New, open, save as, close | Ctrl+N, Ctrl+O, Ctrl+Shift+S, Ctrl+W |
| Open by name or run a command | Ctrl+P, or Ctrl+P then `>` for commands |
| Switch documents | Ctrl+Tab, Alt+, and Alt+., Alt+1 through Alt+9 |
| Navigate | Ctrl+G for line, Ctrl+] for matching bracket, Alt+Left/Right for history |
| Undo and redo | Ctrl+Z, Ctrl+Y |
| Cut, copy, paste, select all | Ctrl+X, Ctrl+C, Ctrl+V, Ctrl+A |
| Duplicate, move, join or delete lines | Ctrl+D, Alt+Up/Down, Alt+J, Ctrl+Shift+K |
| Comment or complete a word | Ctrl+/, Ctrl+Space |
| Find or replace in this document | Ctrl+F, Ctrl+R, F3, Shift+F3 |
| Find or replace across files | F4, F6, F7 for results, F11 or Shift+F11 to step |
| Look up a declaration | F12 or Ctrl+click an identifier |
| Open a web link | Ctrl+click or right-click an HTTP or HTTPS URL |
| Move through diagnostics | F8, Shift+F8 |
| Focus the terminal or return to the editor | Ctrl+backtick |
| New terminal, terminal activity | Ctrl+Shift+backtick, Shift+F9 |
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
`.` to toggle hidden entries. In the explorer, F2 renames, Insert creates
and Delete asks for confirmation. Right-click opens context actions.
Directory deletion is limited to empty directories. Copies and moves support
directories and offer conflict choices for occupied destinations. Escape
cancels a running transfer. Save All batches named writable text documents.

On a terminal reporting pixel graphics, opening a directory also offers a
grid of file thumbnails. Use `/` to search, Ctrl+L to go to a location,
Alt+Left and Alt+Right to go back and forward, and F5 to refresh. Ctrl+click
marks multiple items. Ctrl+X, Ctrl+C and Ctrl+V move or copy them. A right
click offers additional actions including opening a terminal in a directory.
Set `folder-view = off` to stay with the explorer.

When the terminal identifies as a supported Kitty version, the context menu
also offers **Download to This Computer** and **Upload Here**. These transfer
files through the terminal, including when the editor runs over SSH. Review
the paths and the terminal's permission prompt. This is a separate operation
from copying within the editor's filesystem.

**Search.** Local find supports multiline text, case sensitivity, whole
words and input history. In workspace search, Tab moves through the fields.
Alt+C toggles case matching, Alt+W whole words and Alt+X regular expressions.
Enter runs the search or opens a highlighted result. Alt+R in the replacement
panel stages changes. Review the changed buffers, then use Save or Save All.
The scan reads open-buffer snapshots and skips large disk files, hidden
directories, build output and directory symlinks. F12 uses declaration
patterns for Python, JavaScript/TypeScript, SQL, Haskell, shell, Ruby, Go,
PHP and Rust.

**Tables.** CSV and TSV open as a grid. Alt+T switches to the source.
Arrow keys move, Shift+arrows select a rectangle, typing replaces a cell
and Enter or F2 begins editing its current value. Escape cancels an edit.
Alt+Up/Down inserts a row, Ctrl+Delete removes one and Alt+S sorts by the
current column. Quoted commas, doubled quotes, embedded newlines and ragged
rows are supported. Cell edits immediately update the underlying text.

**Readers.** Use `[` and `]` to change pages, chapters or sheets, and
Ctrl+G to jump. Ctrl+Shift+S exports reader text or a sheet into a separate
file. Alt+T switches between a PDF's text and its approximate text-layout
thumbnail, between an office document and its ZIP listing where available,
or between formatted RTF and its editable markup. Save changed markup
before switching back. Image viewing supports PNG, JPEG, BMP, GIF first
frames and Netpbm. Use `0` to fit, `w` to fit width, `1` for actual size,
`+` and `-` to zoom, arrows to pan and `a` to change rendering modes.
Kitty and sixel require positive terminal replies. Colour half-blocks and
ASCII work without a graphics protocol.

### Picture editing

Press **E** in a Kitty or sixel picture view. Drag the floating tools by the
title or press **Tab** to switch to a single row. Press **E** again to return
to viewing. The following keys work while the canvas has focus.

| Task | Keys or gesture |
| --- | --- |
| Pen, marker, line, arrow, rectangle, oval | P, M, L, A, R, O |
| Text or numbered marker | T or N and click. Enter places text. Ctrl+click reopens a label. |
| Move, erase, fill, colour | V and drag, D and click, F, C |
| Size or zoom | Brackets or wheel for size, Ctrl+wheel for zoom |
| Blur or pixelate a rectangle | B or I and drag |
| Clone or heal a blemish | S or H. Alt+click sets the source. Backspace clears it for automatic healing. |
| Crop and straighten | X and drag, turn outside a corner, Enter to apply or Escape to cancel |
| Rotate, flip, resize, sample a colour | Right-click on the image |
| Undo, redo, copy PNG | Ctrl+Z, Ctrl+Y, Ctrl+C |

**Ctrl+Shift+S** exports PNG or JPEG, including on a cell-only terminal.
The first in-place save asks before replacing the original. JPEG is lossy.
Exports flatten drawings and omit original metadata. The open tab keeps its
drawing and undo state until closed. **Unsaved picture edits do not have a
crash journal.** Save working copies as you go.

### Commands and diagnostics

On POSIX, **File → Open Terminal Panel** starts the configured shell. Use
the Terminal menu to search scrollback, open output in an editor tab, send a
selection, collect diagnostics or control a foreground job. **Shift+F9**
opens Terminal Activity. Press **E** there for a CSV tab of recorded runs.
Bash, Zsh and fish integration tracks command boundaries and exit status.
For a recognised command, Rerun on Save can repeat it after writing a file.
Enable this only for a command you intend to repeat.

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

The Linux build recognises Ruff, Flake8, ESLint, Stylelint, Pyright and
ShellCheck. Installed tools run against eligible named files after an idle
interval or on save. Pyright is opt-in and runs on save. Set `lint = off`
to disable external checks. Project-local JavaScript tools require
`lint-local = on`. Enable that option only in trusted workspaces. Even tools
on PATH can load project configuration and plugins.

### Terminal display

Terminal cells are the default. On Kitty-compatible terminals, **View →
Full Graphics Mode** switches to cached graphical text rows and menu bars.
Use Ctrl+= to enlarge them, Ctrl+- to reduce them and Ctrl+0 to reset.
Set `text-render = kitty` for future sessions or use `--text-render=kitty`
for one launch. Unavailable graphics and unsupported glyph rows fall back
to cells. The port uses its bundled fonts. Proportional Markdown editing
and native GUI windows remain outside this build.

## Preferences and recovery

File → Settings previews display changes. Up/Down chooses an option,
Left/Right cycles its values and Alt+Down opens the list. Enter saves.
Escape closes a list or cancels the page. The writer preserves comments and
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

The available themes are `auto`, `dark-terminal`, `light-terminal`, `midnight`,
`graphite`, `flashbang` and `cherry-blossom`. The [settings table](src/settings.rs)
defines all exposed options. Command-line flags override startup preferences.

- Config and history use `$XDG_CONFIG_HOME/cmedit-rs` or
  `~/.config/cmedit-rs`. The settings file is named `config`.
- Draft journals and session snapshots use `$XDG_CACHE_HOME/cmedit-rs` or
  `~/.cache/cmedit-rs`. They may contain plaintext. Recovery is best effort.
  The first checkpoint waits about two seconds. A sudden crash can lose
  edits made since the last checkpoint. A changed original is protected
  from automatic write-back.
- `--no-journal` disables recovery and snapshot writes. File paths, search
  history and reading positions can still be saved. It is not a private mode.
- Copy and paste use an internal mirror and available desktop helpers
  (`wl-copy`/`wl-paste`, `xclip`, `xsel`, `pbcopy`/`pbpaste`) or the Windows
  Unicode clipboard. Copy can fall back to OSC 52 for up to 64 KiB. Paste
  never queries the terminal for clipboard contents.
- Text IO expects UTF-8. A UTF-8 BOM and LF, CRLF or CR conventions are
  tracked. Mixed line endings can be normalised on save. UTF-8 is decoded
  in bounded chunks. Large files and selected rich formats load in a
  cancellable worker. Inputs above 100 MiB use a sparse, read-only pager
  by default.

## Verification

`make test`, `make test-full`, `make lint`, `make pty`, `make soak` and
`make soak-long` run local checks. PTY tests require Python 3 on POSIX.
`make formats` and `make images` also use Pillow for disposable fixtures.
`make windows-check` checks the preinstalled `x86_64-pc-windows-gnu` Rust
target. Native Windows execution remains unverified.

With the reference checkout beside this one and its GHC boot libraries
available, use `make verify` to include the cross-language and upstream PTY
checks. Set `REFERENCE=/path/to/cmedit` to change its location. Use
`make parity-extended` for the larger differential runs. Run `make pty-terminal`,
`make pty-folders`, `make pty-transfer`, `make pty-picture` and `make pty-strips`
to exercise each new interactive area separately.
`make benchmarks` runs the paired text and CSV benchmarks and builds an
offline chart. Run `make picture-memory` first to include picture editing.
These measurements require Linux and the reference checkout's optimized
`cmedit` binary. See the
[verification notes](docs/parity/README.md) and
[benchmark report](docs/benchmarks/README.md) for scope and reproduction.

## Project

The editor is a deterministic state machine with typed effects. The IO driver
applies effects between keys and repaints once per input batch. The renderer
uses ANSI/VT directly. The text buffer is a persistent UTF-8 AVL rope. Rust
handles parsing, drawing and document logic. A small C shim owns the POSIX
terminal ABI and native Windows calls live behind the platform boundary.

This project is distributed under [GPL-3.0-only](LICENSE). Source-derived
Unicode tables, keyword lists, test cases and algorithms retain the original
project's licence. The Haskell source baseline is recorded in
[reference.txt](docs/parity/reference.txt).
