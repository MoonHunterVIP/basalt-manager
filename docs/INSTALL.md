# Installing Basalt Manager

The desktop panel and the `basalt` terminal are installed **separately**: the panel —
with an installer for your system, the terminal — with a one-line command. They share
the same folders, settings and engine build, so you can install one, both, or use them
side by side.

- [Desktop app (panel)](#desktop-app-panel)
- [Terminal `basalt`](#terminal-basalt)
- [From source](#from-source)
- [Uninstall](#uninstall)
- [Installation problems](#installation-problems)

The engine and the models are never part of the installer: the panel's first-run wizard
(or `basalt launch`) detects your GPU, downloads the matching engine build and a model
itself.

## Desktop app (panel)

The panel is a single binary (Rust): no system Python needed, all pages, catalogs and
icons are embedded into it. On the first launch the wizard detects your GPU, installs
the right engine build and hooks up a model.

### Windows

**Installer (recommended).** Run `Basalt-Manager-2.0-Windows-Setup.exe`. The wizard asks for
one Basalt root — by default `%LOCALAPPDATA%\Programs\Basalt`, the place where a user
application keeps its own data — and any other folder (another disk, for example) is fine.
Inside that root the program goes to `manager`, and the manager keeps the engine, the models
and the state in `engine`, `models` and `state` next to it. One task page offers three
checks: «Autostart» (on), «Run Basalt Manager» and «Read README» (both off by default). The
installer adds the Start-menu shortcut and the tray icon entry. Upgrading from 1.2 keeps its
root and therefore its settings and models — the wizard only offers the folder it used.

**Portable.** `Basalt-Manager-2.0-Windows-Portable.zip` — an archive with the portable
file and `WebView2Loader.dll`; nothing is installed, run it from anywhere.

On Windows everything lives under that one root folder (`manager`, `engine`, `models`,
`state`). The program derives the root from its own location: an exe in a folder called
`manager` takes its parent, so the installer and the manager cannot disagree about paths.

> **Windows installs of 1.0/1.1 and 1.2.** A 1.2 copy keeps its own root: the program
> derives the root from its own location (the parent of the `manager` folder it sits in),
> so its `engine`, `models` and `state` stay where they are, and the 2.0 wizard offers that
> same folder. Installs of 1.0/1.1 — settings in `%LOCALAPPDATA%\basalt-manager`, engine
> files loose in the `Basalt` root — are not migrated. Point the wizard at
> `%LOCALAPPDATA%\Basalt` if you want its `models` folder to stay the model folder, and
> install the engine again (the old loose files can then be deleted); or copy the models
> into `<root>\models` of the new root yourself. Delete the obsolete
> `%LOCALAPPDATA%\basalt-manager` once you no longer need it. Linux paths are unchanged.
> are unchanged.

### Linux

**Method 1 — AppImage (recommended).** One file, nothing installed, no system Python
needed — works on a clean system and on immutable ones (Bazzite, Silverblue):

```bash
chmod +x Basalt-Manager-2.0-Linux-x86_64.AppImage
./Basalt-Manager-2.0-Linux-x86_64.AppImage
```

AppImage mounts its content via FUSE. If FUSE is unavailable in the image (a message
about `libfuse` / `failed to mount`), run without mounting:

```bash
APPIMAGE_EXTRACT_AND_RUN=1 ./Basalt-Manager-2.0-Linux-x86_64.AppImage
```

**Method 2 — portable tar.gz.** Unpack and run the binary:

```bash
tar xzf Basalt-Manager-2.0-Linux-x86_64.tar.gz
cd Basalt-Manager-2.0-Linux-x86_64
./basalt-manager-panel            # panel at http://127.0.0.1:8090
```

**Install a copy into the system** (no root, everything in home — shortcut, launcher,
autostart on request):

```bash
./basalt-manager-panel --install              # install a copy (launcher, shortcut)
./basalt-manager-panel --install --launch     # + start the panel right away
./basalt-manager-panel --install --autostart  # + start at login (tray)
```

After installation, launch with the `basalt-manager` launcher or from the application
menu. The state (settings, logs) lives in `~/.local/share/basalt-manager` and is shared
by the binary, the installed copy and the AppImage.

## Terminal `basalt`

The terminal is a single dependency-free binary: the same server capabilities without a
window — launching, monitoring, models and client connections run through the same core
as the panel (same folders, settings, catalog and engine fork).

The one-line command installs **only the terminal**; the desktop panel is installed
separately (with the installer above). The engine and the models are not part of it.

**Linux (x86_64):**

```bash
curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
```

**Windows (PowerShell):**

```powershell
irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
```

The installer downloads the terminal, checks its SHA-256 against the release manifest and
puts it in `~/.local/bin` (Linux) or `%LOCALAPPDATA%\Programs\Basalt\manager\bin` (Windows). It
asks whether to add that directory to your PATH — if you say no, run the terminal by its
full path. A foreign program named `basalt` is moved aside, never deleted. On Windows,
open a new terminal afterwards. Then:

```bash
basalt launch
```

In an interactive terminal a bare `basalt` (or `basalt launch`) opens the launch wizard:
engine → model → parameters → save → launch. The full command reference — in the
[README](../README.md#terminal).

## From source

Rust (1.77+) and cargo are needed:

```bash
cd rust
cargo build --release -j 2                              # Linux: target/release/basalt-manager-panel
cargo build --release -j 2 --target x86_64-pc-windows-gnu   # Windows (cross, mingw needed)
```

The panel binary is `target/release/basalt-manager-panel`; the terminal is
`target/release/basalt` (Linux) or `target/release/basalt.exe` (Windows). Cross-building
for Windows and the kits (AppImage, tar.gz, installer) — in the
[developer guide](DEVELOPER_GUIDE.md).

## Uninstall

**Panel.** `./basalt-manager-panel --uninstall` removes the installed copy and keeps the
engine and models. Logs are always deleted (they are purely service files); settings,
models and engine are removed only when you confirm the question or pass a flag:

| Flag | Also removes |
| --- | --- |
| `--purge` | settings |
| `--models` | the models folder |
| `--engine` | the engine folder with all its contents (+ vision cache in %TEMP%) |
| `--full` | settings, models and engine cleanly, no questions |

Client application configs are never touched. On Windows you can also use
«Apps → Basalt Manager → Uninstall». Before anything disappears from the disk it shows one
form with three checks — settings, models and engine — all three off by default; a silent
uninstall keeps them too. Logs (`*.log` in the state folder) are always removed, and the
Basalt root folder is removed only when nothing is left under it (the program folder itself
is always removed).

**Terminal.** Delete the `basalt` binary (`~/.local/bin/basalt` on Linux,
`%LOCALAPPDATA%\Programs\Basalt\manager\bin\basalt.exe` on Windows) and, if you added it, the
PATH line in `~/.bashrc` / `~/.profile` (Linux) or in the user PATH (Windows).

## Installation problems

- **WebView2 not found (Windows).** The panel checks the runtime in the registry and
  hints if it is missing: install the WebView2 Runtime (Edge or Office usually put it
  there, or the separate Microsoft package). Until then the panel runs in a browser.
- **No native window (Linux).** If the system GTK 3 / WebKit2GTK libraries are missing
  or there is no display, the panel runs in a browser automatically. This is normal for
  servers and minimal environments.
- **AppImage does not mount.** Run it with `APPIMAGE_EXTRACT_AND_RUN=1` (see above).
- **Port already taken.** The panel uses 8090, the engine 8080. If 8090 is taken by
  another manager instance the running panel opens; if taken by another program, pick
  your own port: `--port 8095`.

More — in the [user guide](USER_GUIDE.md) and the README's «Help» section.