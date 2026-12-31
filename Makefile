.DEFAULT_GOAL := all
CARGO ?= cargo
REFERENCE ?= ../cmedit-haskell
BENCH_DIR ?= target
export REFERENCE
export CARGO_NET_OFFLINE := true
# Tests must not ask the terminal running them for a pane.
unexport TMUX ZELLIJ WEZTERM_PANE KITTY_WINDOW_ID KITTY_LISTEN_ON WT_SESSION

.PHONY: import-artwork check-artwork terminal-artwork terminal-sixel terminal-sizes
import-artwork:
	python3 -B tools/artwork.py --write

check-artwork:
	python3 -B tools/artwork.py --reference target/artwork-export/reference
	$(CARGO) test --release --lib icons::tests::reference_artwork -- --ignored --nocapture

# The embedded faces are built from fontgen/: check-fonts rebuilds them and
# compares them with assets/, fonts replaces them. check-joins looks for
# stroke ends that poke out of, or notch, the strokes they join.
.PHONY: fonts check-fonts check-joins
fonts: check-joins
	python3 -B tools/fonts.py --write

check-fonts: check-joins
	python3 -B tools/fonts.py

check-joins:
	python3 -B fontgen/check_joins.py --all

terminal-artwork: all
	python3 -B tools/terminal_artwork.py

terminal-sixel: all
	python3 -B tools/terminal_artwork.py --only xterm

terminal-sizes: all
	python3 -B tools/terminal_artwork.py --font-sweep

.PHONY: static deb rpm release reference
# A fully static binary, so the packages run on distributions older than the
# build host. Needs glibc's static library (Debian: libc6-dev has it).
STATIC_TARGET ?= x86_64-unknown-linux-gnu
static:
	RUSTFLAGS="-C target-feature=+crt-static -C strip=symbols" $(CARGO) build --release --bin cmedit --target $(STATIC_TARGET)
	@set -e; tmp=target/cmedit.new.$$$$; trap 'rm -f "$$tmp"' EXIT; \
		cp target/$(STATIC_TARGET)/release/cmedit "$$tmp"; mv -f "$$tmp" ./cmedit
	@file cmedit | grep -Eq 'statically linked|static-pie linked'

deb:
	packaging/build-deb.sh
rpm:
	packaging/build-rpm.sh
# Every GitHub release asset. Steps: packaging/RELEASING.md.
release:
	packaging/build-release.sh

# The Haskell editor (0.17.0), which the parity and PTY tools compare with.
reference:
	@test -e "$(REFERENCE)" || git worktree add "$(REFERENCE)" haskell \
		|| git worktree add "$(REFERENCE)" -b haskell origin/haskell
	$(MAKE) -C "$(REFERENCE)"

.PHONY: gui-test gui-wayland
gui-test: all
	python3 -B tools/gui_test.py
gui-wayland: all
	python3 -B tools/gui_test.py --only wayland

.PHONY: pty-strips pty-picture picture-memory pty-transfer pty-folders pty-terminal all run check test test-full windows-check fmt lint clean inventory
all:
	$(CARGO) build --release --bin cmedit
	@set -e; tmp=target/cmedit.new.$$$$; trap 'rm -f "$$tmp"' EXIT; \
		cp target/release/cmedit "$$tmp"; mv -f "$$tmp" ./cmedit

run: all
	./cmedit

check:
	$(CARGO) check --all-targets

test:
	$(CARGO) test

# The ordinary Cargo suite checks every ported assertion, including
# expected mismatches. These targets also write target/original.tsv.
.PHONY: test-original test-original-strict map-original
test-original test-original-strict map-original:
	CMEDIT_ORIGINAL=$@ $(CARGO) test --offline --lib original::reference_assertions -- --exact --nocapture

# Optional Linux audit. Compare generated fixtures and the numbered
# calls from a clean build of the pinned Haskell suite.
.PHONY: check-original-inputs audit-original
check-original-inputs:
	python3 -B tools/original_inputs.py --reference "$(REFERENCE)" --check
	python3 -B tools/original_rows.py --reference "$(REFERENCE)" --check
	python3 -B tools/original_docx.py --reference "$(REFERENCE)" --check
	python3 -B tools/original_objects.py --reference "$(REFERENCE)" --check

