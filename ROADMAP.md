# Roadmap: LLM and ComfyUI Profiles as Standalone Add-ons

**Reference:** Rust `main`, archived `python-final` and local neighbouring projects. The milestones describe the target picture. For the commands currently available see the [README](README.md).

### Implementation status of the first delivery

| Area | Status | Next step |
|---|---|---|
| M0 | `runpod-rs`: shared profile types, catalog v1 and local reader | Schemas for actions, progress, errors and version negotiation |
| M1 | `runpod-rs` with `runpod-core`, `runpod-plugin-api`, `runpod-profile-cli` and `rp`; `runpod-plugins` (plugin folders `llm/` and `comfyui/`) pins a fixed revision, and both plugin families are served by the single `rp` binary. | Clarify releases of the shared crates; service and tunnel checks |
| M2 | Manifest-based [profile packages](docs/PLUGINS.md) for LLM and ComfyUI with their own workspace per account. | Version negotiation for additional runtimes |
| M3/M4 | Profile catalog, renaming, pod and volume assignment, HTTP service check and tunnel monitoring natively in Rust. Start, repair, in-place switch and stop via `runpod-workflows` with system OpenSSH, without a local shell. | End-to-end tests with real resources per operating system and engine, including `stopAt` and S3 copy. |
| M5 | Planned | Verify native packages on all target platforms |

The shared libraries live in `reglev/runpod-rs`. The Cockpit and the plugin repository depend on it via Git revisions; no shared workspace is needed locally. The manifests in `runpod-plugins` (`llm/` and `comfyui/`) describe the later package structure and do not trigger any program execution themselves. The repositories are public; Cargo fetches `runpod-rs` over HTTPS without credentials, whereas SSH is used only to reach Runpod pods.

## Architectural principle: complement `runpodctl`

