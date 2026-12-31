#!/bin/sh
# Run from the project root. Create a disposable source copy of the
# optimized editor used for the PDF allocator follow-up.
set -eu
dest=${1:?supply a new directory for the control build}
mkdir -- "$dest"
mkdir -p "$dest/docs" "$dest/examples" "$dest/tests/original"
cp -R build.rs Cargo.toml Cargo.lock src assets "$dest/"
cp examples/format_io.rs examples/format_memory.rs "$dest/examples/"
cp tests/original/allocation.rs "$dest/tests/original/"
git archive b67ebbaf40eb3278d277ed06481765ddcec4654b -- \
    docs/manual.md src/app/display.rs src/app/journal.rs \
    src/app/loader.rs src/app/store.rs src/app.rs \
    src/browser.rs src/buffer/mod.rs src/buffer/rope.rs \
    src/buffer/tests.rs src/csv/cell.rs src/csv/edit.rs \
    src/csv/mod.rs src/csv/spelling.rs src/csv/view.rs \
    src/dialog.rs src/document.rs src/editor/activity.rs \
    src/editor/find.rs src/editor/lifecycle.rs src/editor/picker.rs \
    src/editor/tree.rs src/editor/workspace.rs src/editor.rs \
    src/encoding.rs src/file/stream.rs src/file.rs \
    src/formats/deflate/graphics.rs src/formats/deflate/literals.rs src/formats/deflate.rs \
    src/formats/image/gif.rs src/formats/image/jpeg/bands.rs src/formats/image/jpeg/mod.rs \
    src/formats/image/jpeg/pipeline.rs src/formats/image/jpeg/transform.rs src/formats/image/png.rs \
    src/formats/image/webp/vp8.rs src/formats/office.rs src/formats/zip/listing.rs \
    src/formats/zip.rs src/input.rs src/platform/clipboard.rs \
    src/platform/procstat.rs src/render/graphics/animation.rs src/render/graphics/sixel.rs \
    src/render/graphics.rs src/render/mod.rs src/render/screen.rs \
    src/render/transport.rs src/search.rs src/settings.rs |
    tar -xf - -C "$dest"
patch="$PWD/docs/benchmarks/session/restore-shared.patch"
(cd "$dest" && git apply "$patch")
