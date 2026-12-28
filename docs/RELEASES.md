# Versions and releases

Cockpit follows [SemVer 2.0.0](https://semver.org/). The version number in `Cargo.toml` is authoritative. Cargo passes it into the interface and `runpod-cockpit --version` at compile time via `CARGO_PKG_VERSION`. Git tags additionally carry a `v`.

The compatibility promise covers the documented start options, the public Rust interface and the readability of saved settings. The SDK and the `rp` CLI are versioned independently. An SDK update changes the Cockpit version according to its effect on Cockpit users.

| Change | During 0.x | From 1.0.0 |
|---|---|---|
| Compatible bug fix | 0.1.0 → 0.1.1 | 1.0.0 → 1.0.1 |
| Compatible feature | 0.1.0 → 0.2.0 | 1.0.0 → 1.1.0 |
| Incompatible change | next minor version with migration note | next major version |

## Publishing

1. Set the version in `Cargo.toml`, run `cargo check` and commit `Cargo.lock` with it. Add the changes and date to [CHANGELOG.md](../CHANGELOG.md).
2. Run `cargo fmt --check`, `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`. After UI changes, refresh the images with `cargo test --locked render_readme -- --ignored` and review them.
3. Build from a clean `main` with `cargo build --release --locked`. Compare `--version` with the planned tag and check `--demo`. On Linux, `sh tools/package-linux.sh` creates the native archive and `SHA256SUMS` in `target/dist/vX.Y.Z/`.
4. Tag the reviewed commit with `git tag -a vX.Y.Z -m 'Runpod Cockpit vX.Y.Z'` and push the tag. Attach the reviewed platform archives and `SHA256SUMS` to the GitHub release. Mark pre-releases such as `v0.2.0-rc.1` as pre-release.
5. Never overwrite published tags and binaries. Fixes get a new version.
