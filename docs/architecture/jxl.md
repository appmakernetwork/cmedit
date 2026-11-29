# JPEG XL decoder and parallel decoding

**Covers:** `src/Cmedit/Jxl*.hs`

Layered like the editor: `JxlBits` (bit reader over zero-padded `ByteArray#`;
`J` = `ExceptT String (ST s)`, header code only) → `JxlEntropy` (ANS, prefix
codes, LZ77, hybrid ints, clustered contexts) → `JxlModular`, `JxlVarDct` →
`Jxl` (container, TOC, frames, blending, XYB→sRGB). Plan: `docs/plans/
completed/0033-jpeg-xl-decoder.md` (measurements, rejected experiments).

## Scope and bar
- `Image.decodeJXL` is an adapter; `sniffImage` knows bare (`FF 0A`) and box
  forms. Decodes the **first displayed frame** (layers, reference slots, LF
  frames, patches, blending honoured); no animation. No colour management.
- **Bar: libjxl's 8-bit output within 1 code value; exact for lossless.**
  Needs libjxl's ordered 8x8 Bayer dither indexed by `x & 3` (not `x & 7`);
  colour domains (a frame not saved before the colour transform is stored in
  *encoded* space: `Img.imDomain`, `blendFrame` converts a mismatched
  reference first); and the noise seed (counts the current frame, counts
  reference-only/LF frames as neither visible nor invisible, applied *after*
  upsampling). Modular property 8 follows libjxl, not the spec prose.

## Hot loops
- Plain `ST`, never `J`. The entropy reader is a data value: `withSymReader`
  passes a `SymReader`, `INLINE` `readWith` specialises per site; a lambda
  reader used at two sites is not inlined and allocates per symbol. Give
  `withSymReader` an explicitly `INLINE` continuation.
- Force a symbol before a continuation that might not demand it, else it
  stays boxed (the `cctx >= 458` exit: 1.2 GB churn).
- Read neighbours via index selects over a trailing zero cell, not monadic
  branches. The `0032` rules in `images.md` apply too.

## Restructured filters: must stay bit-identical to the direct formula
- **EPF**: neighbour differences summed once per row in ring buffers keyed by
  *virtual* (mirrored) row, in the direct kernel's order, only where some
  sigma will filter.
- **Noise** streamed: xorshift128+ is linear over GF(2), so a band's start
  state is its group seed advanced by a matrix power (`xsJumpTable`); keeps
  the spec's X→Y→B stream with eight rows per field live.
- **IDCT**: skip zero rows; gather 16 columns at a time (power-of-two stride
  maps a column walk to one cache set); unrolled 8/16/32 kernels keep the
  recursive version's float graph; pruned kernels for zero tails.
- **Inverse squeeze**: row pairs, `Int`-width scratch row because
  intermediates exceed `Int32` before the store truncates.
- A provably constant extra channel is never materialised as a plane.

## Storage ownership contract
- `renderImg'` writes RGBA into the first colour plane (both 4 bytes; a
  forward scan never overtakes an unread sample). Sound only because
  `frames` returns right after the first displayed frame: **animating a JXL
  must revisit this.**
- `intsToFloats` converts modular channels in place, after `gmFinish`.

## Bounds
- `App.asyncThresholdFor` sends a JXL to the background loader at *any*
  size: a 47 KB file can be 4096x4096.
- `maxPixels`; frame <= 4x image; TOC checked against file length before any
  plane is allocated; libjxl's spline-area estimate; MA-tree and cluster
  caps; every section's reads checked against its TOC extent.
- Malformed input is a `Left`, never an exception (Spec sweeps every
  truncation and two bit flips at every offset of each fixture).

## Parallelism rules (all decoders)
Apply to every parallel site (JXL, JPEG, PNG).
- **One primitive, `Cmedit.JxlPar.parOrdered`; parallelism must be
  invisible.** Workers run jobs; the *calling* thread consumes results in
  index order with bounded lookahead, so shared writes happen on one thread
  in fixed order and output is byte-identical at any capability count. One
  capability runs the original sequential code.
- **Cancellation-safe** (decodes run on killable threads): forks under
  `mask`, kills and joins all workers under `uninterruptibleMask` on any
  exception. No worker may outlive the call.
- New sites use `parOrdered` (or `parOrderedResumable` when the thunk may be
  forced again after a kill, e.g. a JPEG in a shared scene), **never bare
  `forkIO`**, cap at four workers, and must pass the kill test (interrupt
  real decodes at many points, compare live thread sets) and the hash corpus
  at 1 and 4 threads.
- Sites: JXL render row bands; restoration (gaborish + EPF) in 128-row bands
  of 512-px tiles, 8-px halos (`filterBands`, large noisy frames); noise
  bands that regenerate halos from the RNG, not a neighbour's output;
  lossless pass groups (`passGroupsPar`); JPEG reconstruction bands; PNG
  pipeline (`docs/plans/bench/PngKill.hs`, `PngStreamKill.hs`).
- **Workers are placed and the editor runs `-qm`** (Makefile `RTSOPTS`):
  `parOrdered` `forkOn`s the capabilities after the caller's (`workerCap`);
  `Cmedit.Jobs` places jobs round-robin off the UI capability
  (`backgroundCap`). Both needed: an otherwise idle capability's nursery
  stays resident (4-5 MB peak), migration spreads threads over every
  nursery, and `-qm` without placement runs stages sequentially.
- **A waiting worker spins, then blocks** (`Image.pngAwait`: spin, adaptive
  `yield` rounds, then an `MVar` the awaited worker fills). Never
  spin-and-`yield` only: `yield` hands over only on the same capability, so
  the awaited worker may get no core (4096² PNG: 90 s on one core).
- Build a job's result *inside* the job, never memoise it in a pass-long
  array (retained every group's output, +305 MiB).
- Peak RSS follows the GC schedule, not allocation: judge memory changes by
  measured peak RSS, never allocation counts.
