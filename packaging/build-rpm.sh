#!/usr/bin/env bash
#
# Build an RPM package (.rpm) for cmedit, for Fedora, RHEL and its rebuilds
# (Rocky, Alma), openSUSE and other rpm-based distributions.
#
# The release binary is fully static, so the package carries no library
# dependencies and one .rpm installs on every rpm-based x86_64 distribution.
# rpmbuild only repackages the already-built binary: the spec's %install
# copies prebuilt files out of SOURCES, and nothing is compiled under rpm.
#
# Needs `rpmbuild`, which Debian/Ubuntu ship in the `rpm` package
# (`sudo apt install rpm`). On a Debian host rpmbuild is only a writer of the
# file format; it needs no rpm database and changes nothing on the system.
#
# Usage:  packaging/build-rpm.sh
#         NO_BUILD=1 packaging/build-rpm.sh   # reuse ./cmedit from `make static`
#         CMEDIT_BIN=path/to/cmedit packaging/build-rpm.sh   # package that binary
# Output: cmedit-<version>-<release>.<arch>.rpm in the project root.

set -euo pipefail

# --- locate the project root (parent of this script's directory) -------------
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$ROOT"

# --- package identity --------------------------------------------------------
PKG=cmedit
VERSION="$(sed -n 's/^version = "\([0-9.]*\)".*/\1/p' Cargo.toml | head -1)"
RELEASE="${RPM_RELEASE:-1}"
ARCH="$(uname -m)"          # rpm's spelling: x86_64, aarch64 (not amd64/arm64)
PACKAGER="Benjamin Marsh <benmarshnz@gmail.com>"

if [ -z "$VERSION" ]; then
    echo "error: could not read version from Cargo.toml" >&2
    exit 1
fi
if ! command -v rpmbuild >/dev/null 2>&1; then
    echo "error: rpmbuild not found (on Debian/Ubuntu: sudo apt install rpm)" >&2
    exit 1
fi

RPMNAME="${PKG}-${VERSION}-${RELEASE}.${ARCH}.rpm"
TOP="$ROOT/dist-rpm"

echo ">> Building $PKG $VERSION-$RELEASE for $ARCH (rpm)"

# --- build the optimized binary ----------------------------------------------
# Fully static, for the same reason as the .deb: the package must install on
# distributions with an older glibc than the build machine (RHEL 8 has 2.28).
BIN="${CMEDIT_BIN:-$ROOT/cmedit}"
if [ -z "${NO_BUILD:-}" ] && [ -z "${CMEDIT_BIN:-}" ]; then
    make -C "$ROOT" static
fi
if ! file -L "$BIN" | grep -Eq 'statically linked|static-pie linked'; then
    echo "error: $BIN is not statically linked (run: make static)" >&2
    exit 1
fi

# --- rpmbuild tree -----------------------------------------------------------
rm -rf "$TOP"
install -d "$TOP"/{SOURCES,SPECS,BUILD,RPMS,SRPMS}
install -m 0755 "$BIN"                  "$TOP/SOURCES/cmedit"
install -m 0644 "$SCRIPT_DIR/cmedit.1"  "$TOP/SOURCES/cmedit.1"
install -m 0644 "$ROOT/LICENSE"         "$TOP/SOURCES/LICENSE"
install -m 0644 "$ROOT/README.md"       "$TOP/SOURCES/README.md"

# rpm changelog dates are "Day Mon DD YYYY" in the C locale.
CHANGELOG_DATE="$(LC_ALL=C date '+%a %b %d %Y')"

# --- spec file ---------------------------------------------------------------
# - debug_package nil: no -debuginfo subpackage (the binary is pre-stripped).
# - _build_id_links none: no /usr/lib/.build-id symlinks, which would make the
#   package conflict with anything else that happens to share a build id.
# - AutoReqProv no: a static binary needs nothing, and the dependency scanner
#   of the *build* host must not decide what the *target* host requires.
# - __os_install_post empty: the binary and man page are shipped as staged;
#   brp-strip would run the host's strip over a finished binary for no gain.
# - xz payload: readable by every rpm still in service (zstd needs rpm >= 4.14
#   built with zstd), and about the same size as the .deb.
cat > "$TOP/SPECS/$PKG.spec" <<EOF
%global debug_package %{nil}
%global _build_id_links none
%global __os_install_post %{nil}
%global _binary_payload w9.xzdio

Name:           $PKG
Version:        $VERSION
Release:        $RELEASE
Summary:        From-scratch terminal text editor in Rust
License:        GPL-3.0-only
URL:            https://github.com/appmakernetwork/cmedit
Packager:       $PACKAGER
Source0:        cmedit
Source1:        cmedit.1
Source2:        LICENSE
Source3:        README.md
AutoReqProv:    no

%description
CMeDit is a modeless terminal text editor written from first principles in
Rust, a cross between Microsoft's Edit (msedit) and GNU nano. It offers a
drop-down menu bar, real mouse support, system-clipboard integration, syntax
highlighting and a CSV/TSV table view.

No TUI framework is used: raw-mode terminal control, the input parser, the
diff-based renderer and the menus are built directly on VT/ANSI escape
sequences and the POSIX termios API.

%prep

%build

%install
install -D -m 0755 %{SOURCE0} %{buildroot}%{_bindir}/cmedit
install -d %{buildroot}%{_mandir}/man1
gzip -9 -n -c %{SOURCE1} > %{buildroot}%{_mandir}/man1/cmedit.1.gz
install -D -m 0644 %{SOURCE2} %{buildroot}%{_licensedir}/%{name}/LICENSE
install -D -m 0644 %{SOURCE3} %{buildroot}%{_docdir}/%{name}/README.md

%files
%{_bindir}/cmedit
%{_mandir}/man1/cmedit.1.gz
%license %{_licensedir}/%{name}/LICENSE
%doc %{_docdir}/%{name}/README.md

%changelog
* $CHANGELOG_DATE $PACKAGER - $VERSION-$RELEASE
- Release $VERSION.
EOF

# --- build the .rpm ----------------------------------------------------------
# --target pins the arch (Debian's rpm would otherwise guess from dpkg's
# naming); --nodeps skips the BuildRequires check against an rpm database the
# Debian host does not have.
rpmbuild -bb --nodeps \
    --target "$ARCH-linux" \
    --define "_topdir $TOP" \
    --define "_licensedir /usr/share/licenses" \
    "$TOP/SPECS/$PKG.spec" >"$TOP/rpmbuild.log" 2>&1 \
    || { cat "$TOP/rpmbuild.log" >&2; exit 1; }

rm -f "$ROOT/$RPMNAME"
cp "$TOP/RPMS/$ARCH/$RPMNAME" "$ROOT/$RPMNAME"

echo ">> Wrote $RPMNAME"
echo
rpm -qip "$ROOT/$RPMNAME" 2>/dev/null || true
echo
rpm -qlp "$ROOT/$RPMNAME" 2>/dev/null || true
echo
echo ">> Requires:"
rpm -qp --requires "$ROOT/$RPMNAME" 2>/dev/null || true
