# Runpod Cockpit

**Find a GPU. Keep an eye on costs. Manage pods and profiles natively.**

Runpod Cockpit is a native desktop app for Linux, macOS and Windows. It brings
GPU availability, hourly prices, pod and volume management, container
diagnostics and local LLM/ComfyUI profiles into one window. Live management
uses the Runpod API v2 directly; normal operation needs neither Python nor
`runpodctl`. The user interface is available in **English, German and
Spanish**.

[**Download**](https://github.com/reglev/runpod-cockpit/releases/latest) ·
[Quick start](#quick-start) ·
[Handbook](docs/HANDBOOK.md) · [Changelog](CHANGELOG.md) ·
[Roadmap](ROADMAP.md)

![Overview with balance, hourly compute costs, three pods and their network volumes](docs/images/overview.png)

*The screenshots show the real interface with sample data. Prices and
availability are not live offers.*

## Quick start

Prebuilt binaries for Linux, macOS and Windows are attached to every
[GitHub release](https://github.com/reglev/runpod-cockpit/releases/latest),
together with `SHA256SUMS`. No Rust, Python or `runpodctl` is needed to run
them. **The demo needs no API key and causes no Runpod costs.**

### Linux · x86-64

```bash
tar -xzf runpod-cockpit-v*-x86_64-unknown-linux-gnu.tar.gz
cd runpod-cockpit-v*-x86_64-unknown-linux-gnu
./runpod-cockpit --demo
```

Saved accounts need an unlocked Secret Service (GNOME Keyring or KWallet);
without one the Cockpit runs, but cannot store API keys. Under WSL the window
opens through X11, because WSLg's Wayland compositor can crash on a click.

### macOS · Apple Silicon and Intel

Download `runpod-cockpit-v*-aarch64-apple-darwin.app.zip` (Apple Silicon) or
`…-x86_64-apple-darwin.app.zip` (Intel), unzip it and move `Runpod Cockpit.app`
to `Applications`. The releases are not code-signed, so the first start needs
right-click > Open (or `xattr -d com.apple.quarantine "/Applications/Runpod
Cockpit.app"`). The `.tar.gz` of the same name contains the bare binary for
the terminal: `./runpod-cockpit --demo`.

### Windows · x86-64

Download `runpod-cockpit-v*-x86_64-pc-windows-msvc.zip`, unpack it and start
`runpod-cockpit.exe`. SmartScreen shows "Windows protected your PC" for the
unsigned binary: choose "More info" > "Run anyway". For the demo, create a
shortcut with the argument `--demo` or run it from a terminal.

The demo opens the regular dashboard with sample pods, volumes, GPU offers,
profiles and plugins; actions change only the in-memory sample state. For a
normal start, `runpod-cockpit` without arguments is enough;
`runpod-cockpit --version` shows the installed version (on Windows only in the
window, the GUI build prints nothing to a console). Choose the UI language
(English, German or Spanish) in the top right; in live mode the choice is kept
across restarts.

### From source · Linux, macOS and Windows

You need [Rust](https://rustup.rs/) (stable, 1.95 or newer) and Git. Cargo
fetches the pinned SDK revision of
[`reglev/runpod-rs`](https://github.com/reglev/runpod-rs) during the build.
On Linux the build additionally needs `libxkbcommon-dev` and `libwayland-dev`.

```bash
git clone https://github.com/reglev/runpod-cockpit.git
cd runpod-cockpit
cargo run --locked -- --demo
```

Use `cargo run --locked` for a normal start and `cargo build --release --locked`
for an optimized build. The binary is in `target/release/`, with `.exe` on
Windows.

## From login to pod

1. **Connect an account.** Click **Disconnect** in the demo or start without
   `--demo` to open the account selection. Paste a [Runpod API key](https://console.runpod.io/user/credentials)
   and choose **Check connection**. Read permissions are enough for viewing; an
   existing `runpodctl` configuration can optionally be used read-only for the
   session. Keys can be kept for the session only or saved in the operating
   system keychain. **Disconnect** switches the account but stops no pods.
2. **Find a GPU.** Open the GPU search with **Ctrl+G** (macOS: **Cmd+G**),
   choose Secure or Community, filter by VRAM and compare hourly prices. A
   click on an offer opens the image and template selection.
3. **Follow the start.** Review the summary before the paid creation. Under
   **Pods** you see image layers, container uptime, host errors and, for CUDA
   conflicts, the required and available version. SSH and HTTPS are offered
   only once the container is actually running.

If the Runpod API cannot be reached behind a company proxy that inspects TLS,
or SSH answers `Permission denied (publickey)`, see
[Troubleshooting](docs/HANDBOOK.md#troubleshooting) for the cause and the
solution.

![GPU search with filters for cloud, count and VRAM and a price list sorted by availability](docs/images/gpus.png)

## Managing profiles natively

### Adding a profile package

1. Clone or download [`reglev/runpod-plugins`](https://github.com/reglev/runpod-plugins);
   its folders `llm/` and `comfyui/` are the plugin packages. Put them for
   example under `plugins/` next to the Cockpit application.
2. Open **Profiles → Add plugin**. Choose the suggested entry or, via
   **Browse…**, the folder containing `runpod-plugin.toml`.
3. Choose a **workspace** for your personal profiles, for example
   `Documents/Runpod/LLM`. Click **Set up workspace**.
4. Choose a profile and click **Check status**. A **●** marks running
   profiles. The profile name in the banner switches to the active pod.

Already have a project folder? Open it via **Reload profiles**.
[Creating your own profile packages](docs/PLUGINS.md) ·
[Status and repair](docs/HANDBOOK.md#live-management)

![Profiles with an active pod, tunnel status and check time](docs/images/profiles.png)

### Start, stop and costs

- **Shared native workflows:** Cockpit and the profile CLI `rp` use the same
  Rust controller `runpod-workflows` from
  [`runpod-rs`](https://github.com/reglev/runpod-rs). Locally only
  **OpenSSH (`ssh`) in `PATH`** and a matching SSH key are needed – no local
  Bash scripts, `jq`, `curl` or `runpodctl`. The setup and model download
  script runs exclusively with Bash in the remote Linux container. **Start**
  can create paid pods and volumes; **Repair** restarts setup and service,
  while costs may keep running. **Repair tunnel** only reconnects the local
  SSH tunnel. An in-place engine switch is possible only for compatible LLM
  profiles explicitly configured for it.
- **Removing a pod:** **Stop (remove pod)** asks you to type the displayed
  pod name and re-checks ID, name and volume. The pod is then removed; the
  network volume and its data are kept.
- **Cost guard:** If `COST_GUARD_HOURS` is set in `config.env` (integer from
  1 to 8760), Cockpit sends a server-side `stopAt` when it creates a pod or
  resumes a stopped one. An already running pod keeps its existing deadline.
  This is a **stop, not a deletion**: volume storage and other costs may keep
  running. Without `COST_GUARD_HOURS` there is no automatic stop; timers of
  old shell scripts stay active independently of it.
- **Cancel:** **Cancel** ends the local workflow. Cloud resources already
  created and processes started on the pod may keep running and causing
  costs.

## Migration and data transfer

- **Direct migration with a chosen data center:** Under **Pods** or directly
  on a network volume, a target can be chosen independently of a start
  failure. For running pods, stop writes first and stop the pod, do not remove
  it. The source pod and its volumes are always kept; nothing is deleted
  automatically. After errors or cancellation, newly created volumes and the
  source pod may keep causing costs.
- **Network volume:** At the same location, the existing volume is reused
  without copying data. For another data center, a new volume is created and
  copied through the Runpod S3 API; both locations must support S3 and a
  separate S3 key must be stored in the vault. Files are transferred one by
  one with size/ETag or SHA-256 checks; existing differing targets abort the
  transfer. S3 transfers no Linux file permissions, owners or symlinks and is
  not a frozen snapshot.
- **Global volume:** An exclusive global volume is reused directly and not
  copied. Several global volumes or a combination with a local volume disk
  are not supported.
- **Local volume disk:** By default only the configuration is carried over;
  the new pod gets an empty disk. Optionally there is the **experimental copy
  via CPU-only + rsync**, which needs root/terminal permission, `rsync`, SSH
  tools, `/usr/bin/rrsync` in the target image, Bash and GNU tools, a direct
  IPv4 SSH endpoint and an empty mount path. The source application runs on
  CPU meanwhile, **both pods may cause costs**, and the source pod stays
  stopped but kept. Stop writes beforehand and check both pods after errors.
- **Without persistent storage or with an unknown storage profile:** Only the
  configuration is carried over; no files are copied.
- **Automatic migration:** Optional on an explicit GPU capacity rejection for
  stopped, unlocked pods with a known GPU model, cloud and location. It changes
  neither GPU type nor data center and aborts if the list price is above the
  previous compute price. This is not a binding price guarantee.

## Costs and everyday use

- **Balance and hourly rate:** The overview shows the balance and the sum of
  the compute prices of running pods per hour. **Storage and other services
  are not included** and may keep being billed even for stopped pods.
- **Accounts and keychain:** Saved keys live in the operating system keychain
  (Linux with an unlocked Secret Service, macOS Keychain, Windows Credential
  Manager). Without a keychain, session mode works.
- **Volumes:** Network volumes can be created, renamed, grown and deleted.
  Before deleting, Cockpit checks whether pods use them.
- **Language and theme:** The interface speaks **English, German and
  Spanish** and offers three themes; both settings are kept after a restart.

![Offline demo showing the regular dashboard with sample pods, volumes and balance](docs/images/demo.png)

## Profile CLI and companion tools

The CLI `rp` from the repository
[`runpod-rs`](https://github.com/reglev/runpod-rs) serves both plugin
families: it reads profiles from `--root` (default: the current directory),
detects whether the workspace is an LLM or ComfyUI project, offers `describe`,
`doctor`, `profiles list`, `status`, `start`, `stop` and, for LLM,
`repair-tunnel` and `switch-engine`, validates with `--dry-run` without cloud
access and requires `--account` and `--confirm` for changes; `stop` and
`switch-engine` additionally need `--pod-id` and `--pod-name`. `rp` also
stores accounts locally and queries pods and volumes read-only. Commands and
examples are in the [runpod-rs README](https://github.com/reglev/runpod-rs).

## Contributing: local checks and secret scanning

Credentials must never reach the repository. The CI scans the worktree and
the whole history with gitleaks, but a leak found there is already published.
Activate the versioned Git hooks once per clone, so the same scan blocks a
commit before it exists:

```bash
tools/install-git-hooks.sh   # sets core.hooksPath=.githooks
```

`pre-commit` rejects secret-like files (`.env`, private keys, local state),
runs `gitleaks` over the staged changes (required; install it from the
[gitleaks releases](https://github.com/gitleaks/gitleaks/releases)) and
checks formatting. `pre-push` scans the pushed commits and runs the slow CI
checks. Both can be bypassed deliberately with `--no-verify`.

## Learn more

[Handbook and keyboard shortcuts](docs/HANDBOOK.md) ·
[Troubleshooting](docs/HANDBOOK.md#troubleshooting) ·
[Versioning rules](docs/RELEASES.md) ·
[Python archive](https://github.com/reglev/runpod-cockpit/tree/archive/python-final)

Runpod Cockpit is an independent project. For general tasks in the terminal
there is the official
[Runpod CLI `runpodctl`](https://github.com/runpod/runpodctl).

## License

[MIT](LICENSE).
