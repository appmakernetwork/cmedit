#!/usr/bin/env bash
#
# Build every binary asset a GitHub release ships, from one static build:
#
#   cmedit-<version>-linux-<arch>.tar.gz   any Linux: the static binary,
#                                          man page, README and LICENSE
#   cmedit_<version>-<rev>_<debarch>.deb   Debian / Ubuntu  (build-deb.sh)
#   cmedit-<version>-<rel>.<arch>.rpm      Fedora / RHEL / openSUSE (build-rpm.sh)
#
# The binary is linked once (`make static`, which links twice internally) and
# the package scripts reuse it with NO_BUILD=1, so all three assets carry the
# identical executable. Needs dpkg-deb + fakeroot and rpmbuild (Debian: `sudo
# apt install fakeroot rpm`); it checks for them before the long build.
#
# Usage:  packaging/build-release.sh        (or: make release)
# Output: the three files above in the project root, plus the upload command.
# Release steps: packaging/RELEASING.md.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT"

VERSION="$(sed -n 's/^version: *\([0-9.]*\).*/\1/p' cmedit.cabal | head -1)"
ARCH="$(uname -m)"
DEBARCH="$(dpkg --print-architecture)"
DEB_REVISION="${DEB_REVISION:-1}"
RPM_RELEASE="${RPM_RELEASE:-1}"

if [ -z "$VERSION" ]; then
    echo "error: could not read version from cmedit.cabal" >&2
    exit 1
fi

missing=""
for tool in dpkg-deb fakeroot rpmbuild; do
    command -v "$tool" >/dev/null 2>&1 || missing="$missing $tool"
done
if [ -n "$missing" ]; then
    echo "error: missing:$missing (on Debian/Ubuntu: sudo apt install fakeroot rpm)" >&2
    exit 1
fi

if [ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]; then
    echo ">> warning: the working tree has uncommitted changes; they will be in the binary"
fi

TARDIR="cmedit-${VERSION}-linux-${ARCH}"
TARBALL="${TARDIR}.tar.gz"
DEB="cmedit_${VERSION}-${DEB_REVISION}_${DEBARCH}.deb"
RPM="cmedit-${VERSION}-${RPM_RELEASE}.${ARCH}.rpm"

echo ">> Release $VERSION: building the static binary"
make -C "$ROOT" static
if ! file "$ROOT/cmedit" | grep -q 'statically linked'; then
    echo "error: make static did not produce a static ./cmedit" >&2
    exit 1
fi

# --- tarball -------------------------------------------------------------------
echo ">> $TARBALL"
STAGE="$ROOT/dist-release"
rm -rf "$STAGE"
install -d "$STAGE/$TARDIR"
install -m 0755 "$ROOT/cmedit"         "$STAGE/$TARDIR/cmedit"
install -m 0644 "$SCRIPT_DIR/cmedit.1" "$STAGE/$TARDIR/cmedit.1"
install -m 0644 "$ROOT/README.md"      "$STAGE/$TARDIR/README.md"
install -m 0644 "$ROOT/LICENSE"        "$STAGE/$TARDIR/LICENSE"
rm -f "$ROOT/$TARBALL"
tar -C "$STAGE" --sort=name --owner=0 --group=0 --numeric-owner \
    -czf "$ROOT/$TARBALL" "$TARDIR"

# --- packages ------------------------------------------------------------------
echo ">> $DEB"
NO_BUILD=1 DEB_REVISION="$DEB_REVISION" "$SCRIPT_DIR/build-deb.sh" >/dev/null
echo ">> $RPM"
NO_BUILD=1 RPM_RELEASE="$RPM_RELEASE" "$SCRIPT_DIR/build-rpm.sh" >/dev/null

for f in "$TARBALL" "$DEB" "$RPM"; do
    [ -f "$ROOT/$f" ] || { echo "error: $f was not produced" >&2; exit 1; }
done

echo
echo ">> Release assets:"
( cd "$ROOT" && ls -l "$TARBALL" "$DEB" "$RPM" && sha256sum "$TARBALL" "$DEB" "$RPM" )
echo
echo ">> Upload (after tagging v$VERSION; see packaging/RELEASING.md):"
echo "   gh release create v$VERSION --title 'CMeDit $VERSION' --notes-file NOTES.md \\"
echo "       $TARBALL $DEB $RPM"
