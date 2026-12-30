# Changelog

Versions follow [Semantic Versioning](https://semver.org/). The earlier Python version is archived as [`python-final`](https://github.com/reglev/runpod-cockpit/tree/python-final).

## [0.3.0] – 2026-12-30

- The interface starts in English until a language is chosen; it used to start in German. A saved choice is kept.
- When SSH itself fails (exit code 255), the console adds a hint about registering the key or choosing another identity; the handbook has a new Troubleshooting section.
- The SSH console no longer fails silently when the first terminal found exits at once: the next one is tried, Windows Terminal is used under WSL, and a notice appears if none starts.
- Under WSL the window opens through X11. WSLg's Wayland compositor could crash on the first click and end the Cockpit.
- An unreadable plugin registry or profile selection is no longer replaced by an empty one. Preferences that cannot be read or saved are reported on stderr.
- Internal restructuring without a change to the interface: per-area event handlers for the live dashboard, typed IDs and pod states, `Debug` on every type and a lint policy in `Cargo.toml`.

## [0.2.2] – 2026-12-29

- `--demo` and **Open demo** now use the regular dashboard with synthetic pods, volumes, GPU offers, profiles and plugins. Demo actions update only in-memory state and never touch projects, the filesystem, the vault or Runpod services.
- Share the GPU-capacity retry policy across pod creation, starting stopped pods and profile workflows (same 30 s default and 5–3600 s clamp). Pod creation retries explicit capacity refusals with a visible countdown and **Cancel retries**.

## [0.2.1] – 2026-12-28

First published release of the 0.2 line. The tag v0.2.0 exists, but its release was never published because GitHub could not assign macOS arm64 runners; 0.2.1 contains everything listed under 0.2.0 below.

- Both macOS archives are built on the Intel runner; the Apple Silicon build is cross-compiled.
- README screenshots show the English UI and the current version.

## [0.2.0] – 2026-12-28

- Add local profile packages via `runpod-plugin.toml`, choose a workspace and store the assignment per account.
- Native start, repair and stop workflows for LLM and ComfyUI with the system OpenSSH. The configured cost guard uses Runpod's `stopAt` instead of a local timer.
- Mark running profiles and open them directly from the status banner. The tunnel is monitored between full status checks.
- Switch compatible LLM engines on the same pod after confirmation. Pod removal only after typing the displayed name.
- Migration directly on the pod with available target offers or separately on the network volume with location choice and S3 copy. The source is kept.
- The profile CLIs `runpod-llm` and `runpod-comfyui` are replaced by the single `rp` binary from `runpod-rs`; the plugin packages live in `reglev/runpod-plugins`. Documentation is English only.
- Prebuilt releases for Linux, macOS (archive and app bundle) and Windows via the release workflow; `tools/package.sh` replaces the Linux-only script. CI with format, Clippy, tests on three platforms, gitleaks and `cargo audit`; Git hooks with a required secret scan.

## [0.1.0] – 2026-12-27

First versioned Rust release of Runpod Cockpit.

- Native desktop interface with three themes and English, German and Spanish UI.
- Offline demo via `--demo`, version display in the window and via `--version`.
- Account management with optional system keychain and read-only use of the `runpodctl` configuration.
- GPU search, templates, pod and network volume management via the Runpod API.
- Container start with layer progress, CUDA diagnostics, SSH and HTTPS access.
- Manual GPU selection and optional migration on missing capacity. Local disk copy is experimental.
- Read-only display of local LLM and ComfyUI profiles.

[0.2.2]: https://github.com/reglev/runpod-cockpit/releases/tag/v0.2.2
[0.2.1]: https://github.com/reglev/runpod-cockpit/releases/tag/v0.2.1
[0.2.0]: https://github.com/reglev/runpod-cockpit/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/reglev/runpod-cockpit/releases/tag/v0.1.0