audit-original: test-original
	python3 -B tools/test_original_summary.py
	python3 -B tools/original_trace.py --reference "$(REFERENCE)" --check-inputs
	python3 -B tools/original_summary.py --check --fresh-trace target/haskell-assertions.tsv --html target/original.html

test-full: test
	$(CARGO) test --release

windows-check:
	$(CARGO) check --target x86_64-pc-windows-gnu --all-targets

fmt:
	$(CARGO) fmt

lint:
	$(CARGO) fmt --check
	$(CARGO) clippy --all-targets -- -D warnings

clean:
	$(CARGO) clean
	rm -f cmedit

inventory:
	python3 tools/inventory.py
	python3 tools/definitions.py

.PHONY: oracle parity parity-menu parity-activity parity-rtf parity-inflate parity-sixel
oracle:
	mkdir -p target/oracle
	ghc --make -O0 -j4 -threaded -outputdir target/oracle -o target/hs-oracle \
		-i$(REFERENCE)/src -i$(REFERENCE)/platform/posix \
		-XLambdaCase -XOverloadedStrings -XBangPatterns -XTupleSections \
		-XScopedTypeVariables -XMultiWayIf -XRecordWildCards -XNamedFieldPuns \
		tools/Oracle.hs $(REFERENCE)/cbits/cmedit_term.c $(REFERENCE)/cbits/cmedit_gui.c -lrt

parity-menu: oracle
	$(CARGO) test --release --test menus --test settings -- --ignored

parity-activity: oracle
	$(CARGO) test --release --test activity -- --ignored

parity-rtf: oracle
	$(CARGO) test --release --lib formats::rtf::tests::reference_layout -- --ignored --nocapture

parity-sixel: oracle
	$(CARGO) test --release --lib graphics::sixel::tests::reference_frames -- --ignored --nocapture

parity-inflate: oracle
	python3 -B tools/inflate_parity.py

parity: oracle parity-menu parity-activity parity-rtf parity-inflate parity-sixel
	$(CARGO) build --release --example trace
	python3 -B tools/input_parity.py
	python3 tools/parity.py
	python3 -B tools/viewport_parity.py

.PHONY: pty
pty-strips: all
	python3 tools/pty_strips.py

pty-picture: all
	python3 tools/pty_picture.py

picture-memory: all
	python3 -B tools/picture_memory.py --output "$(BENCH_DIR)/image-memory.log"

pty-transfer: all
	python3 tools/pty_transfer.py

pty-folders: all
	python3 tools/pty_folder.py

pty-terminal: all
	python3 tools/pty_terminal.py
	python3 -B tools/pty_term_graphics.py

pty: all
	python3 tools/pty_test.py
	python3 -B tools/pty_session_memory.py
	python3 -B tools/session_archives.py --quick

.PHONY: pty-desktop
pty-desktop: all
	python3 tools/pty_desktop.py

.PHONY: pty-transport
pty-transport: all
	python3 -B tools/pty_transport.py

.PHONY: upstream
upstream: all
	python3 tools/upstream.py

.PHONY: compare
compare: all | bench-output
	python3 -B tools/compare.py --output "$(BENCH_DIR)/compare.json"

.PHONY: bench-table bench-wide
bench-table: all | bench-output
	python3 -B tools/table_bench.py --output "$(BENCH_DIR)/table-bench.json"

bench-wide: all | bench-output
	python3 -B tools/table_bench.py --wide --output "$(BENCH_DIR)/wide-haskell.json"

.PHONY: format-bench
format-bench:
	python3 -B tools/format_bench.py $(FORMAT_BENCH_FLAGS)

# Validate the published measurements without rebuilding comparison tools.
.PHONY: check-picture-bench
check-picture-bench:
	python3 -B tools/picture_bench/test_results.py
	python3 -B tools/picture_bench/report.py --check

.PHONY: check-svg-fidelity
check-svg-fidelity:
	python3 -B tools/test_picture_comparison.py
	python3 -B tools/picture_bench/test_results.py
	python3 -B tools/svg_fidelity/test_study.py
	python3 -B tools/svg_fidelity/study.py --check

.PHONY: formats
formats: all
	python3 tools/format_test.py

.PHONY: images
images:
	$(CARGO) build --release --example raster
	python3 tools/image_test.py

