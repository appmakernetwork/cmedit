# Run from the repository root with make -f docs/plans/bench/scorecard.mk scorecard
include Makefile

.PHONY: scorecard
scorecard: cmedit dist-scorecard/bench
	python3 docs/plans/bench/scorecard.py --output dist-scorecard/results.json $(if $(BASELINE),--compare "$(BASELINE)")

dist-scorecard/bench: docs/plans/bench/Bench.hs $(SRC) $(PLATFORM_POSIX) $(CBITS_POSIX)
	mkdir -p dist-scorecard
	$(GHC) $(GHCJOBS) --make $< -isrc -iplatform/posix $(CBITS_POSIX) -o $@ \
	    -threaded -O2 $(RTSOPTS) -outputdir dist-scorecard $(PKGS_POSIX) $(EXTS) $(WARN)
