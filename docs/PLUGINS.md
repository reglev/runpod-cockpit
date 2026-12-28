# Setting up profile packages

A plugin provides profile templates. The **plugin folder** is the source; the
**workspace** is your personal, editable copy. For example, you can clone
[`reglev/runpod-plugins`](https://github.com/reglev/runpod-plugins) into the
download folder and set up the LLM profiles under `Documents/Runpod/LLM`. The
workspace is a local folder, not a paid network volume.

## Setup

1. Connect your account and open **Profiles → Add plugin**.
2. Choose the entry under **Found plugins**. Alternatively, open the folder
   containing `runpod-plugin.toml` directly via **Browse…**.
3. Choose an empty or new **workspace**. If you already have your own
   profiles, you can keep using their compatible project directory.
4. Click **Set up workspace**. Cockpit loads the profile catalog. Setup does
   not start a pod.

Under **Installed plugins** you switch between registered packages. The
assignment is stored per account and plugin ID in `plugins.json` in the local
configuration directory. Setting up the same ID again replaces the
assignment. **Unregister** deletes no files, pods or volumes. To keep an
unchanged original checkout, choose a separate empty workspace during setup.

## Where does Cockpit look?

- `plugins/` next to the application and in the current working directory
- `runpod-cockpit/plugins/` in the operating system's local data directory
- `../runpod-plugins/llm` and `../runpod-plugins/comfyui` for a neighbouring
  checkout

Cockpit checks those folders themselves and their direct subfolders. It runs
no programs while searching. You choose your own locations in the dialog; the
stored assignment contains source and workspace.

## Creating your own package

As a starting point, copy a working profile including its model lists and
workflows from the LLM or ComfyUI plugin. Example:

```text
plugins/my-studio/
├── runpod-plugin.toml
└── conf/
    └── studio/
        ├── config.env
        ├── models.txt
        └── workflows/
```

```toml
protocol = 1
id = "studio.comfy"
name = "My Studio"
family = "comfyui"
capabilities = ["profiles.list", "status", "start", "stop"]
```

Use your own stable ID and `family = "llm"` or `"comfyui"`. For `runpod.llm`
and `runpod.comfyui`, the family follows from the ID. The profiles use the
format of their family. The executing logic comes from the built-in Rust
controller. An `executable` entry starts no foreign binary. Credentials do not
belong in the package.

For the CLI, the personal workspace is the value of `--root`:

```sh
rp --root "Documents/Runpod/ComfyUI" profiles list
```
