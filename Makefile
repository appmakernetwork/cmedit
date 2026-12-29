# Cmedit build. Uses `ghc --make` directly so it works with only the GHC boot
# libraries and no Hackage index (handy on offline machines). A standard
# `cabal build` also works where the Hackage index cache is present.
#
# The platform layer lives in platform/{posix,windows}/Cmedit/{Term,GuiPlatform}.hs —
# two implementations of the same modules; each target picks one with -i. Only
# the POSIX side needs the C shims (cbits) and the unix package.

GHC      ?= ghc
OUTDIR   := dist-build
TESTDIR  := dist-test
TESTDIR_FULL := dist-test-o0

# Parallel compilation. `ghc --make` compiles independent modules at once
# with -j; GHC's own larger allocation area (-A64m, for the compiler process,
# not the editor) saves it collections. Measured on 20 cores: a clean -O2
# build 451 -> 197 s, an EditorState change 91 -> 39 s. Capped at 8: more
# jobs gained nothing, as the module graph is narrow near the hub. Override
# with `make JOBS=1` (e.g. on a small machine short of memory).
JOBS    ?= $(shell n=$$(nproc 2>/dev/null || echo 4); [ $$n -gt 8 ] && n=8; echo $$n)
GHCJOBS  = -j$(JOBS) +RTS -A64m -RTS

# RTS options baked into every shipped binary.
#
#   --disable-delayed-os-memory-return
#       By default the RTS hands freed memory back with MADV_FREE, which leaves
#       the pages counted in RSS until the kernel needs them. For a long-lived
#       editor that means "2.5 GB resident" after opening one large CSV, even
#       though the memory is collected and reusable — alarming in top, and
#       enough to trip container memory limits. MADV_DONTNEED returns it for
#       real: measured 2065 MB -> 16 MB after one collection.
#   -T  Cheap RTS counters, so `debug-stats` / GHC.Stats can report live heap.
#   -I2 Idle GC every 2s rather than 0.3s; the editor is idle constantly and
#       schedules its own collection after a quiet stretch (see idleGcDelayUs).
#   -qm No automatic thread migration between capabilities. Every capability
#       a thread runs on touches its own allocation area, so threads that hop
#       made the resident set grow by allocation areas nobody needed. The
#       threads that should run elsewhere are placed explicitly instead
#       (Cmedit.Jobs.backgroundCap, Cmedit.JxlPar.workerCap).
#   -A1m
#       Allocation area of 1 MiB per capability instead of the default 4. The
#       UI capability's nursery is touched in full, so this is ~3 MiB of
#       private memory at idle (9.4 -> 6.5 MiB with one small file open), and
#       20-30 MiB less peak RSS on big opens (32 MB CSV 258 -> 227). Opening
#       large CSV/text/PNG/JPEG files takes the same time. The price is more
#       minor collections while typing: ~0.4 ms more CPU per keystroke in a
#       6k-line source file (1.8 -> 2.25 ms), latency unchanged. -A2m is the
#       middle: 7.8 MiB idle, ~0.15 ms per key. Do not go below 1m (-A256k:
#       +12% CPU opening the CSV, +37% typing, for 0.4 MiB), and do not add
#       -n: nursery chunks made idle memory worse at every size tried.
#       Numbers: docs/plans/completed/0045.
# -rtsopts lets a user add +RTS -s / -hT when chasing a problem.
RTSOPTS = -rtsopts "-with-rtsopts=--disable-delayed-os-memory-return -T -I2 -qm -A1m"

# Packages shared by every platform; POSIX targets add -package unix.
PKGS = -package base -package bytestring -package text -package containers \
       -package array -package process -package stm \
       -package directory -package filepath -package mtl -package time
PKGS_POSIX = $(PKGS) -package unix $(if $(filter Linux,$(shell uname -s)),-lrt,)

