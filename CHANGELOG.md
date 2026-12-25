# Changelog

All notable changes to Basalt Manager are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project adheres to [Semantic Versioning](https://semver.org/).

## [1.2] — 2026-12-24

### Added

- **Model catalog: +9 packs (54 → 63), all seven interface languages.** Mistral 5 Nano
  (`jesdga/Mistral-5-Nano-Basalt` — MoE 95B / ~7B active, 1M context, vision, MTP
  drafter); DeepSeek V4.1 Flash 1214 STQ — four levels (1.75–3.25 bpw; the entry pack
  carries v2 quality); Muse Glimmer 1.5 30B STQ PAIR1 — four levels (2.0–4.0 bpw plus
  Attn tiers). The generator `tools/gen-catalog.py` was updated in lockstep
  (regeneration stays idempotent); catalog cards learned the MXFP4 quantization label
  and a «context/vision» line for the new Mistral 5 family.

### Changed

- **The launch card now has two states: «Start» and «Unload».** «Start» brings up the server and
  loads the model with the card's parameters in one click. When a model is loaded — and only when
  the engine actually reports it ready — the button becomes «Unload», which first takes the model
  out of memory (engine `POST /v1/unload`) and then stops the engine server — the whole lifecycle
  in one control. While the model is still loading the button stays «Start» and simply waits, so it
  never offers to unload a model that is not in memory yet (the same engine phase decides the
  «running» badge and the delete guard in the Models tab: a model that failed to load is no longer
  marked running). The separate «Stop server» and «Restart with parameters» buttons are gone (and
  with them the unused `/api/restart` endpoint); the status pill now reads «the server runs with
  other parameters».
- **More context sizes, shown with their memory cost.** The context list adds 8K, 200K and 384K
  and is sorted smallest → largest, still trimmed to each model's real limit (panel and the
  terminal wizard). The hint under the picker no longer just recommends a size: it now says how
  much memory the selected size costs — «128K context ≈ +0.7 GB for the KV cache (VRAM/RAM)» —
  and the number follows the chosen KV format (fp16 at 128K costs ≈ +2.5 GB).
- **Per-model parameter memory in the launch card.** When the selected model changes, the card
  reloads context, KV and vision from that model's own `basalt_config.json` entry (the values it
  was last launched with), instead of keeping the previous model's pick or the generic default.
  Chose 256K for Qwen4 once — next time Qwen4 is selected it opens with 256K.
- **Client configs are written safely.** Config files are now written atomically
  (temp file + rename in the same directory), so OpenCode's file watcher can no longer
  read a half-written config. And a client config is no longer rewritten when its
  content has not changed: every rewrite is a reload in OpenCode, and during a reload
  a live session's model limits can fall back to defaults (context 8192 → compaction
  budget ≈ 1k tokens → auto-compaction breaks).
- **Windows layout: one `%LOCALAPPDATA%\Basalt` folder.** The panel program goes to
  `manager`, the engine to `engine`, models to `models` and state (settings, logs,
  caches, engine version archives) to `state`. There is no automatic migration from the
  old layout (`%LOCALAPPDATA%\Basalt Manager` + `%LOCALAPPDATA%\basalt-manager` + the
  engine in the `Basalt` root): those folders are left untouched. Models already in
  `%LOCALAPPDATA%\Basalt\models` stay visible; reinstall the engine with the first-run
  wizard (or move the old engine files by hand into `%LOCALAPPDATA%\Basalt\engine`).
  Linux paths are unchanged.
