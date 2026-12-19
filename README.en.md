<div align="center">

<img src="basalt-mark.svg" alt="Basalt Manager" width="110">

# Basalt Manager

**A local LLM server control panel: the manager detects your GPU, installs the
right Basalt engine build, downloads models, runs the server and shows what is
happening — in its own window or in a browser. One binary file, no system
dependencies.**

![Version](https://img.shields.io/badge/version-1.0-orange)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows-lightgrey)
![Rust](https://img.shields.io/badge/Rust-single%20binary-blue)
![GPU](https://img.shields.io/badge/GPU-RTX%203000%20%C2%B7%204000%20%C2%B7%205000-green)
![UI](https://img.shields.io/badge/UI-7%20languages-green)
![License](https://img.shields.io/badge/license-MIT-yellow)

[🇷🇺 Русский](README.md) | 🇬🇧 English | [🇨🇳 简体中文](README.zh.md)

</div>

---

## About

**Basalt Manager** is a single-user control panel for a local large-language-model
inference server (the [Basalt](https://basaltllm.com) engine). The manager
covers the whole cycle from a clean PC to a running server:

* **detects the NVIDIA GPU generation** and picks the matching engine fork
  (Ampere / Ada / Blackwell) — downloads it from the fork's releases, unpacks
  it and generates the launch scripts;
* **downloads models from Hugging Face** — a catalog of 53 packs (9 model
  families, including community packs from extra repositories); resumes after
  a connection drop and has a pause / resume button;
* **starts and stops the server** and shows live monitoring: generation and
  prompt-read speed, VRAM, GPU load, CPU, memory and disk — for this PC and
  for the engine;
* **configures client applications** — ready-made configs for 10 programs
  (OpenCode, Zed, Cline, Continue and others) with one button;
* **runs in its own window** (GTK + WebKit on Linux, WebView2 on Windows) or in
  a browser; tray icon, autostart and seven interface languages.

Everything lives in your home folder: no admin rights, no system directories
touched, uninstalling is deleting a folder. The manager is **one binary file**
(Rust): no system Python needed, all pages, catalogs and icons are embedded
into the binary at build time.

### Features

- **GPU matching.** The engine is built for a specific GPU generation, so the
  manager picks the fork by `compute capability` from `nvidia-smi` and refuses
  to install or run a build made for another card. The check runs on first
  launch, on every manager start, and before every engine install.
- **First-run wizard.** Engine installation, engine and models folders ( sane
  defaults for Windows and Linux), model hookup.
- **Engine from the fork's releases for your card.** The manager downloads the
  version archive, unpacks it and generates `run.sh` / `run.bat`. Version
  archives are kept on disk (rollback and cleanup); switching versions or
  forks leaves models and settings untouched — the models folder is separate.
- **Updates.** Both the engine and the panel itself are checked against GitHub
  releases: the panel downloads the file for its system and architecture and
  can update itself.
- **Models only from Hugging Face.** A catalog of 53 `.basalt` packs (9 model
  families, including community packs from extra repositories) with
  descriptions and requirements in seven languages; the VRAM+RAM column shows
  the pack's expert size — if VRAM+RAM is smaller, experts are read from SSD;
  integrity check of downloaded packs by the `BASALTMF` header and repository
  comparison.
- **Resumable downloads.** A connection drop does not start over: the file
  continues from the same byte (HTTP `Range`); a download can be paused and
  resumed; model queue, cancel and pause — from the panel.
- **Monitoring.** Token generation (tok/s), prompt read, VRAM and RAM
  experts, GPU load, CPU, memory and disk; live values and charts.
- **Interface in 7 languages.** Russian, English, Spanish, Italian, Korean,
  Turkish, Chinese; dark and light themes.
- **API server.** OpenAI-compatible and Anthropic-compatible modes, access
  keys, request log, ready-made configs for 10 client applications.
- **System integration.** Native window or browser, tray with menu, autostart,
  application-menu shortcut, models folder relocation, single-instance
  (a second launch does not start a second copy).

### Interface

Dark theme — model launch and hardware monitoring:

![Main panel, dark theme](docs/screenshots/ui-dark.jpeg)

Light theme — the same screen:

![Main panel, light theme](docs/screenshots/ui-light.jpeg)

Tabs: **Home** (model launch and monitoring), **Models** (catalog and
downloads), **API** (modes and keys), **Log** (server requests),
**Settings** (folders, language, theme, updates).

## How the GPU is recognized

The key is `compute capability` from `nvidia-smi`; the card name is only a
fallback.

| Card | Architecture | Engine fork |
| --- | --- | --- |
| RTX 3000 (3090, 3080, 3070, 3060), RTX A6000/A5000 | `sm_86` | [dunkman/Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) |
| RTX 4000 (4090, 4080, 4070, 4060), RTX 6000 Ada, L4 | `sm_89` | [KurrynDev13/Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) |
| RTX 5000 (5090, 5080, 5070, 5060), RTX PRO Blackwell, DGX Spark | `sm_120`, `sm_121` | [jesdga95/basalt](https://github.com/jesdga95/basalt) |
| Turing / datacenter Ampere / Hopper / Blackwell B100 (`sm_75`, `sm_80`, `sm_90`, `sm_100`) | — | no ready builds: install and launch are blocked |
| card unreadable | — | «cannot detect the GPU»: install and launch are blocked |

What this means in practice:

- **The check is not one-off.** The card is verified on first install, on
  every manager start, and before every engine install or launch.
- **The engine folder can only be moved as a whole.** All builds live in
  `~/Basalt` (`%LOCALAPPDATA%\Basalt` on Windows); the models folder is
  separate — switching versions or forks leaves models and settings untouched.
- **If the card was replaced**, the manager shows that the folder holds a
  build of another architecture, the «Run» button becomes inactive, and
  installing the engine for your card is offered instead. The «Skip» button
  only dismisses the warning — launch stays blocked until the mismatch is
  resolved; «Re-check» asks the GPU again.

## Requirements

* **OS:** Linux x64 (Ubuntu 22.04+, Fedora 38+, Arch and any fresh
  distribution; works on immutable ones too — Bazzite, Silverblue) or
  Windows 10/11 x64.
* **No system Python needed.** The panel is a pure Rust binary (pages and
  catalogs are embedded into it). The Basalt engine is a Python server, but
  the manager sets up its local environment (uv + Python 3.12 + cuBLAS)
  inside its own folder; the user does not need to install anything.
* **GPU:** NVIDIA of one of three generations — RTX 30xx (`sm_86`),
  RTX 40xx (`sm_89`) or RTX 50xx (`sm_120`/`sm_121`); driver R580 or newer.
  On other generations install and launch are not offered.
* **Windows:** WebView2 Runtime (usually already installed — Edge/Office puts
  it there; the panel checks and hints if it is missing).
* **Linux (native window):** system GTK 3 and WebKit2GTK libraries (present in
  distributions with a graphical environment; if missing, the panel honestly
  runs in a browser).
* **Internet:** the engine is downloaded from GitHub (releases of the fork for
  your card), models — from Hugging Face.
* **Ports:** panel — 8090, engine — 8080 (set by flag/setting).

## Installation

### Linux

**Method 1 — AppImage (recommended).** One file, nothing installed, no system
Python needed — works on a clean system and on Bazzite:

```bash
chmod +x Basalt-Manager-1.0-Linux-x86_64.AppImage
./Basalt-Manager-1.0-Linux-x86_64.AppImage
```

AppImage mounts its content via FUSE. If FUSE is unavailable in the image
(message about `libfuse` / `failed to mount`), run without mounting:

```bash
APPIMAGE_EXTRACT_AND_RUN=1 ./Basalt-Manager-1.0-Linux-x86_64.AppImage
```

**Method 2 — portable tar.gz.** Unpack and run the binary:

```bash
tar xzf Basalt-Manager-1.0-Linux-x86_64.tar.gz
cd Basalt-Manager-1.0-Linux-x86_64
./basalt-manager-panel            # panel at http://127.0.0.1:8090
```

To install a copy into the system (no root, everything in home — shortcut,
launcher, autostart on request):

```bash
./basalt-manager-panel --install              # install + launch
./basalt-manager-panel --install --autostart  # + start at login (tray)
```

After installation, launch with the `basalt-manager` launcher or from the
application menu. Removing the copy: `./basalt-manager-panel --uninstall`
(engine and models are kept; `--purge` — also settings and logs, `--models` —
the models folder).

### Windows

**Installer (recommended):** `Basalt-Manager-1.0-Windows-Setup.exe` — copies the
program into the system, creates a Start-menu shortcut, offers autostart. Launch —
`BasaltManager.exe` from the Start menu.

**Portable:** `Basalt-Manager-1.0-Windows-Portable.zip` — archive with the
portable file and `WebView2Loader.dll`; nothing installed, run it from anywhere.

State (settings, logs) is stored in `%LOCALAPPDATA%\basalt-manager`; the panel
installs the engine and models itself on first run.

### From source

Rust (1.77+) and cargo are needed:

```bash
cd rust
cargo build --release -j 2
./target/release/basalt-manager-panel
```

Cross-building for Windows and the kits (AppImage, tar.gz, installer) — in the
[developer guide](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md).

## Quick start

1. **Launch the panel** — the first-run wizard opens.
2. **Install the engine** — the manager detects your GPU and downloads the
   matching fork; pick the engine and models folders (or keep the defaults).
3. **Download a model** — the «Models» tab: catalog with descriptions and
   memory use; the «Download» button — download with progress, pause and
   resume.
4. **Start the server** — the «Home» tab: pick a model and press «Run»; below
   is live monitoring.
5. **Connect clients** — «Settings» → configs for 10 client applications; the
   API key is on the «API» tab.

Details — in the [user guide](docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md).

## Command-line flags

```
basalt-manager-panel [--port PORT] [--lang LANG] [--no-browser] [--no-tray]
                     [--install] [--uninstall] [--launch] [--autostart]
                     [--purge] [--models] [-h | --help]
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
| `--uninstall` | remove the installed copy (engine and models are kept) |
| `--uninstall --purge` | also settings and logs |
| `--uninstall --models` | also the models folder |

If the port is taken by another manager instance — the running panel opens; if
taken by another program — the manager reports it and exits.

## Data and paths

| What | Linux | Windows |
| --- | --- | --- |
| Panel state (settings, logs, caches) | `~/.local/share/basalt-manager` | `%LOCALAPPDATA%\basalt-manager` |
| Engine (builds, launch scripts) | `~/Basalt` | `%LOCALAPPDATA%\Basalt` |
| Models (default) | `~/Basalt/models` | `%LOCALAPPDATA%\Basalt\models` |
| Engine version archives | in the panel state | in the panel state |

The engine and models folders can be relocated in the settings («Folders»):
relocating models copies the files to the new disk and checks integrity. The
panel state is shared by the binary, the installed copy and the AppImage.

## Updates

* **Engine** — the «Home» tab: check the fork's releases for your card, list
  of versions on disk, install a new one, rollback, clean up old archives.
  Models and settings are untouched when switching versions.
* **Panel** — «Settings» → «Updates»: check GitHub releases, the panel
  downloads the file for its system and architecture and updates itself; the
  new version applies on the next launch. Auto-update can be enabled/disabled.

## Troubleshooting

* **Port taken.** If 8090 is taken by another manager instance — the running
  panel opens. If taken by another program — pick your own port:
  `--port 8095`.
* **No native window (Linux).** If the system GTK/WebKit libraries are missing
  or there is no display — the panel runs in a browser automatically. This is
  normal for servers and minimal environments.
* **WebView2 not found (Windows).** The panel checks the runtime in the
  registry and hints if it is missing: install the WebView2 Runtime (Edge puts
  it there, or the separate Microsoft package). Until then the panel runs in
  a browser.
* **AppImage does not mount.** Run it with `APPIMAGE_EXTRACT_AND_RUN=1`
  (see above).
* **Model does not launch / «corrupt».** The panel compares the size and the
  `BASALTMF` header of the downloaded pack; on mismatch it offers to re-download.
  Integrity can be checked with the «Check» button on the «Models» tab.
* **Engine does not launch after a GPU swap.** The folder holds a build of
  another architecture — install the engine for your card (button in the panel).
* **Logs.** The «Log» tab — server requests (the `server.log` file in the state
  directory, with rotation); the panel's own output goes to the console
  (stdout/stderr).

## Building from source

Short version (full guide — [docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md)):

```bash
cd rust
cargo build --release -j 2                          # Linux: target/release/basalt-manager-panel
cargo build --release -j 2 --target x86_64-pc-windows-gnu   # Windows (cross, mingw needed)
cargo test --release -j 2                           # unit tests
bash tests/run_all.sh                               # test battery
```

Build kits: `tools/build-appimage-rust.sh` (AppImage),
`tools/build-tarball-rust.sh` (tar.gz), `tools/build-installer-windows.sh`
(Windows installer + portable + zip, cross-built under Wine).

## Tests

```bash
bash tests/run_all.sh
```

The battery spins up sandbox directories and ports (8091+) and never touches
the live manager's settings or models: the panel HTTP contract and pages in
7 languages (`rusttest`), lifecycle, downloader with resume, client configs,
install/uninstall, tray, updates. Manual window test — `tests/rustwindtest.py`
(opens a real window).

## License

The manager code is MIT (see [LICENSE](LICENSE)). The Basalt engine and models
are distributed under their authors' terms and licenses. Copyright notices —
see [NOTICES.md](NOTICES.md).

## Links

- Engine forks: [Basalt-Ampere](https://github.com/dunkman/Basalt-Ampere) ·
  [Basalt-Ada](https://github.com/KurrynDev13/Basalt-Ada) ·
  [basalt](https://github.com/jesdga95/basalt)
- Engine upstream: [basaltllm.com](https://basaltllm.com)
- Bugs and suggestions — in [issues](https://github.com/MoonHunterVIP/basalt-manager/issues)
- User guide: [docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md](docs/РУКОВОДСТВО-ПОЛЬЗОВАТЕЛЯ.md)
- Developer guide: [docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md](docs/РУКОВОДСТВО-РАЗРАБОТЧИКА.md)