EXTS = -XLambdaCase -XOverloadedStrings -XBangPatterns -XTupleSections \
       -XScopedTypeVariables -XMultiWayIf -XRecordWildCards -XNamedFieldPuns

WARN = -Wall -Wno-unused-imports -Wno-name-shadowing -Wno-unused-do-bind \
       -Wno-type-defaults

SRC = $(wildcard src/Cmedit/*.hs)
PLATFORM_POSIX   = platform/posix/Cmedit/Term.hs platform/posix/Cmedit/GuiPlatform.hs
PLATFORM_WINDOWS = platform/windows/Cmedit/Term.hs platform/windows/Cmedit/GuiPlatform.hs
CBITS_POSIX      = cbits/cmedit_term.c cbits/cmedit_gui.c

# Size-optimization flags: drop unused sections at link time (-split-sections +
# --gc-sections) and strip symbols (-optl-s). Keeps -O2 so runtime speed is
# unchanged; produces a smaller but still fully self-contained binary. For a
# far smaller build that needs the matching GHC shared libs present at
# runtime, add -dynamic.
SMALL = -split-sections -optl-Wl,--gc-sections -optl-s

.PHONY: all small static check test test-full run clean deb rpm release windows windows-check soak soak-long

all: cmedit

cmedit: app/Main.hs $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)
	$(GHC) $(GHCJOBS) --make app/Main.hs -isrc -iplatform/posix $(CBITS_POSIX) -o $@ \
	    -threaded -O2 $(RTSOPTS) -outputdir $(OUTDIR) $(PKGS_POSIX) $(EXTS) $(WARN)

# Smallest self-contained binary. Builds into a separate outputdir so it does
# not clobber the regular `make` objects.
small: app/Main.hs $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)
	$(GHC) $(GHCJOBS) --make app/Main.hs -isrc -iplatform/posix $(CBITS_POSIX) -o cmedit \
	    -threaded -O2 $(RTSOPTS) $(SMALL) -outputdir $(OUTDIR)-small $(PKGS_POSIX) $(EXTS) $(WARN)

# Portable release binary: -optl-static also links the C libraries (libc, gmp,
# ffi, numa) in, so the result has no versioned glibc references and runs on
# distros older than the build machine (a normal build on trixie/glibc 2.41
# picks up GLIBC_2.38 symbols from GHC's libs and won't start on bookworm's
# 2.36). The NSS linker warnings (getpwnam_r etc.) are for functions cmedit
# never calls. This is what `make deb`, `make rpm` and `make release` ship.
#
# It links twice. Pass 1 (unstripped, with a link map and a profiling hook)
# exists only so packaging/link-order.py can work out which code sections a
# major GC reads and which ones startup executes; pass 2 links the real binary
# with those sections packed together (--section-ordering-file, GNU ld 2.43+),
# which cut the code resident with one text file open from ~39 to ~25 MiB.
# Without a new enough ld or python3, or if the script fails, pass 2 links in
# the default order: a bigger resident set, the same program.
STATIC_OUT   = $(OUTDIR)-static
STATIC_FLAGS = -threaded -O2 $(RTSOPTS) -optl-static -split-sections \
               -optl-Wl,--gc-sections -outputdir $(STATIC_OUT) \
               $(PKGS_POSIX) $(EXTS) $(WARN)
STATIC_SRCS  = app/Main.hs -isrc -iplatform/posix $(CBITS_POSIX)
LINK_ORDER   = $(STATIC_OUT)/link-order.ld

static: app/Main.hs $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)
	@mkdir -p $(STATIC_OUT)
	@rm -f $(LINK_ORDER)
	@if ld --help 2>/dev/null | grep -q -e --section-ordering-file \
	    && command -v python3 >/dev/null 2>&1; then \
	  echo ">> static: pass 1 (link-order profile)"; \
	  $(GHC) $(GHCJOBS) --make $(STATIC_SRCS) packaging/link-profile-hook.c \
	      -o $(STATIC_OUT)/cmedit-pass1 $(STATIC_FLAGS) \
	      -optl-Wl,-Map=$(STATIC_OUT)/cmedit-pass1.map \
	  && python3 packaging/link-order.py $(STATIC_OUT)/cmedit-pass1 \
	         $(STATIC_OUT)/cmedit-pass1.map $(LINK_ORDER) $(LINK_ORDER_FLAGS) \
	  || { echo ">> static: no link order (default section order)"; rm -f $(LINK_ORDER); }; \
	else \
	  echo ">> static: ld has no --section-ordering-file (default section order)"; \
	fi
	@rm -f $(STATIC_OUT)/cmedit-pass1 $(STATIC_OUT)/cmedit-pass1.map $(STATIC_OUT)/cmedit
	$(GHC) $(GHCJOBS) --make $(STATIC_SRCS) -o $(STATIC_OUT)/cmedit $(STATIC_FLAGS) -optl-s \
	    $$(test -f $(LINK_ORDER) && echo -optl-Wl,--section-ordering-file=$(LINK_ORDER))
	cp $(STATIC_OUT)/cmedit cmedit

# Native Windows build (cmedit.exe). Run it on Windows itself — GHC via
# ghcup plus make from MSYS2 (GHC's bundled MinGW toolchain does the linking;
# kernel32 is linked by default, so no extra libraries are needed). There is
# no cross-compiling GHC targeting Windows, so this target refuses to run
# elsewhere; use `make windows-check` on POSIX to typecheck the Windows
# configuration.
windows: app/Main.hs $(SRC) $(PLATFORM_WINDOWS)
ifeq ($(OS),Windows_NT)
	$(GHC) $(GHCJOBS) --make app/Main.hs -isrc -iplatform/windows -o cmedit.exe \
	    -threaded -O2 $(RTSOPTS) -outputdir $(OUTDIR)-windows $(PKGS) $(EXTS) $(WARN)
else
	@echo "make windows builds the native Windows port and must run on Windows"
	@echo "(GHC via ghcup + make from MSYS2). To typecheck the Windows"
	@echo "configuration on this machine instead, run: make windows-check"
	@exit 1
endif

# Typecheck the whole program against the Windows platform layer, anywhere
# (-fno-code: no object code, no linking, so no Windows libraries needed).
# This is what CI runs on Linux to keep the port from rotting.
windows-check: app/Main.hs $(SRC) $(PLATFORM_WINDOWS)
	$(GHC) $(GHCJOBS) --make app/Main.hs -isrc -iplatform/windows -fno-code -fwrite-interface \
	    -outputdir $(OUTDIR)-wincheck $(PKGS) $(EXTS) $(WARN)

# The test suite, two ways. -with-rtsopts=-T turns on the RTS stat counters
# so the suite's memory-retention guards (GHC.Stats.getRTSStats) can measure
# live bytes; it costs nothing at runtime and needs no profiling libraries.
#
#   make test       built at -O1: the everyday check. The run is dominated by
#                   a few dozen fuzz, property and big-picture checks, which
#                   -O1 makes 8x faster (measured: 247 -> 29 s for 7174
#                   checks), for a slower rebuild after a hub change
#                   (18 -> 56 s).
#   make test-full  the same suite built at -O0. Space behaviour must not
#                   depend on the optimiser (CLAUDE.md: banged writes, strict
#                   accumulators), and only -O0 shows a lazy accumulator the
#                   strictness analyser would have rescued, so the retention
#                   guards mean the most here. Run it before a release and
#                   after touching histories, caches, editor state or
#                   background jobs.
TEST_SRCS = test/Spec.hs $(wildcard test/*Spec.hs) $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)

cmedit-test: $(TEST_SRCS)
	$(GHC) $(GHCJOBS) --make test/Spec.hs -isrc -itest -iplatform/posix $(CBITS_POSIX) -o $@ \
	    -threaded -O1 -rtsopts "-with-rtsopts=-T" -outputdir $(TESTDIR) \
	    $(PKGS_POSIX) $(EXTS) $(WARN)

cmedit-test-o0: $(TEST_SRCS)
	$(GHC) $(GHCJOBS) --make test/Spec.hs -isrc -itest -iplatform/posix $(CBITS_POSIX) -o $@ \
	    -threaded -O0 -rtsopts "-with-rtsopts=-T" -outputdir $(TESTDIR_FULL) \
	    $(PKGS_POSIX) $(EXTS) $(WARN)

# Typecheck only (-fno-code, no object code, no link): the editor and the test
# suite against the POSIX layer, the fastest check while iterating. Interface
# files are kept (-fwrite-interface), so a re-check after an edit only revisits
# the modules that depend on it. Not a substitute for `make test`.
check:
	$(GHC) $(GHCJOBS) --make app/Main.hs -isrc -iplatform/posix -fno-code -fwrite-interface \
	    -outputdir $(OUTDIR)-check $(PKGS_POSIX) $(EXTS) $(WARN)
	$(GHC) $(GHCJOBS) --make test/Spec.hs -isrc -itest -iplatform/posix -fno-code -fwrite-interface \
	    -outputdir $(OUTDIR)-check $(PKGS_POSIX) $(EXTS) $(WARN)

test: cmedit-test lint-invariants
	./cmedit-test

test-full: cmedit-test-o0 lint-invariants
	./cmedit-test-o0

# Long-session soak (see docs/plans/completed/0005-...). Built at -O2 with the
# RTS counters on, because it measures memory and cost over time — the opposite
# of what the -O0 correctness suite needs. Not part of `make test`: it takes
# tens of seconds, and a slow `make test` is a test people stop running.
cmedit-soak: soak/Soak.hs $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)
	$(GHC) $(GHCJOBS) --make soak/Soak.hs -isrc -iplatform/posix $(CBITS_POSIX) -o $@ \
	    -threaded -O2 -rtsopts "-with-rtsopts=-T" -outputdir dist-soak \
	    $(PKGS_POSIX) $(EXTS) $(WARN)

soak: cmedit-soak
	./cmedit-soak 60000

soak-long: cmedit-soak
	./cmedit-soak 600000

# Guard for the first performance invariant in CONTRIBUTING.md: a bounded
# history must use Cmedit.History.pushHist, never a lazy `take` over a list,
# which retains everything it claims to drop (measured: 51 MB of undo history
# live against a nominal 1000-entry cap). Matches the exact idiom that broke —
# assigning a `take` to one of the history fields.
.PHONY: lint-invariants
lint-invariants:
	@if grep -rnE "(edUndo|edRedo|docUndo|docRedo|csvUndo|csvRedo|edNavBack|edNavFwd|edFindHist|edReplHist) = take" src/ ; then \
	    echo "ERROR: lazy 'take' used to bound a history — use Cmedit.History.pushHist"; \
	    echo "       (see CONTRIBUTING.md, Performance invariants #1)"; \
	    exit 1; \
	fi

run: cmedit
	./cmedit

# Build a Debian package (.deb) into the project root. See packaging/.
deb:
	packaging/build-deb.sh

# Build an RPM package (.rpm) into the project root; needs rpmbuild
# (Debian: apt install rpm). See packaging/.
rpm:
	packaging/build-rpm.sh

# Every GitHub release asset (tarball, .deb, .rpm) from one static build.
# See packaging/RELEASING.md.
release:
	packaging/build-release.sh

clean:
	rm -rf $(OUTDIR) $(OUTDIR)-small $(OUTDIR)-static $(OUTDIR)-windows \
	    $(OUTDIR)-wincheck $(OUTDIR)-check $(TESTDIR) $(TESTDIR_FULL) dist-soak dist-deb dist-rpm dist-release cmedit \
	    cmedit.exe cmedit-test cmedit-test-o0 cmedit-soak *.deb *.rpm
