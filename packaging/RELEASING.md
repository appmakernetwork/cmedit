# Releasing CMeDit

Every GitHub release ships the same three binary assets, built from one
static executable on the Debian build host (`-C target-feature=+crt-static`):

| Asset | For | Built by |
|---|---|---|
| `cmedit-<version>-linux-x86_64.tar.gz` | any Linux | `build-release.sh` |
| `cmedit_<version>-1_amd64.deb` | Debian, Ubuntu and derivatives | `build-deb.sh` |
| `cmedit-<version>-1.x86_64.rpm` | Fedora, RHEL/Rocky/Alma, openSUSE | `build-rpm.sh` |

The binary is fully static (`make static`), so neither package declares
library dependencies, and both install on distributions older than the build
host.

## Host setup (once)

```sh
sudo apt install fakeroot rpm     # dpkg-deb is already there; rpm provides rpmbuild
```

## Steps

1. Bump `version` in `Cargo.toml` (the scripts, `--version` and the About box
   read it), run `cargo check --offline` so `Cargo.lock` follows, and commit
   as `Version X.Y.Z`.
2. Run the gate. `make test-full` runs the suite in debug and release mode;
   the PTY suites drive the real binary:

   ```sh
   make lint windows-check test-full
   make pty pty-desktop pty-terminal pty-picture pty-folders pty-transfer pty-pdf pty-docx pty-svg
   ```

3. Build the assets from a clean tree:

   ```sh
   make release
   ```

   This links the binary once, then writes the tarball, `.deb` and `.rpm`
   into the project root and prints their sizes, SHA-256 sums and the upload
   command. Rebuilding a package after a packaging-only fix:
   `DEB_REVISION=2 make release` / `RPM_RELEASE=2 make release`.
4. Tag and push: `git tag vX.Y.Z && git push origin main vX.Y.Z`.
5. Write the notes and publish:

   ```sh
   gh release create vX.Y.Z --title 'CMeDit X.Y.Z' --notes-file NOTES.md \
       cmedit-X.Y.Z-linux-x86_64.tar.gz cmedit_X.Y.Z-1_amd64.deb cmedit-X.Y.Z-1.x86_64.rpm
   ```

   To add an asset to a release that already exists:
   `gh release upload vX.Y.Z <file>`.

## Install section for the release notes

End the notes with this, with the version filled in:

````markdown
## Install

**Debian / Ubuntu (amd64):**

```sh
sudo apt install ./cmedit_X.Y.Z-1_amd64.deb
```

**Fedora / RHEL / Rocky / Alma (x86_64):**

```sh
sudo dnf install ./cmedit-X.Y.Z-1.x86_64.rpm
```

**openSUSE (x86_64):**

```sh
sudo zypper install --allow-unsigned-rpm ./cmedit-X.Y.Z-1.x86_64.rpm
```

**Any Linux (x86_64):** unpack the tarball and put `cmedit` on your `PATH`. The binary is fully static.
````
