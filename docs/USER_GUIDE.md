# Basalt Manager — User Guide

Version 2.0. This is the complete guide to working with the Basalt Manager panel:
installation, all interface sections, model and engine management, clients,
updates, and troubleshooting. A quick overview and installation methods are in
the [README](../README.md).

---

## 1. About the program

**Basalt Manager** is a single-user control panel for a local inference server for
large language models (the [Basalt](https://basaltllm.com) engine).
It manages the entire cycle from "a clean PC" to a working server:

1. detects the generation of your NVIDIA GPU and picks an engine fork
   (Ampere / Ada / Blackwell);
2. downloads the engine from the fork's releases, unpacks it, and generates
   launch scripts;
3. downloads models from Hugging Face (official catalog + community packs);
4. starts and stops the server, showing real-time monitoring;
5. configures client applications (10 programs) and the API key.

The panel is a single binary (Rust): no system Python is needed, and all pages,
assets, and icons are embedded in the binary. It runs in a **native window** (GTK +
WebKit on Linux, WebView2 on Windows) or **in a browser** — if no window is
available (missing libraries/display/runtime), the panel honestly switches to the browser.

**Principles:**

* everything lives in the home folder — no admin rights needed, the system stays clean;
* uninstalling is deleting the folder (the engine and models are preserved on a normal uninstall; logs are always deleted);
* interface in 7 languages: Russian, English, Spanish, Italian,
  Korean, Turkish, Chinese; dark and light themes;
* privacy: the server listens only on 127.0.0.1 (local mode), the API key is
  passed to the engine as a file, not in the command line.

## 2. System requirements

* **OS:** Linux x64 (Ubuntu 22.04+, Fedora 38+, Arch, and any modern
  distributions; works on immutable ones — Bazzite, Silverblue) or
  Windows 10/11 x64.
* **No system Python required.** The panel is a pure Rust binary (pages and
  assets are embedded in it). The Basalt engine is a Python server, but the manager
  provisions its local environment (uv + Python 3.12 + cuBLAS) inside
  its own folder; the user does not need to install anything.
* **GPU:** an NVIDIA card of one of three generations, driver R580 or newer:

  | Card | Architecture | Engine fork |
  | --- | --- | --- |
  | RTX 3000 (3090, 3080, 3070, 3060), RTX A6000/A5000 | `sm_86` | Basalt-Ampere |
  | RTX 4000 (4090, 4080, 4070, 4060), RTX 6000 Ada, L4 | `sm_89` | Basalt-Ada |
  | RTX 5000 (5090, 5080, 5070, 5060), RTX PRO Blackwell, DGX Spark | `sm_120`, `sm_121` | basalt |

  There are no ready-made builds for other generations (`sm_75`, `sm_80`, `sm_90`, `sm_100`…) —
  installation and launch are not offered.
* **Windows:** WebView2 Runtime (usually already present — it is installed by Edge/Office).
  If the runtime is missing, the panel works in the browser.
* **Linux (native window):** system libraries GTK 3 and WebKit2GTK (present in
  distributions with a graphical environment). If absent — the panel works in the browser.
* **Internet:** the engine comes from GitHub, models from Hugging Face.
* **Ports:** the panel — 8090, the engine — 8080.

## 3. Installation

### One-line terminal installer

The one-line installers (`install.sh` / `install.ps1`) install only the `basalt`
terminal: they download it, verify SHA-256 and put it user-local without admin rights
(Linux — `~/.local/bin`; Windows — `%LOCALAPPDATA%\Programs\Basalt\manager\bin`). The desktop
panel is installed separately — with the system installer (3.1 / 3.2 below). The engine
and models are not part of it: the panel's first-run wizard (or `basalt launch`)
downloads them itself.

The installer will ask whether to add the terminal to PATH: if yes, "basalt launch"
will work from any terminal (Windows — user PATH + notification of
open windows; Linux — a line in `~/.bashrc` or `~/.profile`); if no —
run it by full path (`%LOCALAPPDATA%\Programs\Basalt\manager\bin\basalt.exe`
or `~/.local/bin/basalt`). To leave PATH untouched entirely: `BASALT_NO_PATH=1`
(on Windows: `$env:BASALT_NO_PATH='1'`); to add without asking: `BASALT_PATH=1`.

**Linux (x86_64):**

```bash
curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
```

**Windows (PowerShell):**

```powershell
irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
```

### 3.1 Linux

**AppImage (recommended).** One file, nothing is installed:

```bash
chmod +x Basalt-Manager-2.0-Linux-x86_64.AppImage
./Basalt-Manager-2.0-Linux-x86_64.AppImage
```

If FUSE is unavailable (a message about `libfuse` / `failed to mount`):

```bash
APPIMAGE_EXTRACT_AND_RUN=1 ./Basalt-Manager-2.0-Linux-x86_64.AppImage
```

**Portable tar.gz.** Unpack and run:

```bash
tar xzf Basalt-Manager-2.0-Linux-x86_64.tar.gz
cd Basalt-Manager-2.0-Linux-x86_64
./basalt-manager-panel
```

**Installing a copy to the system** (without root, everything in home):

```bash
./basalt-manager-panel --install               # install a copy (launcher, shortcut)
./basalt-manager-panel --install --launch      # + launch the panel right away
./basalt-manager-panel --install --autostart   # + autostart at login (tray)
```

The copy is placed in `~/.local/lib/basalt-manager`, the launcher in `~/.local/bin/
basalt-manager`, and the shortcut in the applications menu. After installation, launch
it with the `basalt-manager` launcher or from the applications menu.

### 3.2 Windows

**Panel installer:** `Basalt-Manager-2.0-Windows-Setup.exe` — installs
per-user into `%LOCALAPPDATA%\Programs\Basalt\manager` (no admin rights needed) and creates
a shortcut in the Start menu; it offers autostart at login. This is only the panel
(`BasaltManager.exe` + `WebView2Loader.dll`); launch via `BasaltManager.exe` from
the Start menu. The `basalt` terminal is installed separately — with the one-line installer
above (terminal only, with the PATH question) or from source. The desktop installer
deliberately has no terminal and no "Add to PATH" item: the installations are separate.

On Windows everything lives under one root folder, `%LOCALAPPDATA%\Programs\Basalt` by
default: the panel in `manager`, the engine in `engine`, models in `models`, and state
(settings, logs, caches, engine version archives) in `state`.

> **Windows installs of 1.0/1.1 and 1.2.** A 1.2 copy keeps its own root: the program
> derives the root from its own location (the parent of the `manager` folder it sits in),
> so its `engine`, `models` and `state` stay where they are, and the 2.0 wizard offers that
> same folder. Installs of 1.0/1.1 — settings in `%LOCALAPPDATA%\basalt-manager`, engine
> files loose in the `Basalt` root — are not migrated. Point the wizard at
> `%LOCALAPPDATA%\Basalt` if you want its `models` folder to stay the model folder, and
> install the engine again (the old loose files can then be deleted); or copy the models
> into `<root>\models` of the new root yourself. Delete the obsolete
> `%LOCALAPPDATA%\basalt-manager` once you no longer need it. Linux paths are unchanged.

**Portable:** the ZIP `Basalt-Manager-2.0-Windows-Portable.zip` contains
`BasaltManager-Portable.exe` + `WebView2Loader.dll` (the dll must sit next to
the exe) — unpack it into any folder and run the exe.

### 3.3 First launch (wizard)

On first launch on a clean system, the **first-run wizard** opens:

1. **Engine installation** — the panel detects the GPU and downloads the matching
   fork; you can choose the engine and models folders (or keep the default values).
2. **Model selection** — a catalog with a hardware verdict based on the raw numbers of your PC
   (VRAM+RAM); first server launch.

A "Skip" button is available on every step (the decision is remembered). The folders can
be changed later in Settings; if you point to a folder with already installed models,
the manager will pick them up.

## 4. Panel sections

Tabs: **Home**, **Models**, **API**, **Log**, **Settings**.
The language and theme switcher is in the sidebar (at the bottom).

### 4.1 Home

* **Launch model** — select an installed model, context, KV format,
  vision, and the **"Resources"** field: two headroom modes — "Maximum
  performance" (all memory and all CPU cores) or "Leave room for
  others" (reserve VRAM/RAM for other tasks, part of the CPU cores stays
  with the system). One button does everything: **"Start"** launches the
  server and loads the selected model; when the engine reports the model
  ready, the button becomes **"Unload"** — the model leaves memory, then
  the engine server stops. The card remembers the parameters each model
  was last launched with, and the context list shows what each size
  costs («128K ≈ +0.7 GB for the KV cache»).
* **Monitoring** — two blocks:
  * **This PC** — CPU load, memory, disk;
  * **Basalt engine** — generation speed (tokens/s), prompt processing, experts
    in VRAM and RAM, GPU load; live values and charts.
* **Network and access** — the "Public access" toggle (off by
  default — the server listens only on 127.0.0.1). When enabled, the panel
  warns that all devices on the network will be able to connect, and offers to create
  an API key: without a key, any device on the network will be able to make requests.
* **Engine versions** — a card with the installed version, archives on disk,
  rollback, and cleanup (details — section 6).

### 4.2 Models

* **Catalog** — 63 `.basalt` packs (11 model families, including community packs from
  additional repositories) with descriptions and requirements in seven languages;
  the **"VRAM+RAM" column shows the pack's expert size** — if video memory
  and RAM are less, the missing experts are read from SSD; catalog search.
* **Community packs** — additional Hugging Face repositories; the
  "Check for updates" button compares downloaded packs with the repositories.
* **Downloading** — progress, **pause / resume**, **resumption** after an interruption
  (the file continues from the same byte), queue, cancellation.
* **Context** — a context recommendation for your GPU; a vision
  toggle for supported models.
* **Integrity** — the "Check" button: the size and the `BASALTMF`
  header are compared with the catalog; on a mismatch, re-downloading is offered.
* **Deletion** — protected for running and downloading models (you cannot
  delete what the engine holds or what is being downloaded).

### 4.3 API

* **API server** — OpenAI-compatible and Anthropic-compatible modes (the engine).
* **Access** — the "Public access" toggle (off by default),
  the server port and address.
* **API key** — a toggle (off by default), generation, display,
  copying. The key is needed for public access and client applications.
* **Client configs** — cards for 10 applications and automatic regeneration
  (details — section 7).

### 4.4 Log

Server request log: who requested what. Useful for debugging and
oversight.

### 4.5 Settings

Tabs: **General**, **Engine**, **Storage**, **Updates**, **About**.

* **General** — interface language, theme; "Window and launch": the behavior of the X button
  ("Minimize to tray" (default) or "Quit the program") and the system
  shortcut (Start menu / .desktop).
* **Engine** — installed version and fork; "Version storage": the list
  of archives on disk, rollback, deletion, "Refresh list", "All fork releases",
  "Delete all".
* **Storage** — the models folder and moving it ("Change folder" — models
  are copied to the new folder with a check); the list of installed models and
  disk space.
* **Updates** — checking for manager and engine updates at startup;
  panel auto-update.
* **About** — version, license, repository.

## 5. Managing models

### 5.1 Downloading

1. The "Models" tab → pick a family and a quantization version in the catalog
   (description, requirements, expert size in VRAM+RAM; the
   "recommended" badge — the best pack of the family that fits your PC's memory).
2. The "Download" button — download with progress.
3. **Pause / resume** — a button on the download card; pausing frees the
   stream, and the queue takes its place.
4. **Resumption** — if the connection dropped (or the power went out), on the next
   launch the panel will continue the download from the same byte (HTTP `Range`) — a full
   re-install is not needed.
5. Queue: you can download several packs; cancellation — via the button on the card.

### 5.2 Integrity and launch

* Before launch the panel checks the model: the size and the `BASALTMF` header (our
  pack format) — the source of truth, not the old catalog. There are no false
  "model is broken" errors when the pack is intact.
* The "Check" button — a manual integrity check.
* **Deletion protection** — you cannot delete a model held by the engine
  (running) or being downloaded. The notion of a "primary model" is
  not used: only what is actually running is protected.

### 5.3 Moving the models folder

"Settings" → "Folders" → specify a new path → the move will copy the files and
check integrity. The old folder is deleted after a successful move.

## 6. The Basalt engine

### 6.1 Installation and versions

* The engine is installed from the fork's releases for your card (`sm_86` / `sm_89` /
  `sm_120`/`sm_121`). The panel downloads the version archive, unpacks it, and
  generates `run.sh` / `run.bat`.
* **Version storage:** each installed/downloaded version is kept
  as an archive in the state directory (`VERSIONS_DIR/<fork>/<tag>`), no more than
  the given limit per fork. The active tree lives its own life: switching versions
  only swaps the archive's "payload" — models, configs, and the local
  environment are untouched.
* **Rollback and cleanup:** the "Engine versions" card — the list of versions on disk,
  "Roll back" to the previous one, "Delete" / "Delete all" (freeing space),
  "Refresh list" (the fork's release cache).
* **All fork releases** — you can install any version from the releases.

### 6.2 Changing the fork and the GPU

* Switching versions and switching forks do not touch models and settings (the models folder
  is separate).
* If you replaced the card: the panel shows that the folder contains a build for a different
  architecture, the "Launch" button is disabled, and installing the engine
  for your card is offered. "Skip" only dismisses the warning — launch is blocked
  until the mismatch is resolved; "Check again" re-detects the card.
* Version archives are organized by forks: foreign archives (after a card change)
  cannot be installed or rolled back — they just take up space, but are not deleted
  (you can switch the card back).

## 7. Client applications

The panel generates ready-made configs for 10 client applications: **OpenCode,
Continue, Zed, Goose, Aider, Cline, Crush, OpenClaude, DeepSeek Harness,
OpenClaw**.

* **"This PC"** — writes the config into the application's settings on this computer
  (address, key, mode).
* **"Other PC"** — puts the ready-made configs into `Downloads/basalt-clients`
  with README.txt: copy them to another computer (the access mode does not matter).

**Automatic config regeneration.** The "Auto-regenerate configs" setting —
a card on "Server access" (API section). When it is enabled, the manager
updates client configs on events that change the server's state: model download, saving launch
parameters, network change, moving the models folder.
Only configs that the manager has already written (the "written" marker
on the client card) are updated — for "This PC" and "Other PC" (per the target
from settings). For applications that are not connected, nothing is created: neither new
files nor new folders. The global OpenCode config
(`~/.config/opencode/opencode.json`; on Windows — `%USERPROFILE%\.config\opencode\`)
is not overwritten: foreign providers are preserved; if the file cannot be parsed as
JSON — the ready-made snippet is placed in `Downloads/basalt-clients`. On panel removal,
client configs are not cleaned up: the Basalt block is removed by a button on the
client card.

Deleting a client config — a button on the client card. The shortcut —
a separate card (creation and deletion).

## 8. Tray and window

### 8.1 Tray

* An icon in the system tray (Linux — D-Bus, Windows — Win32).
* Menu: **"Open panel"** (window or browser), the status of the Basalt
  server (live), **"Quit"**.
* "Quit" stops only the server started by this instance of the manager;
  the engine unloads the model and shuts down cleanly.

### 8.2 Window

* Native window: Linux — GTK3 + WebKit2GTK (system libraries), Windows —
  WebView2 (its own Win32 window).
* The behavior of the X button ("Settings" → "Program window"): "Minimize to tray"
  (default, the icon remains) or "Quit the program".
* If no window is available (no libraries/display/runtime, or `--no-browser`) —
  the panel works in the browser: `http://127.0.0.1:8090`.

### 8.3 Autostart

* Linux: `--install --autostart` — user autostart
  (`~/.config/autostart/basalt-manager.desktop`), survives image updates
  on immutable systems.
* Windows: the installer checkbox ("Autostart at login") — a value in
  `HKCU\...\Run` (`BasaltManager.exe --no-browser`); removed on uninstall.

### 8.4 Single instance

Launching again does not start a second instance: if the port is occupied by another
instance of the manager — the already-running panel will open (Linux: port check;
Windows: mutex + ping). If the port is occupied by another program —
the manager will report it and exit (specify your own port: `--port 8095`).

## 9. Updates

### 9.1 Engine

The "Home" tab → engine card: checking the fork's releases for your card,
installing a new version, rollback, archive cleanup. Models and settings are untouched when
switching versions.

### 9.2 Panel

"Settings" → "Updates":

* **"Check for manager updates at launch"** — if a new version appears,
  the panel will notify you;
* checking GitHub releases: the panel takes the file for its system and architecture
  and updates itself; the new version is applied at the next launch;
* auto-update can be enabled/disabled.

Updates come only from releases on GitHub (the panel repository
`MoonHunterVIP/basalt-manager`); access is anonymous, no token needed.

## 10. Data and paths

| What | Linux | Windows |
| --- | --- | --- |
| Panel program | `~/.local/lib/basalt-manager` (installed copy) | `%LOCALAPPDATA%\Programs\Basalt\manager` |
| Panel state (settings, logs, caches, version archives) | `~/.local/share/basalt-manager` | `%LOCALAPPDATA%\Programs\Basalt\state` |
| Engine (builds, launch scripts) | `~/Basalt` | `%LOCALAPPDATA%\Programs\Basalt\engine` |
| Models (default) | `~/Basalt/models` | `%LOCALAPPDATA%\Programs\Basalt\models` |
| "For another PC" configs | `~/Downloads/basalt-clients` | `Downloads\basalt-clients` |

* The panel state is shared between the binary, the installed copy, and the AppImage —
  reinstalling does not lose settings.
* The server log — `server.log` in the state directory (with rotation); the panel's own
  output goes to the console (stdout/stderr).
* Backup: it is enough to copy the state, engine, and
  models directories (or move the folders in Settings).

## 11. Uninstallation

### Linux

```bash
./basalt-manager-panel --uninstall              # copy in ~/.local (logs are deleted anyway)
./basalt-manager-panel --uninstall --purge      # + settings
./basalt-manager-panel --uninstall --models     # + the models folder
./basalt-manager-panel --uninstall --engine     # + the engine folder (+ vision cache in $TMPDIR)
./basalt-manager-panel --uninstall --full       # everything, no questions
```

The engine and models are preserved (unless the corresponding flag is given); logs
(`*.log` in the state directory) are always deleted without asking. The AppImage and
tar.gz are removed simply by deleting the file/folder.

### Windows

* **Normally:** "Settings → Apps → Basalt Manager → Uninstall". The first thing the
  uninstaller shows is one form with three checks — "Also delete the program's settings",
  "Delete the models folder (installed .basalt)", "Delete the Basalt engine (its folder)" —
  all three off by default (a silent uninstall does not set them either). The decision is
  visible before anything disappears from the disk. After the form it shuts down the running
  panel and its server (otherwise their exe is locked and the folder would remain), removes
  the program, the shortcut and the autostart entry, then deletes what was checked. Logs
  (`*.log` in the state folder) are always deleted without a question; with the engine, the
  vision cache in `%TEMP%` (`basalt-vision-*`) is cleaned up too. The actual engine and
  models folders are taken from `settings.json` (`engine_dir` / `models_dir`); without those
  keys the neighbouring subfolders of the root chosen during installation are used (by
  default `%LOCALAPPDATA%\Programs\Basalt`). The root folder is removed only when nothing
  is left under it (the program subfolder `manager` is always removed by the uninstaller).
* **Via the program:** `BasaltManager.exe --uninstall` — the same questions;
  `--purge` / `--models` / `--engine` — quietly remove the corresponding one (flags
  can be combined); `--full` — remove settings, models, engine and vision cache
  without questions (logs are always deleted).

Client application configs are not affected when the panel is removed in any
mode. Client configs (including the automatically created
`~/.config/opencode/opencode.json`) are not cleaned up by the panel on removal — the Basalt block
is removed by a button on the client card ("Settings" → "Applications").

## 12. Troubleshooting

| Symptom | What to do |
| --- | --- |
| The panel opened in the browser instead of a window | Normal if the native stack is missing: Linux — no GTK/WebKit or display; Windows — no WebView2 Runtime. Install WebView2 ("Settings → Apps") or the distribution's GTK/WebKit libraries |
| Port occupied | If 8090 is occupied by another instance of the manager — the running panel will open. If by another program — specify your own port: `--port 8095` |
| AppImage does not mount | `APPIMAGE_EXTRACT_AND_RUN=1 ./Basalt-Manager-2.0-Linux-x86_64.AppImage` |
| Portable exe does not start ("WebView2Loader.dll missing") | The dll must sit next to the exe (it is included in the ZIP bundle) |
| Model "broken" / does not start | The "Check" button on the "Models" tab: size and `BASALTMF` header; on a mismatch — re-download |
| The engine does not start after a card change | The folder contains a build for a different architecture — install the engine for your card |
| "nvidia-smi not found" | The NVIDIA driver is not installed (R580+ is required) or the card is not NVIDIA |
| The server does not start | The "Log" tab + `server.log` in the state directory |
| Firewall blocks 8080 | Needed only when public access is enabled; when it is off (127.0.0.1 only) the firewall is not prompted |
| Download interrupted | Resumption is automatic: on the next launch it continues from the same byte |

## 13. Quick reference: commands

```bash
# launch
./basalt-manager-panel                     # panel at http://127.0.0.1:8090
./basalt-manager-panel --port 8095         # a different port
./basalt-manager-panel --lang=en           # English interface
./basalt-manager-panel --no-browser        # without browser (window)
./basalt-manager-panel --no-tray           # without tray

# install / uninstall (Linux)
./basalt-manager-panel --install
./basalt-manager-panel --install --autostart
./basalt-manager-panel --uninstall [--purge] [--models] [--engine] [--full]

# help
./basalt-manager-panel --help

# basalt terminal (same core as the panel; details — README)
basalt                        # opens the launch wizard in the terminal:
                              # engine → model → parameters → save → launch
basalt launch --model NAME [--plan] [--no-tui] [--yes]
basalt monitor                # TUI monitor: 7 views, `l` key — language;
                              # in the monitor, pressing `q` asks: "just exit"
                              # or "exit and unload the model"
basalt status · basalt doctor · basalt logs --follow
```

## 14. Security

* By default the server listens only on `127.0.0.1` (local mode).
* The API key is stored in the state directory with restricted permissions and is passed
  to the engine as a file (`--api-key-file`), not in the command line.
* When public access is enabled, the panel recommends an API key: without a key
  any device on the network will be able to make requests to the model.
* Updates come only from releases on GitHub (the engine fork for your card and
  the panel repository); access is anonymous, no token needed.
* The Basalt engine and models are distributed under their authors' terms and
  licenses; the panel's code is MIT.

---

*Development details, building from source, and tests are in the
[developer guide](DEVELOPER_GUIDE.md). The `basalt` terminal — every command and flag —
is in the [terminal guide](TERMINAL_GUIDE.md).*