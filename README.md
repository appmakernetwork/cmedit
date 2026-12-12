# CMeDit Rust

An incremental GPL-3.0-only Rust port of Benjamin Marsh's CMeDit terminal
editor. The Haskell implementation is the behavioural reference. This
repository builds offline with Cargo and no third-party Rust dependencies.

Run `make test` for unit tests, `make lint` for formatting and Clippy,
`make windows-check` for a Windows cross-target type check. Use
`REFERENCE=/path/to/cmedit make oracle` to compile the optional Haskell
reference driver into this repository's target directory. The inventory in
`docs/parity` records upstream file hashes, dependencies and literal check
names. The check names are an index, not a count of passed or ported tests.