.PHONY: image-reference jxl-parity jxl-large image-fuzz image-bench
image-reference:
	mkdir -p target/images
	cd "$(REFERENCE)" && sh docs/plans/bench/imgbench.sh build-threaded src "$(CURDIR)/target/images/hs-decode" 4

image-bench: image-reference
	$(CC) -O2 -Wall -Wextra tools/decoder_rss.c -o target/images/decoder-rss
	$(CARGO) build --release --example image_decode
	python3 -B tools/image_compare.py $(IMAGE_BENCH_FLAGS)

.PHONY: png-parity
png-parity: image-reference
	$(CARGO) build --release --example image_decode
	python3 -B tools/png_parity.py

.PHONY: jpeg-bench
jpeg-bench: all
	@test -n "$(JPEG_BEFORE)" || { echo 'Set JPEG_BEFORE to the previous image_decode binary'; exit 2; }
	mkdir -p target/images
	$(CC) -O2 -Wall -Wextra tools/decoder_rss.c -o target/images/decoder-rss
	$(CARGO) build --release --example image_decode
	python3 -B tools/jpeg_bench.py --before "$(JPEG_BEFORE)" $(JPEG_BENCH_FLAGS)

.PHONY: jpeg-parity pty-jpeg
pty-jpeg: all
	python3 -B tools/jpeg_parity.py --prepare
	unset DISPLAY WAYLAND_DISPLAY XDG_RUNTIME_DIR CMEDIT_SOCKET; \
		CMEDIT_BIN="$(CURDIR)/cmedit" JPEG_PHOTO="$(CURDIR)/target/jpeg/big420.jpg" \
		REFERENCE="$(REFERENCE)" python3 -B -u tools/pty_jpegview.py
	python3 -B tools/photo_test.py

jpeg-parity:
	$(CARGO) build --release --example image_decode
	python3 -B tools/jpeg_parity.py

jxl-parity: image-reference
	$(CARGO) build --release --example raster
	python3 -B tools/jxl_parity.py

jxl-large: image-reference
	$(CARGO) build --release --example image_decode
	python3 -B tools/jxl_large.py

