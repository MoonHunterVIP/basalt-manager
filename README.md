<p align="center">
  <img src="basalt-mark.svg" alt="Basalt Manager" width="112">
</p>

<h1 align="center">Basalt Manager</h1>

<h3 align="center">Run Basalt simply.</h3>
<p align="center">Local large models on your NVIDIA card — in a window, in a browser or from the terminal.</p>

<p align="center">
  <a href="#interface">Interface</a> ·
  <a href="#install"><b>Install</b></a> ·
  <a href="#models">Models</a> ·
  <a href="#hardware">Hardware</a> ·
  <a href="#terminal">Terminal</a> ·
  <a href="#help">Help</a>
</p>

<p align="center">
  <a href="https://github.com/MoonHunterVIP/basalt-manager/releases/latest"><img src="https://img.shields.io/badge/download-latest-0ab887" alt="Download the latest Basalt Manager release"></a>
  <img src="https://img.shields.io/badge/version-2.0-orange" alt="Version 2.0">
  <img src="https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows-lightgrey" alt="Platforms: Linux and Windows">
  <img src="https://img.shields.io/badge/Rust-single%20binary-blue" alt="Rust, single binary">
  <img src="https://img.shields.io/badge/GPU-RTX%203000%20%C2%B7%204000%20%C2%B7%205000-green" alt="GPU: RTX 3000 / 4000 / 5000">
  <img src="https://img.shields.io/badge/UI-7%20languages-green" alt="Interface: 7 languages">
  <img src="https://img.shields.io/badge/license-MIT-yellow" alt="MIT license">
</p>

<p align="center"><sub><b>English</b> · <a href="README.ru.md">Русский</a> · <a href="README.zh.md">简体中文</a></sub></p>

<p align="center">
  <img src="docs/screenshots/home-dark.png" alt="Basalt Manager — the launch dashboard with live monitoring" width="100%">
</p>

<p align="center"><sub><i>The Home tab — pick a model, pick a context, press «Start»: the launch card, the expert
map and hardware monitoring all live on one screen.</i></sub></p>

> **One app for every Basalt engine fork.** The Basalt engine is built separately for each NVIDIA
> generation (Ampere, Ada, Blackwell) by different authors. Basalt Manager brings them together:
> it detects your GPU, installs the matching build for you and lets you launch Basalt simply — from
> a window, a browser or the `basalt` terminal. It is the manager, not the engine: it downloads
> engine builds from the forks' releases and never redistributes them. [Hardware →](#hardware)

<details open>
<summary><b>New in 2.0 — the live expert map, a real terminal app, seven languages</b></summary>

* **The expert map.** A live heatmap of all 24 576 MoE experts on the Home tab: where each expert
  lives (VRAM, PCIe, RAM, SSD) and how often the engine uses it right now. Watch your model think.
* **`basalt` — a full terminal app.** The same core as the panel without a window: launch, a six-view
  TUI monitor with charts, model catalog, client configs, doctor. One command does it all.
* **Five-step first-run wizard.** GPU, engine build, folders, model, start — a guided path from an
  empty folder to a running server; the wizard reopens on demand.
* **Seven interface languages.** Russian, English, Spanish, Italian, Korean, Turkish and Chinese for
  the whole panel — catalog descriptions included; the terminal speaks Russian and English.
* **One button, done thinking.** «Start» loads exactly the model on the card; once it is really in
  memory the button becomes «Unload». With unsaved parameter edits it becomes «Apply and restart» —
  there is no third button to hunt for.
* **Windows: a real installer and uninstaller** (Inno Setup): shortcuts, icons, a clean removal that
  actually leaves nothing behind.

</details>

<a id="about"></a>


## What it does

