# Changelog

All notable changes to Basalt Manager are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project adheres to [Semantic Versioning](https://semver.org/).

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

[1.1]: https://github.com/MoonHunterVIP/basalt-manager/releases/tag/v1.1
[1.0]: https://github.com/MoonHunterVIP/basalt-manager/releases/tag/v1.0