image-fuzz: jxl-parity
	CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true $(CARGO) build --release --example image_fuzz --target-dir target/image-checked
	target/image-checked/release/examples/image_fuzz 150 target/jxl/samples/*.jxl tests/fixtures/images/*.webp tests/fixtures/images/*.jpg tests/fixtures/images/*.png

# Mutation fuzzing for the document, font, archive, terminal and RTF
# parsers with overflow checks and debug assertions. FUZZ_START moves to
# fresh seeds; FUZZ_ONLY=SEED replays one case. Reproducers go to FUZZ_DIR.
# PDF cases also mutate decompressed content, font and object streams.
.PHONY: format-fuzz editor-fuzz text-fuzz fuzz
FUZZ_COUNT ?= 600
FUZZ_DIR ?= target/fuzz
format-fuzz:
	CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
		$(CARGO) build --release --example format_fuzz --target-dir target/fuzz-checked
	rm -rf "$(FUZZ_DIR)/seeds" && mkdir -p "$(FUZZ_DIR)/seeds"
	python3 -B -I -c 'import sys, zipfile; z = zipfile.ZipFile(sys.argv[1]); \
		[open(sys.argv[2] + "/" + n + ".docx", "wb").write(z.read(n)) for n in z.namelist() if z.read(n)[:2] == b"PK"]' \
		tests/data/docx/packages.zip "$(FUZZ_DIR)/seeds"
	ulimit -v 6000000; FUZZ_OUT="$(FUZZ_DIR)" target/fuzz-checked/release/examples/format_fuzz $(FUZZ_COUNT) \
		"$(FUZZ_DIR)"/seeds/*.docx tests/fixtures/quick_look/two.pdf tests/fixtures/fuzz/* \
		tests/data/pdf_render/*.pdf tests/data/svg/*.svg assets/icons/*.svg tests/data/font/* \
		assets/*.ttf tests/data/docx/omml.xml tests/fixtures/vt/*.bin tests/fixtures/images/*.deflate \
		tests/fixtures/images/*.gif tests/fixtures/images/*.bmp tests/fixtures/images/*.ppm

# Seeded terminal sessions through the input decoder, editor and renderer.
# Every frame is replayed on the integrated VT and compared with a redraw.
EDITOR_FUZZ_COUNT ?= 400
EDITOR_FUZZ_STEPS ?= 500
editor-fuzz:
	CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
		$(CARGO) build --release --example editor_fuzz --target-dir target/fuzz-checked
	ulimit -v 6000000; target/fuzz-checked/release/examples/editor_fuzz $(EDITOR_FUZZ_COUNT) $(EDITOR_FUZZ_STEPS)

# Grammar-driven regex, syntax, CSV, link, width, config, session, journal,
# formula and terminal-sequence cases. FUZZ_TARGET=NAME runs one target.
TEXT_FUZZ_COUNT ?= 4000
text-fuzz:
	CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
		$(CARGO) build --release --example text_fuzz --target-dir target/fuzz-checked
	ulimit -v 6000000; target/fuzz-checked/release/examples/text_fuzz $(TEXT_FUZZ_COUNT)

fuzz: format-fuzz editor-fuzz text-fuzz

.PHONY: soak soak-long
soak:
	$(CARGO) run --release --example soak -- 60000

soak-long:
	$(CARGO) run --release --example soak -- 600000

.PHONY: parity-csv verify
parity-csv: oracle
	$(CARGO) build --release --example csv_trace
	python3 tools/csv_parity.py
	python3 -B tools/table_parity.py

verify: parity-scope parity-definition parity-quick parity-archives parity-syntax parity-formula parity-characters parity-regex parity-retouch pty-transport parity-about parity-width pty-docx pty-pdf pty-svg pty-picture pty-strips pty-transfer pty-folders pty-terminal lint windows-check test-full pty formats images parity parity-csv parity-vt parity-lint parity-links upstream soak soak-long

.PHONY: benchmarks page-bench reader-bench bench-output
bench-output:
	mkdir -p "$(BENCH_DIR)"

page-bench: all | bench-output
	python3 -B tools/page_bench.py --runs 5 --output "$(BENCH_DIR)/page-bench.json"

reader-bench: all | bench-output
	python3 -B tools/reader_bench.py --runs 5 --output "$(BENCH_DIR)/reader-bench.json"

benchmarks: all | bench-output
	python3 -B tools/compare.py --runs 9 --keys 60 --output "$(BENCH_DIR)/compare.json"
	python3 -B tools/table_bench.py --runs 5 --output "$(BENCH_DIR)/table-bench.json"
	python3 -B tools/page_bench.py --runs 5 --output "$(BENCH_DIR)/page-bench.json"
	python3 -B tools/reader_bench.py --runs 5 --output "$(BENCH_DIR)/reader-bench.json"
	python3 -B tools/folder_bench.py --runs 5 --report "$(BENCH_DIR)/folder-bench.json"
	python3 -B tools/report.py "$(BENCH_DIR)"
	python3 -B tools/check_benchmarks.py "$(BENCH_DIR)" --binaries

.PHONY: parity-links
parity-links: oracle
	$(CARGO) build --release --example link_trace
	python3 tools/link_parity.py

.PHONY: parity-extended
parity-extended: parity-scope parity-definition parity-quick parity-archives parity-syntax parity-formula parity-characters parity-regex parity-retouch parity-about parity-width parity parity-csv parity-vt parity-lint parity-links
	python3 tools/parity.py 5000
	python3 tools/parity.py 1000 --clipboard
	python3 -B tools/viewport_parity.py 4000
	python3 tools/csv_parity.py 10000
	python3 -B tools/table_parity.py 4000 --sorts 6000
	python3 tools/vt_parity.py 10000
	python3 -B tools/vt_graphics.py 5000
	python3 tools/lint_parity.py 10000
	python3 tools/link_parity.py 10000
	python3 -B tools/width_parity.py 10000
	python3 -B tools/retouch_parity.py 1000
	python3 -B tools/regex_parity.py 10000
	python3 -B tools/formula_parity.py 10000
	python3 -B tools/syntax_parity.py 5000
	python3 -B tools/archive_parity.py 500
	python3 -B tools/quick_parity.py 180
	python3 -B tools/definition_parity.py 10000
	python3 -B tools/scope_parity.py 10000

.PHONY: parity-scope
parity-scope: oracle
	$(CARGO) build --release --example scope_trace
	python3 -B tools/scope_parity.py

.PHONY: parity-definition
parity-definition: oracle
	$(CARGO) build --release --example definition_trace
	python3 -B tools/definition_parity.py

.PHONY: parity-quick
parity-quick: oracle
	$(CARGO) build --release --example picker_bench
	python3 -B tools/quick_parity.py

.PHONY: parity-archives
parity-archives: all
	python3 -B tools/archive_parity.py

.PHONY: parity-syntax
parity-syntax: oracle
	python3 -B tools/theme_styles.py --check
	$(CARGO) build --release --example syntax_trace
	python3 -B tools/syntax_parity.py
	$(CARGO) test --release --lib render::theme::syntax::tests -- --ignored

.PHONY: bench-workbook
bench-workbook: all | bench-output
	python3 -B tools/workbook_bench.py --json "$(BENCH_DIR)/workbook-bench.json"

.PHONY: parity-formula
parity-formula: all oracle
	python3 -B tools/formula_parity.py

.PHONY: parity-characters
target/hs-chars: tools/CharacterOracle.hs
	mkdir -p target/char-oracle
	ghc --make -O2 -outputdir target/char-oracle -o $@ $<

parity-characters: target/hs-chars
	$(CARGO) test --release --lib characters::tests::all_scalars -- --ignored

.PHONY: parity-regex
parity-regex: oracle
	$(CARGO) build --release --example regex_trace
	python3 -B tools/regex_parity.py

.PHONY: parity-retouch
parity-retouch: oracle
	$(CARGO) build --release --example retouch
	python3 -B tools/retouch_parity.py

.PHONY: parity-about
parity-about: oracle
	$(CARGO) test --release --test help -- --ignored

.PHONY: parity-width
parity-width:
	mkdir -p target/width-oracle
	ghc -O2 -XBangPatterns -i$(REFERENCE)/src -outputdir target/width-oracle -o target/hs-width tools/WidthOracle.hs
	$(CARGO) build --release --example width_trace
	python3 -B tools/width_parity.py

.PHONY: parity-vt
parity-vt: oracle
	$(CARGO) build --release --example vt_trace
	python3 tools/vt_parity.py
	python3 -B tools/vt_graphics.py

.PHONY: parity-lint
parity-lint: oracle
	$(CARGO) build --release --example lint_trace
	python3 tools/lint_parity.py

.PHONY: verify-rendering hintcheck
verify-rendering: check-artwork svg-icons pdf-parity pdf-images pdf-selection docx-charts docx-hostile fontcheck hintcheck
	python3 -B tools/hint_parity.py --reuse --all

hintcheck:
	$(CARGO) build --release --example hintcheck
	python3 -B tools/hint_parity.py

.PHONY: pty-svg svg-parity fontcheck svg-icons
pty-svg: all
	python3 tools/pty_svg.py

fontcheck:
	$(CARGO) run --release --example fontcheck -- /usr/share/fonts assets

svg-icons: svg-parity
	python3 tools/svg_icons.py

svg-parity:
	$(CARGO) build --release --example svgcheck
	python3 tools/svg_parity.py
.PHONY: pty-pdf pdf-parity pdf-images pdf-selection pdf-raster-bench
pty-pdf: all
	python3 tools/pty_pdf.py
	python3 tools/pty_pdf.py strip
	python3 -B tools/pty_pdf.py ligature
	python3 -B tools/pty_pdf_memory.py

pdf-parity:
	$(CARGO) build --release --example pdfcheck
	python3 tools/pdf_parity.py

pdf-raster-bench:
	$(CARGO) build --release --example pdfcheck
	python3 -B tools/pdf_raster_bench.py

pdf-selection: oracle
	$(CARGO) build --release --example pdfselect
	python3 -B tools/pdf_selection.py
pdf-images:
	$(CARGO) build --release --example pdfimagecheck
	python3 -B tools/pdf_images.py --generate

.PHONY: pty-docx docx-parity docx-charts docx-hostile
pty-docx: all
	python3 -B tools/pty_docx.py

docx-parity:
	$(CARGO) build --release --example docxcheck
	python3 -B tools/docx_parity.py

docx-charts: docx-parity
	python3 -B tools/docx_charts.py

docx-hostile:
	$(CARGO) build --release --example docxcheck
	python3 -B tools/docx_hostile.py
