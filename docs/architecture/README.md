# Architecture notes

Per-subsystem design notes: the invariants, ownership contracts and traps
that the code alone does not make obvious. `CLAUDE.md` at the repository root
holds the cross-cutting architecture and imports this index; each file below
is the authority for its subsystem.

**Read the matching file before changing a subsystem**, including when the
change is made from the hub (`Editor*.hs`), the driver (`App.hs`) or
`Render.hs`, where most features are wired. For a long note, read its
headings first, then every section your change touches.

**When a subsystem's design changes, update its file in the same commit:**
change the rule itself, not by adding a changelog entry. Each file's
**Covers:** line lists the modules it documents.

| File | Covers |
|---|---|
| `render-terminal.md` | frame diff, scroll hints, REP, render cache, theme remap, capability probes, OSC 8/22/9 hints, URL opening |
| `folder-view.md` | graphical folder view: model and geometry, hub keys/menus/search, sorting and details list, navigation and terminal coupling, opening and the DA1 fence, kitty/sixel tile overlay, thumbnails, icons, Quick Look, naming in place, git badges (trust model), type-ahead |
| `file-transfer.md` | moving and copying files (`FileOps`/`FileCopy`: plan and clash flow, part files, Replace set-aside, strict copies), the safe-call I/O rule, quit and teardown of background work, kitty OSC 5113 file transfer (`FileXfer`/`XferEngine`) |
| `ui-chrome.md` | scroll bars, explorer/browser, config & Settings, menus, status bar, hint bar, nav history, editing QoL, themes, About/help/manual, syntax highlighting |
| `terminal.md` | terminal panel: pty driver, VT emulator (with kitty/sixel pictures, host queries, pixel mouse), shell integration and command blocks, control socket (`$EDITOR`, `cmd \| cmedit -`), links/errors/filter/rerun coupling, process sampling and Terminal Activity |
| `csv.md` | CSV table view and its three caches (`csvWidths`/`csvDirty`/`csvNl`) |
| `images.md` | image view (pixels / ASCII / colour), PNG/JPEG/GIF/WebP decoders, kitty/sixel overlay, animation |
| `jxl.md` | JPEG XL decoder **and the parallelism rules every decoder follows** |
| `vector.md` | SVG view, `Scene`/`Geom` contract, rasteriser, fonts, `Jobs` |
| `rtf-pager.md` | paged view for huge files, RTF view (selection model) |
| `pdf.md` | PDF reading view, page view, `PageStrip`, `PdfRender` |
| `docx-pages.md` | DOCX page view and the typesetting stack (plan 0043) |
| `office-archives.md` | ZIP listings, DOCX/XLSX/EPUB/ODF reading views, formulas, CLI conversion |
| `search.md` | workspace find/replace, document search, Go to Definition, Quick Open |
| `lint.md` | external linters |
| `journal-session.md` | crash journal, session restore, session snapshots |

Plans, measurements and rejected experiments are in `docs/plans/`
(`0000-INDEX.md`); these notes record the conclusions.
