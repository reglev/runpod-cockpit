# Runpod Cockpit

[Deutsch](../README.md) · [English](#english) · [Español](#español)

## English

Compare GPU availability and hourly prices, manage pods and network volumes, and see why a container is still starting. The desktop app runs without Python or `runpodctl`.

**Try it offline on Linux x86-64.** Download `runpod-cockpit-linux-x86_64.tar.gz` from the [latest release](https://github.com/reglev/runpod-cockpit/releases/latest). In your download directory, run:

```sh
tar -xzf runpod-cockpit-linux-x86_64.tar.gz
./runpod-cockpit --demo
```

Choose **English** in the top right. The demo uses sample data and cannot incur charges. To manage real resources, open **Accounts** or restart without `--demo`. Use a [Runpod API key](https://console.runpod.io/user/credentials) for the session or save it in your system keyring. Press **Ctrl+G** (**Cmd+G** on macOS) to compare GPUs. Disconnecting does not stop your pods.

**Build from source** on Linux, macOS or Windows: install [stable Rust](https://rustup.rs/) (1.88+) and Git. You need SSH access to both this repository and the private [Rust SDK](https://github.com/reglev/runpod-rs). Run `cargo run --locked -- --demo` in the cloned Cockpit directory.

**Add a profile pack.** Under **Profiles → Add plugin**, choose the folder
containing `runpod-plugin.toml`, then choose a separate empty workspace for
your editable profiles. Click **Set up workspace**. Check status before starting
a paid pod. Removing a registration keeps your files.

## Español

Compara la disponibilidad y el precio por hora de las GPU, administra pods y volúmenes de red y consulta el progreso de arranque de los contenedores. La aplicación de escritorio funciona sin Python ni `runpodctl`.

**Prueba sin conexión en Linux x86-64.** Descarga `runpod-cockpit-linux-x86_64.tar.gz` de la [última versión](https://github.com/reglev/runpod-cockpit/releases/latest). En la carpeta de descargas, ejecuta:

```sh
tar -xzf runpod-cockpit-linux-x86_64.tar.gz
./runpod-cockpit --demo
```

Elige **Español** arriba a la derecha. La demo usa datos de ejemplo y no genera gastos. Para administrar recursos reales, abre **Cuentas** o reinicia sin `--demo`. Usa una [clave de API de Runpod](https://console.runpod.io/user/credentials) durante la sesión o guárdala en el llavero del sistema. Pulsa **Ctrl+G** (**Cmd+G** en macOS) para comparar GPU. Desconectarte no detiene los pods.

**Compilar desde el código fuente** en Linux, macOS o Windows: instala [Rust estable](https://rustup.rs/) (1.88 o superior) y Git. Necesitas acceso SSH a este repositorio y al [SDK privado](https://github.com/reglev/runpod-rs). Ejecuta `cargo run --locked -- --demo` en el directorio clonado de Cockpit.

**Añadir perfiles.** En **Perfiles → Añadir plugin**, elige la carpeta que
contiene `runpod-plugin.toml` y un espacio de trabajo vacío para tus perfiles.
Pulsa **Configurar espacio de trabajo**. Comprueba el estado antes de iniciar
un pod de pago. Dar de baja el plugin conserva los archivos.
