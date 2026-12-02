# 0045 — Memory footprint: resident code pages and the nursery

**Theme:** memory held by an idle editor on a small server
**Status:** ✅ **DONE** (shipped 2026-12-02)
**Verification:** `make static` (two-pass link), `make test` (**6 108 passing,
0 failed**), `make windows-check` clean, PTY A/B runs against the 0.12.0
binary (below), `docs/plans/bench/pty_ctxmenu.py` on the shipped binary.

---

## What was wrong

`cmedit <this repo> CLAUDE.md` (explorer + one 15 KB file, 40×120) sat at
**49.8 MiB** resident. vim on the same file: 10.3 MiB; nano: 4.4 MiB.

| Mapping | Resident | |
|---|---:|---|
| `.text` (53.4 MiB on disk) | 38.9 MiB | clean, file-backed |
| `.rodata` | 1.2 MiB | |
| `.data` | 3.1 MiB | 2.1 private dirty |
| GHC heap | 7.1 MiB | live data: 0.8 MiB |

**Why 39 MiB of code is resident when 4.4 MiB runs.** GHC puts each
closure's info table in front of its code, in `.text`. A major collection
reads the info table of every static closure reachable from `main`: 45 525
closures, 13 608 info tables, on 3 270 pages spread over every module
(DOCX presets, charts, JPEG XL — used or not). That is 11.1 MiB of pages truly
touched by the first major GC, on top of 4.4 MiB executed to first paint; the
kernel's fault-around (64 KiB per fault) pads the 16 MiB to 39. Confirmed by
emulating `evacuate`/`scavenge_static` over the ELF image: the prediction
explains 2 772 of the 2 833 pages the GC added. `-I0` does not help (the
app's own idle `performMajorGC` does the same), nor does THP (not in use).

**Why the heap is 7 MiB with 0.8 MiB live.** The UI capability's 4 MiB
allocation area is touched in full. The other three capabilities' areas stay
untouched (`-qm` and explicit placement work).

**Why `.text` is 53 MiB.** 39.5 MiB is cmedit's own code, and two `-O2`-only
passes (SpecConstr, LiberateCase) produce about a third of it: `App` 3.64 →
1.21 MiB without them, `DocLayout` 1.98 → 0.65, `DocxParse` 2.40 → 0.95.

## What shipped

| Step | `.text` | RSS, idle | Private | File-backed |
|---|---:|---:|---:|---:|
| 0.12.0 | 53.4 MiB | 49.8 | 9.5 | 40.3 |
| + `-A1m`, cold-module pragmas | 44.1 MiB | 42.2 | 6.4 | 35.8 |
| + section order, GC reads only | 44.1 MiB | 32.8 | 6.5 | 26.3 |
| + section order with startup profile (**shipped**) | 44.1 MiB | **30.9** | 6.4 | 24.5 |

After a burst of editing and the 30 s idle collection: 51.5 → **33.0 MiB**.
Stripped binary: 62.5 → 52.6 MB.

1. **`-A1m` in `RTSOPTS`.** See the cost below.
2. **`{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}` on 65 cold
   modules** (editor hub, driver, dialogs, DOCX/ODF/EPUB/XLSX stack, SVG tree,
   charts, PDF object layer, help text). Hot modules keep full `-O2`: `Image`,
   `Jxl*`, `Inflate`, `Deflate`, `Raster*`, `PdfImage`, `Ccitt`, `PdfRender*`,
   `PdfFunc`, `Render`, `TextBuffer`, `Width`, `Search`, `Regex`, `Syntax`,
   `Csv`, `Font{TT,CFF,T1,Core}`, `TextShape`, `Gfx`, `PageStrip`, `Geom`,
   `Zip`.
3. **Two-pass link in `make static`** with `packaging/link-order.py`: pass 1
   (unstripped, link map, `packaging/link-profile-hook.c`) yields the GC-read
   sections (by the emulation above, deterministic) and the startup-executed
   sections (a PTY run from a cold page cache with the text mapping
   `MADV_RANDOM`, read back through `/proc/PID/pagemap`). Pass 2 links with
   `--section-ordering-file` (GNU ld ≥ 2.43): executed-not-GC, then
   GC-and-executed largest first, then GC-only smallest first. Adds ~10 s to
   the build. If ld is older, python3 is missing or the profile cannot be
   trusted, it falls back a step and says so; the worst case is the old
   layout.

## Cost, measured (interleaved A/B, medians, 0.12.0 → shipped)

| Workload | CPU | Wall | Peak RSS |
|---|---|---|---|
| Open 32 MB CSV | 0.73 → 0.76 s | 0.72 → 0.73 s | 258 → 227 MiB |
| Open 40 MB text | 0.25 → 0.24 s | 0.30 → 0.29 s | 163 → 141 MiB |
| 4000×3000 PNG | 0.23 → 0.24 s | 0.12 → 0.12 s | 99 → 78 MiB |
| 1.5 MB JPEG | 0.09 → 0.09 s | 0.11 → 0.11 s | 77 → 58 MiB |
| JPEG XL `pills-l` | 2.11 → 2.13 s | 1.45 → 1.39 s | |
| JPEG XL `lcd-rainbow-d` | 1.26 → 1.29 s | 1.15 → 1.15 s | |
| Typing 200 keys, 6k-line `.hs` | 0.36 → 0.45 s | p50/p95 latency unchanged | 51 → 35 MiB |

**The typing CPU is the one real cost, and it is all `-A1m`**: the pragmas
and the ordering do not move it (same binary, `+RTS -A4m`: 0.36 s). More
minor collections per keystroke, about 0.4 ms of CPU each key (1.8 → 2.25 ms).

| Nursery | Idle private | Typing CPU / 200 keys (9 runs) |
|---|---:|---:|
| `-A4m` (old) | 9.4 MiB | 0.36 s |
| `-A2m` | 7.8 MiB | 0.39 s |
| `-A1m` (**shipped**) | 6.5 MiB | 0.45 s |

`-A2m` is the setting to move to if that CPU ever matters.

## Tried and rejected

- **The two flags program-wide**: `.text` 38.9 MiB, but JPEG XL 1860 → 4457
  ms, JPEG 199 → 369 ms.
- **`-A512k` / `-A256k`**: 0.3 / 0.5 MiB more, +5% / +12% CPU on the CSV open,
  +37% typing at 256k.
- **`-n` nursery chunks**: worse idle memory at every size (`-A1m -n256k`
  8.2 MiB, `-A4m -n256k` 18.4).
- **`-c`, `--nonmoving-gc`, `-F`/`-Fd`, `-qg`**: no better than plain `-A1m`,
  or worse (`-c` +2 MiB).
- **`madvise(MADV_DONTNEED)` on text after the idle GC**: 16 MiB while idle,
  but the next major GC (they happen during typing) brings it all back.
- **`MADV_RANDOM` on text at startup**: only helps from a cold page cache,
  and turns 440 major faults into 3 700.

## Left on the table

- **The 109-field `Editor` record.** Every update re-stores all fields; 82%
  of `Editor.o`'s instructions are data movement. Nesting it is an estimated
  2–3 MiB of `.text` (inferred, not built).
- **Boot libraries without `-split-sections`** (Debian's are one `.text` per
  object, so `--gc-sections` keeps whole modules: all of template-haskell's
  `Syntax.o`, 1.3 MiB, via filepath). A GHC with split-section libraries is an
  estimated 6–9 MiB.
- **The `.data` 2.1 MiB** is the GC writing static link fields; it shrinks
  only with fewer static closures.
- **One capability until a parallel job needs more**: −0.4 MiB, simulated
  with `taskset`.
- More borderline modules could join the cold set after benchmarking
  (`Render` −0.70 MiB, `FontCFF` −0.50, `Csv` −0.27).
