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
3. Build from a clean `main` with `cargo build --release --locked`. Compare `--version` with the planned tag and check `--demo`. `tools/package.sh` creates the archive for the host platform and `SHA256SUMS` in `target/dist/vX.Y.Z/`; it refuses a version without changelog entry.
4. Tag the reviewed commit with `git tag -a vX.Y.Z -m 'Runpod Cockpit vX.Y.Z'` and push the tag. The workflow `.github/workflows/release.yml` then builds Linux (x86-64), macOS (Apple Silicon and Intel, archive plus app bundle) and Windows (x86-64) with the same script, merges the checksums and publishes the GitHub release with the changelog section as notes. A pre-release suffix (`v0.2.0-rc.1`) marks it as pre-release. A manual run of the workflow (`workflow_dispatch`) builds the archives as workflow artifacts without a release. The binaries are not code-signed.
5. Never overwrite published tags and binaries. Fixes get a new version.
