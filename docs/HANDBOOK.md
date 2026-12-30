# Runpod Cockpit · Handbook

[Back to the quick start](../README.md)

## Connecting a Runpod account

**With an existing runpodctl configuration:** If `~/.runpod/config.toml`
exists, the start window shows a card **runpodctl → Connect**. When
connecting, the cockpit reads the key (`apikey`, `apiKey` or `api_key` at the
top level) for this session. It does not modify the file and does not store a
copy in the vault. After changing the key, simply disconnect and reconnect.
The connection uses the official Runpod API v2, regardless of the CLI's
`apiurl` entry.

After a successful connection, the cockpit remembers the most recently used
connection (stored account or `runpodctl`) and connects automatically on the
next start. If that fails, the account selection appears with the error
message. **Disconnect** only ends the current session; the most recently used
connection stays stored until another connection has been established
successfully. Session mode is not stored.

**With manual input:**

1. In the start window, choose a local account name (optional, default: e-mail).
2. Create an API key under
   [Runpod Credentials](https://console.runpod.io/user/credentials), paste it
   and choose **Check connection**. Read permissions are enough for viewing;
   changes require the corresponding write permissions.
3. Choose **This session only** or **Save and connect**.

The account check reads `GET /v2/account`. The live view reads balance, pods
and network volumes via `/v2/billing/balance`, `/v2/pods` and
`/v2/network-volumes` on `https://api.runpod.io`. Missing read permissions are
shown per area. The displayed hourly rate sums the compute prices of running
pods and excludes storage and other services. **Disconnect** ends the session
and returns to the account selection.

## Live management

The **Pods** and **Network Volumes** areas in the overview are clickable
across their entire surface. In the GPU table, clicking an available row opens
the pod creation form.

| Keyboard shortcut (Cmd instead of Ctrl on macOS) | Action |
| --- | --- |
| Ctrl+O | Overview |
| Ctrl+P | Pods |
| Ctrl+N | Network Volumes |
| Ctrl+G | GPU availability |
| Ctrl+L | Profiles |
| Ctrl+R | Refresh the current view |

All tabs and refresh are available in demo mode too. Open dialogs take
precedence over keyboard shortcuts.

- **Profile packages:** **Profiles → Add plugin** opens the local
  [profile packages](PLUGINS.md). First select the plugin folder, then the
  location for your editable profiles. **Deregister** removes the assignment
  from the cockpit without deleting any files or cloud resources.
- **Live profiles:** The **Profiles** tab (Ctrl+L, Cmd+L on macOS) reads
  local project configurations via the shared, built-in Rust reader.
  After entering the path in the **Project directory** field (e.g.
  `../runpod-plugins/llm` or `../runpod-plugins/comfyui`), **Reload profiles**
  loads the profiles. Directory and selected profile are remembered per account
  and group. The note **Local configuration · Resource names do not confirm
  an assignment** marks local metadata: pods or volumes with the same name are
  not confirmed from the configuration alone. If reading fails,
  **Project directory cannot be read** appears.
  A **●** marks profiles with an active pod. The profile name in the status
  banner jumps directly to the other active profile, even during a check.
- **Running profiles:** **Check status** (optionally automatic every 15 s)
  uses the Rust core with the account signed in to the cockpit and needs no
  shell. The check has a time limit of 20 seconds. **Volume mounted**
  confirms the assignment via the volume ID, not free storage space or write
  access. For assigned LLM tunnels, the cockpit checks `/v1/models` on the
  local port. With automatic checks enabled, in the profile tab it checks the
  ready tunnel of the selected profile every five seconds between full checks.
  If the service does not respond, a full diagnosis starts immediately.
- **Start and repair:** The cockpit and the `rp` CLI use the same Rust
  controller `runpod-workflows` and the Runpod API. No Bash scripts, `jq`,
  `curl` or `runpodctl` are needed locally. Required are system OpenSSH and an
  SSH key matching the account. Only the remote Linux pod runs the setup with
  Bash. **Start** can create billable resources. The configured location and
  GPU type are used. A start or repair is only optionally retried when
  capacity is clearly missing, using the same retry policy as pod creation
  and pod starts (default 30 seconds, 5 to 3600 seconds). `COST_GUARD_HOURS` schedules a server-side stop (`stopAt`)
  when creating a pod or restarting a stopped pod. A pod that is already
  running keeps its existing deadline. The stop deletes nothing; storage keeps
  costing. Existing timers of the old shell scripts stay active independently.
  **Repair tunnel** only reconnects the SSH tunnel. If the service is
  unreachable, the cockpit offers **Fix problem**. Both actions require
  confirmation. For an engine switch, source and target profile must allow
  the same pod switch and use the same volume. The cockpit renames the pod
  only after a successful service check.
- **Stop (remove pod)** requires the displayed pod name. Before removing, the
  cockpit re-checks ID, name and volume. The network volume is retained.
  **Rename** changes `conf/<name>/` including `.active-conf`.
  **Cancel** ends the local process. Cloud resources already created and
  processes started on the pod may keep running.
- **GPU availability:** search by model and location, e.g. `4090 EU`.
  Secure/Community and count determine the requested configuration. VRAM
  applies per GPU, the list price per hour to all selected GPUs together.
  Column headers sort the table. The inventory is re-queried on opening, on
  click or optionally every 60 seconds. Without a location, Runpod only
  returns general availability, not a reservation.
- **Pods:** Create a pod with an image or template ID from a GPU row.
  After **Create pod now**, the dialog shows the running request. Retrying on
  an explicit GPU capacity rejection can be enabled in step 2/2 (default 30
  seconds, adjustable between 5 and 3600 seconds). The countdown and attempt
  are shown in the dialog; **Cancel retries** stops the loop. Other rejections
  and unclear outcomes are never retried automatically. The template and
  inputs are kept and the error message is shown directly in the dialog. On
  success, the new pod appears immediately in the pod list. If the result is
  unclear, check the pod list before trying again.
  **Browse images** shows official and verified pod templates from the Runpod
  catalog, optionally also the community top 100. Searching by name, image,
  tag and ID works within the selected list. The suggestions take the GPU
  type and declared VRAM requirements into account. **Image only** sets the
  Docker tag, **Use template** takes the template ID instead.
  The suggested container size can be adjusted before confirming.
  Optionally mount a network volume from the same location under `/workspace`.
  Existing pods can be renamed and, depending on their status, started,
  stopped, restarted or deleted. Stopping and permanent deletion are separate.
- **Starting a stopped GPU pod:** In the start dialog, retrying on an explicit
  capacity rejection can be enabled (default: 30 seconds, adjustable between
  5 and 3600 seconds, using the same retry policy as pod creation and
  profiles).
  The reason and the remaining wait time are shown directly at the pod.
  **Cancel retry** ends the loop. It also ends when disconnecting or quitting
  the cockpit. Without migration enabled, only the same pod is started again.
  When a request is accepted, the cockpit checks the status for up to five
  minutes. `EXITED` alone, account limits or unclear responses do not trigger
  another start. **Recent system events** queries the host log.
- **Container status:** In the pod list, the cockpit checks the container
  runtime separately from the Runpod status `RUNNING`. Until the start, it
  shows download, extraction and the number of completed image layers. The
  bar counts the layers reported by Runpod, not transferred bytes. The last
  host error stays visible on the pod card even when further messages arrive.
  On a CUDA incompatibility, the required and available versions are shown
  side by side. SSH and HTTPS are only enabled once the container runtime is
  confirmed. The service in the container may still need time to start up
  after that.
- **Automatic migration** is optional per start. Only on an explicit GPU
  capacity rejection does the cockpit look for a new machine with identical
  GPU model, GPU count, cloud and datacenter ID. If there is no inventory,
  the chosen retry interval applies. If the list price is above the previous
  compute price, the migration is cancelled. The comparison is not a binding
  price guarantee by the provider. A replacement pod gets a new ID, the
  container configuration and the same network or global volumes at the same
  paths; a local volume disk is not permitted for this. The old pod stays
  stopped, possible storage costs continue. The feature is available for
  stopped, unlocked GPU pods with a known storage profile, without a local
  volume disk and without external volumes; network and global volumes must
  not be used by another active pod. It changes neither the datacenter nor
  the GPU type and deletes neither pods nor volumes.
- **Direct migration:** In **Pods**, the target selection can be opened
  independently of a failed start. For running pods, first stop write access
  and stop the pod (do not remove it). Check the recommendation against the
  current inventory or choose GPU and location yourself.
  Under **Volumes**, a network volume can also be copied to another supported
  datacenter without a pod. Both locations must support S3. Before creating
  the target, the cockpit checks S3 read access to the source. The target is
  a new billable volume; after a successful check, update your profile to the
  new name and location if necessary.
- **Migrate / choose GPU:** In the start dialog, **Migrate / choose GPU**
  also opens the target selection. The cockpit takes over the container
  configuration and chooses the procedure based on the actual storage. The
  source pod and its volumes are always retained. The explicit target
  selection shows all available GPU models and locations for the same GPU
  count and cloud. If Runpod reports inventory without a datacenter (typical
  for Community), the offer appears as "Not specified" and is requested
  without `dataCenterIds`; the provider then assigns it. If a stopped pod has
  no datacenter ID, the explicit target selection is still possible without
  a network volume; automatic migration, however, requires a known source
  region in order to hit the same location.
  - **No persistent storage or unknown storage profile:** Only the
    configuration is taken over; a new pod starts without data. With an
    unknown storage profile, the cockpit points out that no files are copied.
  - **Network volume:** At the same location, the existing volume is reused
    without copying data. For another datacenter, a new network volume is
    created and copied file by file via the Runpod S3 API (separate S3 key in
    the vault). A location change requires an S3-capable source and target
    datacenter as well as write access.
  - **Global volume:** An existing global volume is reused directly and not
    copied. It must be exclusive to the source pod; multiple global volumes
    or a combination with a local volume disk are not supported.
  - **Local volume disk:** By default, only the configuration is taken over;
    the new pod gets an empty local volume disk. Optionally, the
    **experimental copy via CPU-only + rsync** can be enabled (see below).
- **Experimental local volume disk copy:** With this variant, the cockpit
  first creates the new pod with only a waiting container and SSH access,
  starts the source pod in CPU-only mode via the GraphQL mutation
  `podResumeZeroGpu` (the source application then runs on CPU) and copies the
  local volume disk directly via SSH/rsync. `rsync -aHx --numeric-ids`
  preserves file permissions, owners, symbolic links and hard links within
  the mount; afterwards a second rsync run verifies the file contents by
  checksum. A comparison of the source metadata before and after the copy
  additionally detects files deleted and changed in the meantime. Then the
  source pod is stopped and the target pod is started with the original
  configuration. Prerequisites are root and terminal permissions, `rsync`,
  SSH tools (`ssh`, `ssh-keygen`, `sshd` with PAM), `/usr/bin/rrsync` in the
  target image, Bash and the GNU tools `find`, `sort`, `sha256sum` and
  `timeout`, a direct IPv4 SSH endpoint of the target pod and an empty mount
  path without special characters. The CPU start is blocked with
  `terminateOnExit`. Write access to the source data should be stopped
  beforehand. During the migration, both pods can incur costs. After errors,
  both pods must be checked, since resources may continue to be billed. The
  source pod is retained in stopped state; nothing is deleted automatically.
- **S3 limits:** The S3 transfer is only available for network volumes and
  only between supported datacenters. Files are streamed individually,
  verified by size and ETag or an additional SHA-256, and the progress is
  shown at the pod. Existing targets with the same size and ETag are
  skipped; differing existing targets cause an abort instead of being
  overwritten. Small files are also counted continuously. Cancellation is
  honoured during listing, copying and verification. After the copy, the
  source list is compared again to detect changes; this is not a frozen
  snapshot, so concurrent writes can corrupt or abort the copy. An S3 object
  copy also does not carry over Linux file permissions, owners, symbolic
  links or other file system attributes. On errors or cancellation, newly
  created volumes are retained for inspection; no old pods or volumes are
  deleted automatically.
- **SSH:** The button opens the system terminal with OpenSSH via
  `ssh.runpod.io`. Alternatively, copy the command. The pod must support SSH
  with a registered public key. Login uses a local SSH key, not the Runpod
  API key. The displayed return code comes from the SSH client; even with
  code 0, the proxy may report that the container is not running. After the
  connection ends, **Enter** or **Ctrl+C** closes the console. On Linux the
  first terminal that stays open is used; under WSL this is Windows Terminal
  when it is installed. If none can be started, a notice suggests copying
  the command. Under
  **Pods → SSH key**, `~/.runpod/ssh/runpodctl-ssh-key` and the older
  `~/.runpod/ssh/RunPod-Key-Go` are available for selection, if present.
  **OpenSSH** uses the normal SSH configuration including the agent. The
  selection applies to the terminal and the copied command.
- **Volumes:** Create, rename, enlarge and delete network volumes.
  Jump directly to the location via **GPU availability** in a volume row.
  Before deletion, the cockpit checks whether pods are using the volume.

Live changes are only sent after confirmation. To delete, the displayed name
must additionally be entered. If the result is unclear after a connection
loss, refresh the list first.

Per Runpod account, one key can be stored in the system and replaced after a
renewed check. On Linux, an unlocked Secret Service is required, on macOS the
Keychain and on Windows the Credential Manager. Without an available key
store, session mode works. The file `runpod-cockpit/accounts.json` in the
configuration folder contains only account ID and display name. **Remove
locally** deletes the stored access on this device. A key can be revoked in
the Runpod console.

## Demo without an account

`--demo` and **Open demo** open the same dashboard as live mode, with the
Overview, Pods, Volumes, GPU finder and Profiles tabs, including synthetic
plugins, profiles, GPU offers, pods and volumes. Actions such as deploy, start,
stop, resize, migrate, profile status/start/stop/rename and plugin setup update
only the in-memory sample state and finish synchronously. **Disconnect**
returns to the account selection; **Open demo** starts a fresh dashboard.

In the top right, theme and language (**English**, **Deutsch**, **Español**)
can be selected independently. Until a language is chosen the interface is
English; the demo always starts in English and does not save
preferences. In demo mode, no projects or shell scripts are read, no dialogs
open the local filesystem, and no Runpod, vault, browser, SSH or other network
services are called. Tests: `cargo test --locked`.

## Troubleshooting

### "Could not reach the Runpod API" although the network works

**Cause.** A proxy that inspects TLS traffic (for example Zscaler in a company
network) replaces the certificate of `api.runpod.io` with its own. Cockpit
checks certificates against root certificates built into the program and does
not use the certificate store of the operating system, so it rejects the
replaced certificate. Browsers and `curl` trust the proxy through the system
store and keep working. Cockpit reports every connection failure with the same
message, so the rejected certificate is not named.

The error can come and go. If the proxy inspects only IPv4 or only IPv6, it
depends on which of the two a connection happens to use.

**Check.** Ask who issued the certificate that arrives on your machine, once
per address family:

```bash
for family in 4 6; do
  openssl s_client -$family -connect api.runpod.io:443 -servername api.runpod.io \
    </dev/null 2>/dev/null | openssl x509 -noout -issuer
done
```

A public certificate authority is fine. The name of a security product means
that the connection is inspected.

**Solution.** Use a network without TLS inspection, or ask your network
administrators to exempt `api.runpod.io`. Cockpit has no setting for this.
Trusting the system certificate store is noted as a change for the SDK
`runpod-rs`.

### SSH console: "Permission denied (publickey)"

The terminal opens, SSH refuses the login and the console shows exit code 255.

**Cause.** SSH offered a key that is not registered with your Runpod account.
The login uses a local SSH key, never the Runpod API key.

Which key is offered depends on the **SSH identity** chosen under **Pods**:

- `runpodctl-ssh-key` and `RunPod-Key-Go` are the keys in `~/.runpod/ssh/`.
  They appear only if the files exist.
- **OpenSSH** uses your normal SSH setup: the keys with default names such as
  `~/.ssh/id_ed25519`, an SSH agent, or what `~/.ssh/config` says for
  `ssh.runpod.io`. A key with another file name is not offered by itself.

**Check.** Compare the fingerprint of your public key with the keys listed in
the Runpod console under **Settings → SSH Public Keys**:

```bash
ssh-keygen -lf ~/.ssh/id_ed25519.pub
```

**Solution.** Either add that public key in the Runpod console, or tell
OpenSSH which registered key to use for Runpod in `~/.ssh/config`:

```
Host ssh.runpod.io
    IdentityFile ~/.ssh/my_runpod_key
    IdentitiesOnly yes
```

### Running under WSL

- **Keys.** WSL has its own home directory. SSH keys and saved accounts of
  the Windows user are not visible there. Copy the SSH key you need to
  `~/.ssh/` inside WSL.
- **Accounts.** Without an unlocked Secret Service, Cockpit cannot store API
  keys. Use **Session only**, or put the key into the `runpodctl`
  configuration `~/.runpod/config.toml` as `apikey = "…"`; Cockpit reads this
  file but never writes it.
- **Window and terminal.** The window opens through X11, and the SSH console
  opens in Windows Terminal when it is installed.

## Shared Rust crates and native CLIs

The UI-independent core and the plugin interface are included as versioned
Rust crates from the private repository
[`reglev/runpod-rs`](https://github.com/reglev/runpod-rs). The cockpit pins a
commit there; building requires HTTPS access to the repository (e.g.
`gh auth login`). The core is compiled in directly; a separate installation is
not needed. `.cargo/config.toml` enables the system Git client for this.

The profile plugins and the stand-alone CLI live in their own repositories:

```bash
# Profile plugins (LLM and ComfyUI)
git clone https://github.com/reglev/runpod-plugins.git

# rp CLI (profile commands, accounts, pods, volumes)
git clone https://github.com/reglev/runpod-rs.git
cd runpod-rs
cargo run --release -p rp -- --json profiles list --root ../runpod-plugins/llm
cargo run --release -p rp -- --json profiles list --root ../runpod-plugins/comfyui
cargo run --release -p rp -- accounts list
```

Besides `describe`, `doctor`, `profiles list` and `status`, `rp` supports
`start` and `stop`, and for matching LLM profiles also `repair-tunnel` and
`switch-engine`. `rp` detects from the profiles below `--root` (default:
current directory) whether a workspace is an LLM or ComfyUI project. Check the
local configuration first with `--dry-run` (e.g.
`rp start --root ../runpod-plugins/llm --profile ID --dry-run`). Changes
require `--account` and `--confirm`. `start --retry-loops N` (pause
`--retry-wait S`, default 15 s) retries on a GPU capacity rejection like the
Cockpit retry; GPU shortages in a region are usually short and temporary. `--account ID --pod-id POD` additionally
checks an explicitly chosen pod; the container status does not yet prove that
a model or ComfyUI is ready. The LLM ID `@root` stands for the configuration
directly in the project directory.

For a new account, pass the key via pipe to
`rp accounts add --name Work --key-stdin`. The command verifies the identity
with Runpod, stores the key in the operating system keyring and rejects
accounts that are already registered. No GUI is required for this.
`rp accounts list` shows the local accounts; their ID is used for
`rp pods list --account ID` and `rp volumes list --account ID`.
Further milestones are listed in [ROADMAP.md](../ROADMAP.md).

## Where do I change what?

For the user interface, open `App::view` in [src/view.rs](../src/view.rs)
first. The order in the code matches the window from top to bottom.

| Task | Entry point |
| --- | --- |
| Window size, initial values and messages (`Msg`) | [main.rs](../src/main.rs) |
| Account setup and live overview | [view/accounts.rs](../src/view/accounts.rs), [view/live.rs](../src/view/live.rs) |
| GPU search, live forms and SSH | [live.rs](../src/live.rs) routes each event to its area in [live/](../src/live/): [catalog](../src/live/catalog.rs), [editing](../src/live/editing.rs), [access](../src/live/access.rs), [pod migration](../src/live/pod_migration.rs), [volume migration](../src/live/volume_migration.rs), [S3 key](../src/live/s3_key.rs). Views are in [view/live/](../src/view/live/) |
| Typed IDs, run tokens and pod states | [domain.rs](../src/domain.rs) |
| Catalog queries and REST changes | `runpod-rs`: `crates/core/src/runpod/catalog.rs`, `crates/core/src/runpod/operations.rs` |
| Sessions and account switching | [accounts.rs](../src/accounts.rs) |
| UI-independent services for vault, REST v2 and S3 | `runpod-rs`: `crates/core/src/{vault,runpod,s3}.rs` |
| Shared profile metadata and local reader | `runpod-rs`: `crates/plugin-api/src/lib.rs` |
| Native profile CLI | `runpod-rs`: `crates/profile-cli/src/lib.rs`; binary `rp` in `runpod-rs` |
| Header, metrics, profile selection and consoles | [view.rs](../src/view.rs) |
| Status message, colour and matching action | [view/status.rs](../src/view/status.rs) |
| Pod and volume lists, double-click, multi-selection | [view/resources.rs](../src/view/resources.rs) |
| Rename, enlarge and confirmations | [view/dialogs.rs](../src/view/dialogs.rs) |
| Shared buttons, cards and badges | [view/components.rs](../src/view/components.rs) |
| Themes, icons and [aurora animation](../src/design/aurora.rs) | [design.rs](../src/design.rs) |
| Reaction to clicks, inputs and timers | [update.rs](../src/update.rs) |
| Language selection and texts | [i18n.rs](../src/i18n.rs), [English](../src/i18n/en.rs), [Deutsch](../src/i18n/de.rs), [Español](../src/i18n/es.rs) |
| Saving theme, language and other preferences | [settings.rs](../src/settings.rs) |
| Events and translatable log output | [log.rs](../src/log.rs) |
| Sample data, profile assignment and rules for actions | [demo.rs](../src/demo.rs) |
| Tests of the user flows | [tests.rs](../src/tests.rs) |

The former modules `src/runpod*`, `src/s3.rs` and `src/vault.rs` now live in
the external repository `reglev/runpod-rs` under `crates/core/src/`.

**Example: double-clicking a pod.** `resource_rows` sends
`Msg::ShowProfile(index)`. `update` closes the list and selects the profile.
`view` then shows the new group, the profile and the status.
The "Go to active profile" button sends the same message. The actual switch
of the running pod is a separate action (`Op::Switch`) with a confirmation
prompt.

**Before a commit:** run `cargo fmt --check`,
`cargo clippy --locked --all-targets -- -D warnings`
and `cargo test --locked`. The lint policy is the `[lints]` table in
[Cargo.toml](../Cargo.toml).