- **Uninstaller asks three questions:** delete the settings, the models folder and the
  engine folder. Logs (`*.log` in the state folder) are always deleted without asking.
  The root `%LOCALAPPDATA%\Basalt` folder is removed only when all three answers are
  «Yes» (missing folders don't block it). Client configs are never touched.
- The Models catalog shows download progress right in the row (button → «Downloading…
  NN %», highlighted row) and the launch list offers only fully valid models.
- Removed the redundant «Advanced» («Дополнительно») block from Settings.
- The 1.1 audit wave (P1–P3): security hardening (path sanitisation in download and
  delete, Host/Origin validation on the panel API), reliability (nvidia-smi under a
  timeout; disk rates via dynamic PDH counters), fixes across the seven UI locales
  (port-range validation, «key copied» toast by result, poll and double-click guards,
  translations); terminal — vision preset save/load (bool/str), `models list` fit
  tiers (fits/tight/too-big), `connect --check` with a tool-call request.

### Fixed

- **The first «Start» now works.** After an engine install/update the dependency step could
  still be pending, so the first start died with «cuBLAS 13 did not load» and only the second
  attempt worked (by then the panel had re-synced the environment in the background).
  `start_server` now checks the environment for real (cuBLAS present) and syncs it
  synchronously before spawning the engine.
- **The server now starts the model selected in the launch card.** `basalt serve` preloads the
  FIRST entry of `basalt_config.json` (serve/server.py: `router.preload(first)`), while the
  manager kept the config order untouched — choosing Qwen4 started Qwen3.8. The saved entry is
  now moved to the front, and with a running server the card hot-swaps the model via the
  engine's documented `POST /v1/load` (no restart) — `/api/switch`.
- **New «Unload» button (all seven locales).** `POST /v1/unload` takes the model out of
  VRAM/RAM and leaves the server alive — instead of «Stop»/«Restart», which killed the whole
  process. «Stop server» moved to a secondary control; `stop_server` now asks the engine to
  unload the model before terminating it.
- **OpenCode auto-compaction failing with «Compaction summary reached the output token
  limit»** — two root causes. (1) The manager wrote `limit.output: 32768` regardless
  of `limit.context`: a model with an 8K context was asked for up to 32K output
  tokens. `limit.output` is now a quarter of the context, clamped to 1024–32768 and
  never above the context. (2) Client configs were rewritten on every manager event
  and OpenCode reloaded on every rewrite: during a reload, a live session's model
  limits could fall back to the 8192 class (budget ≈ ctx/8 → a thinking model burns
  it → `finish_reason=length`). Fixed by the atomic writes and the unchanged-content
  skip (see Changed). Some reloads were triggered by unrelated file activity — an
  OpenCode bug, documented for an upstream report.
- **Engine reinstall no longer skips the dependency step.** The environment sync (uv, packages,
  cuBLAS/NVRTC) ran only when the tree's lock file (`uv.lock`) changed — a reinstall onto an
  unchanged lock left `.venv` without `nvidia-cublas`, and `basalt serve` died with
  «cuBLAS 13 did not load». The manager now verifies the environment by its actual content
  (`.venv` + the cuBLAS library) and re-syncs whenever it is missing.
- **`basalt doctor` / `basalt update` no longer say «engine not installed» while the engine
  tree is on disk.** The sidecar tag (`installed-version.json`) could be lost when the 1.2
  layout moved; the version is now taken from the installed tree's `docs/changelog` and the
  tag is re-created automatically on next terminal start.
- **`basalt launch --access lan` now turns the API key on** even without an explicit `--key`
  flag — previously it could expose LAN without a key, although the help says a key is required.
- **Wizard: ←/→ can return to the «as the model» context/KV default** (off-by-one in the clamp
  hid the default choice).
- **Honest exit codes:** `basalt update` prints the GitHub error and exits 1 instead of
  claiming «up to date» when the check failed; `basalt models update` exits 1 when some
  repositories were unreachable or the check timed out. `models --installed/--catalog` no
  longer swallow the next word; `connect` now rejects unknown flags.
- **Monitor help says six views (keys 1–6)** — «engine» has been part of «overview» all along.
- **No double workers:** engine update, rollback and version-switch now claim the busy flag
  inside the same lock as their precondition check, download start likewise — a double-click
  can no longer run two engine-swap workers or two writers of one model file.
- **No hangs:** `nvidia-smi` in the fork gate runs with a hard timeout (a stuck driver used to
  freeze the state worker forever), and the environment installer's child output (uv) is drained
  in reader threads (uv logs bigger than the 64 KB pipe buffer used to stall until timeout).
- **Storage cleanup deletes only the current fork's archives** (as documented; the counted
  number now matches). GitHub asset names and version tags are sanitized before path joins;
  marker hashes are computed streaming instead of loading hundreds of MB into RAM.