For general infrastructure tasks the [official CLI `runpodctl`](https://github.com/runpod/runpodctl) remains the first choice. Before every larger extension we check which functions Runpod already offers. Our own commands pay off above all for cross-project workflows such as verified migrations or diagnosing a failed model start.

Cockpit and profile CLI access the API directly via `runpod-core`. This makes them self-sufficient. We do not aim for a complete replica of the official CLI. The shared crates live in the repository `reglev/runpod-rs`; the plugin repository uses a fixed revision of it.

## Binding goal: native Rust CLI from M1

The `rp` CLI is developed in Rust from the start. Both plugin families (LLM and ComfyUI) are served by the single `rp` binary (crate `rp` in `reglev/runpod-rs`); the plugin folders in `runpod-plugins` ship only manifests, examples and templates. `rp` runs without Cockpit, Python, Bash or `runpodctl` as a runtime requirement and detects from the profiles below `--root` (default: current directory) whether the workspace is an LLM or ComfyUI project. The previous scripts serve as reference and remain usable separately. No shell wrapper as a first stage.

- **Target platforms:** Linux x86_64/ARM64, macOS Apple Silicon/Intel and Windows x64 (MSVC). Native CI jobs for Linux, macOS and Windows from M1; build further architectures separately and state the actual test status.
- **Tooling:** `clap` for arguments and help, `serde`/`serde_json` for the contract, `tokio` for asynchronous flows. Shared types in a small versioned `runpod-plugin-api` crate without GUI dependencies. CLI builds must not build iced.
- **Portability:** `PathBuf` and native configuration paths, Windows `.exe` in plugin resolution, UTF-8 and CRLF in profiles, tests with spaces and umlauts. Operating-system keychain via the vault abstraction. Test cancellation, process management and locking on all three systems.
- **System dependencies:** SSH and tunnels via an interchangeable interface; where system OpenSSH is required, `doctor` checks its availability. Local Linux specifics such as `systemd`, `/dev/shm` and `rrsync` are not a prerequisite for profile operation. Clearly separate remote commands on Linux pods from local requirements. Flag unsupported extras individually.
- **Delivery:** A self-contained CLI archive per target platform with binary, manifest, example profile, checksums and quick-start guide. Already from M1, verify `--help`, `doctor`, `profiles list --json` and a simulated status on clean systems without an installed Cockpit.

## Architectural decision

Both plugin families are served by the single, independently installable `rp` CLI; each plugin folder ships a small `runpod-plugin.toml`. For known profile families the Cockpit uses the same Rust controller directly as the CLI. External process adapters are a later stage. The same commands work in the terminal, in scripts and in CI without an installed Cockpit. No running desktop app, no central HTTP server and no dynamic Rust library required.

**Unify:** commands, profile identity, states, errors, progress and the meaning of actions. **Keep project-specific:** configuration format, engines, model provisioning, tunnels, workflows and batch processing. Existing profiles stay where they are.

| Building block | Responsibility |
|---|---|
| `runpod-core` (in `runpod-rs`, `crates/core`; formerly the UI-independent services of the Cockpit) | REST v2, accounts, vault, pod and volume actions, container status, migration and S3. Usable as a versioned Rust crate without iced. |
| `runpod-plugins/llm` | LLM profiles served by `rp`, Strata, llama.cpp, vLLM, Ollama, model status, tunnel and confirmed engine switch. |
| `runpod-plugins/comfyui` | ComfyUI profiles served by `rp`, service readiness, later batch and resume. |
| Cockpit | Register add-ons, select account and profile, check and confirm actions, show progress, assign resources across groups. General pod and volume management stays in the base program. |
| `rp` CLI | Shared account management and existing status queries. New commands only where they offer concrete added value over `runpodctl`. |

The protocol is the binding interface. A shared Rust crate is an opportunity for reuse, not a requirement for third parties. Catalog v1 and its schemas live in `runpod-rs`. Projects test against a fixed revision, without a neighbouring checkout.

## 1. Existing state and migration boundaries

| Python group | Project | Sources and particularities |
|---|---|---|
| LLM profiles | `../runpod-plugins/llm` | `conf/*/config.env` and root `config.env`; `.active-conf`, model and tunnel status, optional in-place switch. |
| ComfyUI profiles | `reglev/runpod-plugins` (`comfyui/`) | `conf/*/config.env`; `.active-conf`, service status, batch and resume. The earlier copy under `reglev/runpod/comfyui` is kept as legacy. |

Both plugin families already have `up.sh`, `status.sh` and `down.sh` with `--conf`. Both `down.sh` scripts call **`pod remove`**. Cost watchdogs and `--auto-down` can also remove pods. `up.sh` can create resources and change the active configuration. Therefore no direct mapping of `down.sh` to "Stop" and no unchecked execution of `up.sh` from the GUI.

The previous shell commands remain usable on their own. Transitional adapters may require their dependencies such as Bash and `runpodctl` for the previous terminal operation. The new Cockpit live path uses REST v2 directly via the core and does not need `runpodctl`. Separate project logic step by step from provisioning and account access. Report already running cost watchdogs before taking over; do not take over while automatic deletion is unresolved.

## 2. Shared CLI v1

Examples for both plugin families, each with an explicit profile and, for live actions, an explicit account:

```bash
rp profiles list
rp status --profile llama-local --account work --json
rp start --profile llama-local --dry-run --json
rp start --profile llama-local --account work
rp repair-tunnel --profile llama-local --account work
rp profiles list --json
rp status --profile 4090 --account work
rp start --profile 4090 --account work
rp stop --profile 4090 --account work
```

- **Mandatory for read-only add-ons:** `describe`, `doctor`, `profiles list`, `status`. `profiles list` works offline. `doctor` checks local prerequisites without making changes. No parsing of translated terminal text.
- **Optional by capability:** `plan`, `start`, `stop`, `repair-tunnel`, `switch-engine`, `profiles rename`, `batch run`, `batch resume`. The Cockpit only offers actions that are declared and available on the platform. General deletion stays in the resources area. `repair-tunnel` and `switch-engine` remain LLM-only.
- Standard output for humans; `--json` returns exactly one machine-readable result. For longer actions `--events` emits line-wise JSON with `request_id`, a running sequence number, phase and exactly one completion (`result` or `error`). Diagnostic output separated and sanitised. Check time limit, output size and protocol version.
- Stable error codes such as `CAPACITY_UNAVAILABLE`, `PROFILE_CONFLICT`, `ACCOUNT_MISMATCH`, `OUTCOME_UNKNOWN`; exit code 0 for a successful query, even if the service is stopped. Do not interpret unknown states as "off". The Cockpit translates codes into DE/EN/ES.
- `plan` is side-effect free and names account, profile, affected IDs, new resources, storage impact, costs where known and any service interruptions. GUI and interactive CLI confirm the same plan. In machine mode only with a confirmed plan hash, re-checked before execution; on deviation, plan again. No interactive prompts in the plugin process.

Example manifest for the first, read-only version:

```toml
protocol = 1
id = "runpod.llm"
name = "LLM Profile"
# `executable` is optional and not used for execution; `rp` serves all plugin families.
capabilities = ["profiles.list", "status", "doctor"]
```

Example of a successful status query with the tunnel still missing:

```json
{
  "protocol": 1, "plugin": "runpod.llm", "profile": "llama-local",
  "account": "work", "pod_id": "examplepod", "volume_ids": ["examplevol"],
  "engine": "llama.cpp", "container": "ready", "service": "ready",
  "tunnel": "missing", "storage": "ok", "actions": ["repair.tunnel"]
}
```

The resource ID and the container status are reconciled with the core. Only a positive container runtime, a reachable service and, where required, a tunnel yield "Ready". ComfyUI reports `tunnel: not_required`. Missing data is reported as `unknown`. When storage is full, lead to the matching volume view.

## 3. Execution and accounts

1. **Registration:** Select a project folder or an installed manifest. Read known neighbouring paths and `RUNPOD_COCKPIT_PROJECTS` as import suggestions. Never start programs automatically from discovered folders. Execute only explicitly enabled local add-ons, validate paths, pass arguments without a shell. A local process is not a sandbox.
2. **Identity:** Account ID, plugin ID and a stable profile ID form the key. Display name and directory path are mutable. Mark the root profile unambiguously. Assignment via confirmed resource IDs; name similarity or a shared volume alone are not enough. On ambiguity, assign manually.
3. **Authentication:** The standalone CLI can set up and select an account itself via the shared core. In the Cockpit the key stays with the host: the local profile description and resource plan come from the plugin, REST actions are executed by the host. For GUI mode, provide separate `--host-managed` calls with a sanitised resource status via stdin and project-specific steps on the confirmed pod. No second provisioning by the plugin. Temporary accounts work without being stored. No keys in arguments, manifests, events or logs; never write `~/.runpod/config.toml`.
4. **Shared flow:** Standalone, the CLI orchestrates the same plan with the embedded core. In the GUI the host orchestrates and calls the project phases individually. `stop` only stops; if the stop action is missing, it is unavailable. Deletion requires typing the displayed resource name. No automatic deletion on cancel, error, switch or migration.
5. **Concurrency:** GUI and CLI use shared local locks per account and affected resource, including shared volumes. Re-read the live state before changes. On cancellation, show resources already created. On an unclear outcome, reconcile first, never blindly re-create. Only one instance controls retry and migration.

## 4. Implementation in milestones

| Milestone | Implementation | Acceptance |
|---|---|---|
| **M0 – Contract** | Check both plugin families for implicit changes, cost watchdogs, platform requirements and status fields. Define CLI v1 schemas, examples and test data. | Both plugin families can implement the same contract; stopping and removing are clearly separated. |
| **M1 – Native Rust CLI** | Implement the single `rp` Rust binary with manifests per plugin folder, `describe`, `doctor`, `profiles list` and read-only status. Already extract the shared contract types and the read-only REST/vault core without iced. Read configuration as data, do not execute it as shell code. | Both lists match `python-final`, including the root profile. Native CI on Linux, macOS and Windows; usable without Cockpit and without write access to project files. |
| **M2 – Native profile view** | Plugin registry and process adapter outside iced; live tab "Profiles" with group, profile, engine, pod, GPU, volume, DC, service status and endpoints. Linking from pods and volumes. | Groups selectable independently. Last selection stored per account and group, `.active-conf` only an initial suggestion. "Go to active profile" changes only the selection. Demo stays simulated. |
| **M3 – First writing live flow** | Extend the shared core with writing actions. LLM with one engine as pilot: plan → confirmation → pod ready → start service → tunnel if needed → status → stop. | The same action works via CLI without GUI and via GUI without `runpodctl`. No double start, no resource loss, clear errors on CUDA or capacity. |
| **M4 – Both groups complete** | Further LLM engines, targeted repair, confirmed in-place switch, ComfyUI start and service check. Profile renaming in the respective plugin folder including references and `.active-conf`. | Profile conflicts detected across group boundaries; switch only with a compatible pod and an unambiguous volume. Renaming preserves the assignment and is revertible on errors. |
| **M5 – Distribution and extensions** | Native packages per platform, installation guide, example plugin, compatibility matrix. Optional `rp` extensions, ComfyUI batch/resume and further projects. | Fresh installation of the CLI tested without Cockpit. Missing platform functions are clearly shown; incompatible plugins do not block the base program. |

## 5. Test strategy and first delivery

- Shared contract tests for both plugin families: valid and faulty responses, unknown version, missing tools, timeout, process abort, no secrets. GUI simulations with fake plugins for all three languages and themes.
- Offline cases: same profile name in two groups, root profile, wrong account, competing starts, missing tunnel, service not yet ready, full volume, cost watchdog, aborted creation and unsupported stop.
- Only after offline acceptance, a limited live test with separate test resources within the agreed total budget of 2 USD, if still available. Document costs and remaining resources. No automatic deletions.

**First delivery: M0–M2 for both plugin families.** This allows real profiles to be selected and checked in the native `rp` CLI and in the Cockpit while the existing scripts remain usable. In M0 define the publication of the shared Rust crates, before M3 select the LLM pilot engine.

## 6. Ideas beyond the profile milestones

These ideas concern the base program and the SDK, not the profile add-ons. They came up while testing 0.3.0 and are not scheduled. Each one is a separate piece of work.

### Trust the system certificate store

- **Why:** Behind a proxy that inspects TLS (seen with Zscaler), the Cockpit reports "Could not reach the Runpod API". `runpod-core` builds `reqwest` with `rustls-tls`, which uses built-in root certificates and ignores the certificate store of the operating system. The proxy certificate is rejected with `UnknownIssuer`. The error comes and goes when only IPv4 or only IPv6 is inspected. The handbook describes the symptom under [Troubleshooting](docs/HANDBOOK.md#troubleshooting).
- **Proposal:** In `runpod-rs`, switch `reqwest` to `rustls-tls-native-roots`, then raise the pinned revision in the Cockpit. Report a rejected certificate as its own error instead of "unreachable".
- **To weigh:** The program then trusts everything in the system store, so an inspecting proxy can read the traffic that carries the API key.

### Find every template

- **Why:** The image picker does not show all templates. "Popular" loads only the first 100 community templates, because `Runpod::templates` requests a single page, while "Curated" pages through all official and verified ones. The search filters only what is loaded. Templates that do not fit the chosen GPU are hidden without a hint.
- **Proposal:** Page through the community templates in `runpod-rs`, or pass the search term to the server if the API supports it. In the Cockpit, show how many templates are hidden for the chosen GPU.
- **Open:** Whether private templates of the account are available through the same endpoint.

### Minimum CUDA version when creating a pod

- **Why:** An image can require a newer CUDA version than the host offers, for example CUDA 13.2. Today this shows only after the paid start has failed, when the Cockpit reads `cuda>=…` from the host error. The limit comes from the driver of the individual host, not from the GPU model, so a fixed list per GPU model would be inaccurate.
- **Proposal:** Estimate the requirement from the image name (`cuda12.8`, `cu128`), offer it as an editable field in the form and pass it to Runpod as `minCudaVersion`, as the migration already does. If no host matches, the existing capacity retry applies. A small built-in list can cover known images whose name does not state the version.
- **Open:** Whether the API accepts `minCudaVersion` for a regular deploy in the same way as for a migration.

### Favorites for pod configurations

- **Why:** The same combinations of GPU, image or template and settings are created again and again.
- **Decided:** A hand-maintained list is enough to start with. A favorite keeps the settings as they are in the form when it is saved, including the data center. The list appears at least in the overview.
- **Proposal:** Save from the review step. A click on a favorite opens the form filled in and goes to the review; creating the pod remains a second, confirming click, because prices and availability may have changed and nothing paid is created without confirmation. Store the list per account next to the other preferences.
- **Open:** What happens when the GPU type, data center, template or volume of a favorite no longer exists; renaming, ordering and removing; whether the demo shows sample favorites.
