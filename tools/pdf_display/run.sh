#!/usr/bin/env bash
# Invoke from the CMeDit checkout on an idle Linux host.
set -euo pipefail
if (( $# == 0 )); then
    echo 'Usage: bash tools/pdf_display/run.sh NEW_RESULTS_DIR [--cpus 2,3,4,5] [--ssh-rounds 6]' >&2
    exit 2
fi
output=$(realpath -m "$1")
shift
mkdir "$output"
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
export REFERENCE=$(realpath "${REFERENCE:-../cmedit-haskell}")
S=$(mktemp -d /tmp/cpdf.XXXXXXXX)
export S
trap 'rm -rf -- "$S"' EXIT
export HOME="$S/home" XDG_CONFIG_HOME="$S/config" XDG_DATA_HOME="$S/data" XDG_STATE_HOME="$S/state"
export XDG_CACHE_HOME="$S/cache" XDG_RUNTIME_DIR="$S/run" TMPDIR="$S/tmp"
export CARGO_NET_OFFLINE=true PYTHONDONTWRITEBYTECODE=1 OPENBLAS_NUM_THREADS=1 LC_ALL=C.UTF-8 TZ=UTC
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY DBUS_SESSION_BUS_ADDRESS SSH_AUTH_SOCK TMUX ZELLIJ
unset WEZTERM_PANE KITTY_WINDOW_ID KITTY_LISTEN_ON WT_SESSION CMEDIT_SOCKET BASH_ENV ENV
ulimit -c 0
mkdir -m700 "$S"/{home,config,data,state,cache,run,tmp,base,bin,docs}
git archive b67ebbaf40eb3278d277ed06481765ddcec4654b | tar -xf - -C "$S/base"
for build in before current; do
    dir="$S/base"
    flags=(--cfg baseline)
    if [[ "$build" == current ]]; then dir=$PWD; flags=(); fi
    (cd "$dir" && cargo build -j4 --offline --locked --release --lib --bin cmedit --example pdfcheck)
    cp "$dir/target/release/cmedit" "$S/bin/$build"
    cp "$dir/target/release/examples/pdfcheck" "$S/bin/$build-pdfcheck"
    lib="$dir/target/release"
    rustc --edition=2024 -O tools/pdf_display/raster.rs "${flags[@]}" \
        --extern "cmedit=$lib/libcmedit.rlib" -L "dependency=$lib/deps" -o "$S/bin/$build-ppm"
done
cc -O2 -DFORMAT_TIMINGS tools/decoder_rss.c -o "$S/bin/meter"
cc -O2 tools/picture_bench/limited.c -o "$S/bin/limited"
python3 -B tools/pdf_display/make_inputs.py
python3 -B tools/pdf_display/measure.py "$output" "$@"
python3 -B tools/pdf_display/checks.py "$output"
python3 -B tools/pdf_display/report.py "$output"