**Basalt Manager** is a single-user control panel for a local large-language-model inference server
(the [Basalt](https://basaltllm.com) engine). It covers the whole cycle from a clean PC to a running
server:

* **detects the NVIDIA GPU generation** and picks the matching engine fork (Ampere / Ada /
  Blackwell) — downloads it from the fork's releases, unpacks it and generates the launch scripts;
* **downloads models from Hugging Face** — a catalog of 63 packs (11 model families, including
  community packs from extra repositories); resumes after a connection drop and has a pause / resume
  button;
* **starts and stops the server** and shows live monitoring: generation and prompt-read speed, VRAM,
  GPU load, CPU, memory and disk — for this PC and for the engine;
* **configures client applications** — ready-made configs for 10 programs (OpenCode, Zed, Cline,
  Continue and others) with one button;
* **runs in its own window** (GTK + WebKit on Linux, WebView2 on Windows) or in a browser; tray icon,
  autostart and seven interface languages.

Everything lives in your home folder: no admin rights, no system directories touched, uninstalling is
deleting a folder. The manager is **one binary file** (Rust): no system Python needed, all pages,
catalogs and icons are embedded into the binary at build time.

### Features

- **GPU matching.** The engine is built for a specific GPU generation, so the manager picks the fork
  by `compute capability` from `nvidia-smi` and refuses to install or run a build made for another
  card. The check runs on first launch, on every manager start, and before every engine install.
- **First-run wizard.** Engine installation, engine and models folders (sane defaults for Windows and
  Linux), model hookup.
- **Engine from the fork's releases for your card.** The manager downloads the version archive,
  unpacks it and generates `run.sh` / `run.bat`. Version archives are kept on disk (rollback and
  cleanup); switching versions or forks leaves models and settings untouched — the models folder is
  separate.
- **Updates.** Both the engine and the panel itself are checked against GitHub releases: the panel
  downloads the file for its system and architecture and can update itself.
- **Models only from Hugging Face.** A catalog of 63 `.basalt` packs (11 model families, including
  community packs from extra repositories) with descriptions and requirements in seven languages; the
  VRAM+RAM column shows the pack's expert size — if VRAM+RAM is smaller, experts are read from SSD;
  integrity check of downloaded packs by the `BASALTMF` header and repository comparison.
- **Resumable downloads.** A connection drop does not start over: the file continues from the same
  byte (HTTP `Range`); a download can be paused and resumed; model queue, cancel and pause — from the
  panel.
- **Monitoring.** Token generation (tok/s), prompt read, VRAM and RAM experts, GPU load, CPU, memory
  and disk; live values and charts.
- **Launch with headroom.** Two resource modes — "Maximum performance" or "Leave room for others":
  reserve VRAM/RAM and share CPU threads so the system stays responsive.
- **A launch card that thinks per model.** It remembers the context and KV format each model was
  launched with, trims the context list to what the model supports (8K…1M) and shows what each size
  costs («128K ≈ +0.7 GB for the KV cache»). «Start» loads exactly the model on the card — and the
  button becomes «Unload» only once the model is really ready in memory.
- **Interface in 7 languages.** Russian, English, Spanish, Italian, Korean, Turkish, Chinese; dark and
  light themes.
- **API server.** OpenAI-compatible and Anthropic-compatible modes, access keys, request log,
  ready-made configs for 10 client applications.
- **System integration.** Native window or browser, tray with menu, autostart, application-menu
  shortcut, models folder relocation, single-instance (a second launch does not start a second copy).

<a id="interface"></a>

### Interface

Dark theme throughout (light included, one click away). The live expert map — the heatmap of all
the model's experts and generation charts — sits under the launch card:

<p align="center">
  <img src="docs/screenshots/monitor-dark.png" alt="Basalt Manager — live expert map and generation charts" width="840">
</p>

<p align="center"><sub><i>576 cells covering all 24 576 experts: colour shows where an expert lives, the glow shows
how often the engine uses it right now. Next to it: token generation, prompt read and expert residency.</i></sub></p>

<p align="center">
  <img src="docs/screenshots/models.png" alt="Basalt Manager — model catalog with fit badges" width="840">
</p>

<p align="center"><sub><i>The Models tab — 63 packs from 11 families, each badge computed for your hardware;
downloads pause, resume and verify by checksum.</i></sub></p>

<p align="center">
  <img src="docs/screenshots/api.png" alt="Basalt Manager — API tab with client configs" width="840">
</p>

<p align="center"><sub><i>The API tab — OpenAI- and Anthropic-compatible access, keys, and one-click configs
for ten client applications.</i></sub></p>

Tabs: **Home** (model launch with headroom, expert map and monitoring), **Models** (catalog and
downloads), **API** (access, keys, client configs), **Log** (server requests), **Settings**
(storage, engine, language, theme, updates).

<a id="models"></a>

## Models

The manager downloads `.basalt` model packs from Hugging Face — a catalog of 63 packs across 11 model
families (including community packs from extra repositories), with descriptions and hardware
requirements in seven languages. The «VRAM+RAM» column shows a pack's expert size: if your VRAM+RAM
is smaller than the pack, the experts are read from SSD (slower, but it still runs). Downloaded packs
are integrity-checked by the `BASALTMF` header and compared against the source repositories.
[Screenshot →](#interface)

Models belong to their authors; the manager downloads them at runtime and does not redistribute them.

<a id="hardware"></a>

## Hardware

The key is `compute capability` from `nvidia-smi`; the card name is only a fallback.

| Card | Architecture | Engine fork |
| --- | --- | --- |
| RTX 3000 (3090, 3080, 3070, 3060), RTX A6000/A5000 | `sm_86` | [dunkman/Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) |
| RTX 4000 (4090, 4080, 4070, 4060), RTX 6000 Ada, L4 | `sm_89` | [KurrynDev13/Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) |
| RTX 5000 (5090, 5080, 5070, 5060), RTX PRO Blackwell, DGX Spark | `sm_120`, `sm_121` | [jesdga95/basalt](https://github.com/jesdga95/basalt) |
| Turing / datacenter Ampere / Hopper / Blackwell B100 (`sm_75`, `sm_80`, `sm_90`, `sm_100`) | — | no ready builds: install and launch are blocked |
| card unreadable | — | «cannot detect the GPU»: install and launch are blocked |

What this means in practice:

- **The check is not one-off.** The card is verified on first install, on every manager start, and
  before every engine install or launch.
- **The engine folder can only be moved as a whole.** All builds live in `~/Basalt`
  (`%LOCALAPPDATA%\Programs\Basalt\engine` on Windows); the models folder is separate — switching versions or forks
  leaves models and settings untouched.
- **If the card was replaced**, the manager shows that the folder holds a build of another
  architecture, the «Run» button becomes inactive, and installing the engine for your card is offered
  instead. The «Skip» button only dismisses the warning — launch stays blocked until the mismatch is
  resolved; «Re-check» asks the GPU again.

**The engine is a separate project.** Basalt Manager neither bundles nor redistributes the engine. It
downloads engine archives from the releases of the fork that matches your card:
[Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) ·
[Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) ·
[basalt](https://github.com/jesdga95/basalt) ·
upstream [basaltllm.com](https://basaltllm.com).

## Requirements

* **OS:** Linux x64 (Ubuntu 22.04+, Fedora 38+, Arch and any fresh distribution; works on immutable
  ones too — Bazzite, Silverblue) or Windows 10/11 x64.
* **No system Python needed.** The panel is a pure Rust binary (pages and catalogs are embedded into
  it). The Basalt engine is a Python server, but the manager sets up its local environment (uv +
  Python 3.12 + cuBLAS) inside its own folder; the user does not need to install anything.
* **GPU:** NVIDIA of one of three generations — RTX 30xx (`sm_86`), RTX 40xx (`sm_89`) or RTX 50xx
  (`sm_120`/`sm_121`); driver R580 or newer. On other generations install and launch are not offered.
* **Windows:** WebView2 Runtime (usually already installed — Edge/Office puts it there; the panel
  checks and hints if it is missing).
* **Linux (native window):** system GTK 3 and WebKit2GTK libraries (present in distributions with a
  graphical environment; if missing, the panel honestly runs in a browser).
* **Internet:** the engine is downloaded from GitHub (releases of the fork for your card), models —
  from Hugging Face.
* **Ports:** panel — 8090, engine — 8080 (set by flag/setting).

<a id="install"></a>

## Install

The desktop panel and the `basalt` terminal are installed **separately** — but they share
the same folders, settings and engine build, so use one, both or side by side.

### Desktop app (panel)

**[Download Basalt Manager for Windows or Linux →](https://github.com/MoonHunterVIP/basalt-manager/releases/latest)**

Run the installer for your system. The first-run wizard detects your GPU, installs the
matching engine build and hooks up a model. The panel is one binary file — no system
Python needed.

<sub>Files: `Basalt-Manager-2.0-Windows-Setup.exe` · `Basalt-Manager-2.0-Linux-x86_64.AppImage` · `Basalt-Manager-2.0-Linux-x86_64.tar.gz`</sub>

[Full install guide](docs/INSTALL.md) — AppImage, portable tar.gz, a system copy, uninstall.

### Terminal app (`basalt`)

The same server capabilities without a window: launch, monitoring, models and client
connections — through the same core as the panel. The one-liner installs **only the
terminal** (the panel is installed separately, above):

**Linux (x86_64)**

```bash
curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
```

**Windows (PowerShell)**

```powershell
irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
```

On Windows, open a new terminal afterwards, then run `basalt launch`. The installer asks
whether to add the terminal to your PATH. Details — in the [install guide](docs/INSTALL.md)
and the [terminal section](#terminal) below.

## Quick start

1. **Launch the panel** — the first-run wizard opens.
2. **Install the engine** — the manager detects your GPU and downloads the matching fork; pick the
   engine and models folders (or keep the defaults).
3. **Download a model** — the «Models» tab: catalog with descriptions and memory use; the «Download»
   button — download with progress, pause and resume.
4. **Start** — the «Home» tab: pick a model and context, press «Start»; the button turns into
   «Unload» once the model is loaded. Below the card is live monitoring.
5. **Connect clients** — «Settings» → configs for 10 client applications; the API key is on the «API»
   tab.

Details — in the [user guide](docs/USER_GUIDE.md), with [screenshots](#interface) above.

<a id="terminal"></a>

## The `basalt` terminal

The same server capabilities without a window: launch, monitoring, models and client
connections — through the same core as the panel (same folders, settings, catalog and
engine fork), so panel and terminal can be used side by side. It is a single
dependency-free binary.

<p align="center">
  <img src="docs/media/terminal-monitor.png" alt="basalt monitor — TUI with six live views" width="820">
</p>

*`basalt monitor` — six live views: overview, serving, requests, hardware, logs and connect.*

Install it with the one-line command in [Install](#install) — it asks whether to add
`basalt` to your PATH — or build it from source. **How to use it** (every command, flag
and example) — in the [terminal guide](docs/TERMINAL_GUIDE.md).

## Command-line flags

```
basalt-manager-panel [--port PORT] [--lang LANG] [--no-browser] [--no-tray]
                     [--install] [--uninstall] [--launch] [--autostart]
                     [--purge] [--models] [--engine] [--full] [-h | --help]
```

| Flag | Purpose |
| --- | --- |
| `--port PORT` | panel port (default 8090) |
| `--lang LANG` | interface language: ru, en, es, it, ko, tr, zh |
| `--no-browser` | do not open a browser automatically (do not create a native window) |
| `--no-tray` | do not create a tray icon |
| `--install` | install a copy into the system (~/.local: shortcut, launcher) |
| `--install --autostart` | install + start at login (tray) |
| `--install --launch` | install + launch the panel immediately |
| `--uninstall` | remove the installed copy (engine and models are kept; logs are always deleted) |
| `--uninstall --purge` | also the settings |
| `--uninstall --models` | also the models folder |
| `--uninstall --engine` | also the engine folder with all its contents (+ vision cache in %TEMP%) |
| `--uninstall --full` | remove everything cleanly (settings, models, engine; logs are deleted anyway), no questions |

If the port is taken by another manager instance — the running panel opens; if taken by another
program — the manager reports it and exits.

## Data and paths

| What | Linux | Windows |
| --- | --- | --- |
| Panel program | `~/.local/lib/basalt-manager` (installed copy) | `%LOCALAPPDATA%\Programs\Basalt\manager` |
| Panel state (settings, logs, caches) | `~/.local/share/basalt-manager` | `%LOCALAPPDATA%\Programs\Basalt\state` |
| Engine (builds, launch scripts) | `~/Basalt` | `%LOCALAPPDATA%\Programs\Basalt\engine` |
| Models (default) | `~/Basalt/models` | `%LOCALAPPDATA%\Programs\Basalt\models` |
| Engine version archives | in the panel state | in the panel state |

On Windows everything lives under one folder, by default `%LOCALAPPDATA%\Programs\Basalt`
(`manager` — the program, `engine`, `models`, `state` — settings and the log). The wizard asks
for that root, and the program finds it itself: when the exe sits in a folder called `manager`,
its parent becomes the root, so the installer and the manager cannot disagree about paths.
Copies installed by 1.2 into `%LOCALAPPDATA%\Basalt` keep using their own data — the 2.0
installer recognises that root and installs the program there. The engine and models folders can
be relocated in the settings (their own paths in the JSON settings or the folder picker for
models): relocating models copies the files to the new disk and checks integrity. The panel
state is shared by the binary, the installed copy and the AppImage.

> **Windows installs of 1.0/1.1 and 1.2.** A 1.2 copy keeps its own root: the program
> derives the root from its own location (the parent of the `manager` folder it sits in),
> so its `engine`, `models` and `state` stay where they are, and the 2.0 wizard offers that
> same folder. Installs of 1.0/1.1 — settings in `%LOCALAPPDATA%\basalt-manager`, engine
> files loose in the `Basalt` root — are not migrated. Point the wizard at
> `%LOCALAPPDATA%\Basalt` if you want its `models` folder to stay the model folder, and
> install the engine again (the old loose files can then be deleted); or copy the models
> into `<root>\models` of the new root yourself. Delete the obsolete
> `%LOCALAPPDATA%\basalt-manager` once you no longer need it. Linux paths are unchanged.
## Updates

* **Engine** — the «Home» tab: check the fork's releases for your card, list of versions on disk,
  install a new one, rollback, clean up old archives. Models and settings are untouched when
  switching versions.
* **Panel** — «Settings» → «Updates»: check GitHub releases, the panel downloads the file for its
  system and architecture and updates itself; the new version applies on the next launch. Auto-update
  can be enabled/disabled.

<a id="help"></a>

## Help

### Troubleshooting

* **Port taken.** If 8090 is taken by another manager instance — the running panel opens. If taken by
  another program — pick your own port: `--port 8095`.
* **No native window (Linux).** If the system GTK/WebKit libraries are missing or there is no display
  — the panel runs in a browser automatically. This is normal for servers and minimal environments.
* **WebView2 not found (Windows).** The panel checks the runtime in the registry and hints if it is
  missing: install the WebView2 Runtime (Edge puts it there, or the separate Microsoft package). Until
  then the panel runs in a browser.
* **AppImage does not mount.** Run it with `APPIMAGE_EXTRACT_AND_RUN=1` (see above).
* **Model does not launch / «corrupt».** The panel compares the size and the `BASALTMF` header of the
  downloaded pack; on mismatch it offers to re-download. Integrity can be checked with the «Check»
  button on the «Models» tab.
* **Engine does not launch after a GPU swap.** The folder holds a build of another architecture —
  install the engine for your card (button in the panel).
* **Logs.** The «Log» tab — server requests (the `server.log` file in the state directory, with
  rotation); the panel's own output goes to the console (stdout/stderr).

### Guides and support

* [User guide](docs/USER_GUIDE.md) · [Install guide](docs/INSTALL.md) ·
  [Terminal guide](docs/TERMINAL_GUIDE.md) · [Developer guide](docs/DEVELOPER_GUIDE.md)
* In Russian: [руководство пользователя](docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md) ·
  [терминал](docs/РУКОВОДСТВО-ТЕРМИНАЛА.md) · [разработчикам](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md)
* [All docs](docs) · [Changelog](CHANGELOG.md) ·
  [Report a bug](https://github.com/MoonHunterVIP/basalt-manager/issues/new/choose)

## Building from source

Short version (full guide — [docs/DEVELOPER_GUIDE.md](docs/DEVELOPER_GUIDE.md)):

```bash
cd rust
cargo build --release -j 2                          # Linux: target/release/basalt-manager-panel
cargo build --release -j 2 --target x86_64-pc-windows-gnu   # Windows (cross, mingw needed)
cargo test --release -j 2                           # unit tests
bash tests/run_all.sh                               # test battery
```

Build kits: `tools/build-appimage-rust.sh` (AppImage), `tools/build-tarball-rust.sh` (tar.gz),
`tools/build-installer-windows.sh` (Windows installer + portable + zip, cross-built under Wine).

## Tests

```bash
bash tests/run_all.sh
```

The battery spins up sandbox directories and ports (8091+) and never touches the live manager's
settings or models: the panel HTTP contract and pages in 7 languages (`rusttest`), lifecycle,
downloader with resume, client configs, install/uninstall, tray, updates. Manual window test —
`tests/rustwindtest.py` (opens a real window).

## Credits

The Basalt Manager interface and documentation structure are inspired by
[Strata](https://github.com/Niko1221/Strata); some layout and interaction ideas follow Strata's
patterns. The Basalt Manager code is an original Rust implementation. The Basalt inference engine and
the models are separate projects by their authors — see [NOTICES.md](NOTICES.md).

## License

The manager code is MIT (see [LICENSE](LICENSE)). The Basalt engine and models are distributed under
their authors' terms and licenses. Copyright notices — see [NOTICES.md](NOTICES.md).

## Links

- Engine forks: [Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) ·
  [Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) ·
  [basalt](https://github.com/jesdga95/basalt)
- Engine upstream: [basaltllm.com](https://basaltllm.com)
- Bugs and suggestions — in [issues](https://github.com/MoonHunterVIP/basalt-manager/issues)
- User guide: [docs/USER_GUIDE.md](docs/USER_GUIDE.md)
- Developer guide: [docs/DEVELOPER_GUIDE.md](docs/DEVELOPER_GUIDE.md)
- Terminal guide: [docs/TERMINAL_GUIDE.md](docs/TERMINAL_GUIDE.md)