- **Panel HTTP hardening (all seven languages):** a failed request no longer dies silently —
  every action gets an «no connection to the manager» message; server-provided strings are
  HTML-escaped in the catalog, client list and key dialog; switching public access off is no
  longer blocked by an empty port field (the port is validated only when enabling LAN).
  `basalt_config.json` tolerates a UTF-8 BOM left by Windows editors.
- **Uninstall hygiene:** only shortcuts named «Basalt Manager» are removed (foreign «Basalt…»
  links stay); scheduled-cleanup `.bat` files delete themselves from %TEMP%; the manager
  updater no longer mistakes the Terminal build for the panel installer.

## [1.1] — 2026-12-22

### Highlights

- **New `basalt` terminal.** A command-line companion to the panel: launch, monitor,
  models, downloads and client connections — all without a window. It runs on the same
  core as the panel (the same folders, settings, catalog and engine fork), so the panel
  and the terminal can be used side by side.
- **Separate installs for the panel and the terminal.** The desktop panel comes as a
  system installer — Windows `Setup.exe`, Linux AppImage or portable tar.gz. The
  one-line installers (`install.sh` / `install.ps1`) install only the `basalt`
  terminal: they download it, verify SHA-256 and put it user-local (no admin rights),
  asking whether to add it to your `PATH`. Panel and terminal share the same folders,
  settings and engine build — install one, both, or use them side by side.

### Added

- The `basalt` terminal with the commands: `launch` (interactive wizard), `status`,
  `monitor`, `serve`, `models`, `download`, `downloads`, `connect`, `doctor`, `logs`,
  `update`.
- `basalt monitor` — a TUI with six live views: overview, serving, requests, hardware,
  logs and connect (keys `1`–`6` and `←`/`→` to switch, `l` — language, `?` — help);
  `--once` prints a single text snapshot and `--output json` a JSON snapshot for scripts.
- Launch wizard: a bare `basalt` (or `basalt launch`) on a machine where the server is
  already running jumps straight to the monitor instead of re-asking everything.
- `basalt connect [APP]` writes ready-made configs for 10 client applications
  (OpenCode, Zed, Cline, Continue, Aider, Goose, OpenClaw and others).

### Changed

- Resource modes are now a single segmented control: «Maximum performance» or
  «Leave room for others».
- The idle generation indicator shows «—» — the same glyph and style across all themes.
- The monitor overview shows a RAM-experts bar (the share of total RAM used by experts).
- The terminal asks before adding itself to `PATH` during installation.
- The Home tab remembers the last launched model and selects it by default after a restart; if that model is removed, the selection falls back to another installed model (or «no models» when none are left).
- The window title bar follows the Windows light/dark theme instead of always being dark.

### Fixed

- **The engine no longer fails to start after a reinstall** when two models shared the
  same alias. `models::installed` now reports the actual alias from `basalt_config.json`
  (not the family name), `launch_config` refuses to let a model take another entry's
  alias, and aliases left over from older versions are repaired automatically on panel
  start and before server start — model order and settings are preserved.
- The «parameters not applied — restart» badge no longer appears when nothing changed:
  it now compares the card against the running model, not the first config entry.
- The log tail is line-based; the previous byte-based tail could cut a line in half and
  show nothing.

## [1.0] — initial release

- Control panel for the Basalt local LLM engine: NVIDIA GPU detection and engine-fork
  selection (Ampere / Ada / Blackwell) by `compute capability`, model downloads from
  Hugging Face with resume, server start/stop, live hardware and engine monitoring,
  OpenAI- and Anthropic-compatible API, client configs for 10 applications, native
  window (GTK + WebKit / WebView2) or browser, tray and autostart, seven interface
  languages. A single Rust binary with no system dependencies.

[1.2]: https://github.com/MoonHunterVIP/basalt-manager/releases/tag/v1.2
[1.1]: https://github.com/MoonHunterVIP/basalt-manager/releases/tag/v1.1
[1.0]: https://github.com/MoonHunterVIP/basalt-manager/releases/tag/v1.0