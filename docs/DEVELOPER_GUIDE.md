# Basalt Manager — Developer Guide

Version 2.0. This is the complete guide to the structure and development of the
Basalt Manager panel: architecture, modules, build, tests, release bundles, and rules.
User documentation is in the [user guide](USER_GUIDE.md)
and the [README](../README.md).

---

## 1. What this codebase is

**Basalt Manager** is a single-user panel for managing a local LLM server
(the Basalt engine). The single entry point is `rust/panel/`, the binary is `basalt-manager-panel`.
The panel:

* detects the NVIDIA GPU and picks the engine fork (Ampere / Ada / Blackwell);
* downloads the engine and models (Hugging Face), manages downloads (queue, pause,
  Range resume, BASALTMF integrity);
* starts/stops the server, shows monitoring;
* serves an HTTP API and a web UI (7 languages, dark/light themes);
* lives in the tray and in its own window (GTK+WebKit on Linux, WebView2 on Windows)
  or in the browser;
* updates itself and the engine from GitHub releases.

**The behavioral contract is stable.** Server messages, error formats,
check order, and casing are a contract with the web UI (7 languages) and
client applications: they rely on exact texts and the structure of the
`/api/state` snapshot, so they must not be broken. Pages and catalogs are assets — they
are embedded into the binary (section 5).

**One self-contained binary** (~6.5 MiB Linux, ~5.2 MiB Windows): system
Python is not required; all assets (pages gzip-compressed, catalogs, icons) are
embedded at build time (`build.rs`). State lives in a single directory (XDG on
Linux, `%LOCALAPPDATA%` on Windows).

## 2. Repository layout

```
basalt-manager/
├── rust/
│   ├── panel/                  # single entry point (binary basalt-manager-panel)
│   │   ├── src/                # modules: lib (core) + bin (panel)
│   │   ├── assets/             # pages (7 languages)/catalogs/icons — UI sources
│   │   ├── build.rs            # asset compression into the binary
│   │   └── Cargo.toml
│   └── basalt-cli/             # `basalt` terminal: TUI monitor and commands
│       └── src/                # uses the panel as a lib (same core)
├── tools/
│   ├── build-appimage-rust.sh  # AppImage bundle
│   ├── build-tarball-rust.sh   # tar.gz bundle
│   ├── build-windows.sh        # cross-build of the exe (mingw via distrobox)
│   ├── build-installer-windows.sh  # Inno installer + portable + zip
│   ├── gen-installer-art.rs    # installer art generator
│   └── mingw/                  # dlltool/windres/objdump/gcc wrappers (distrobox)
├── installer/                  # .iss, icon, Windows installer art
├── tests/                      # Rust test suite (run_all.sh + per-test)
├── docs/                       # guides (user and developer) + screenshots
└── README.md / README.ru.md / README.zh.md / README-linux.txt / README-windows.txt
```

Build artifacts (`*.AppImage`, `*.tar.gz`, `dist/`, `rust/target/`) are not in
git — see `.gitignore`.

## 3. Architecture

### 3.1 Startup order (main.rs)

1. **CLI** (`parse_args`): `--port`, `--lang`, `--no-browser`, `--no-tray`,
   `--install`, `--uninstall`, `--launch`, `--autostart`, `--purge`, `--models`,
   `--engine`, `--full`.
2. **Single-instance**: Linux — port check; Windows — mutex + ping
   (`/api/ping`) + `AllowSetForegroundWindow`. A second launch → activates the
   existing instance, exit code 0.
3. **Modes of operation**:
   * **native window** (default, if the stack is available): HTTP server in a
     background thread, window on the main thread; no stack/display/runtime — an honest
     fallback to the browser ("Failed to open a native window — panel in the browser");
   * **browser** (`--no-browser` or fallback): HTTP server, opens the browser.
4. **Signals**: Unix — SIGINT/SIGTERM/SIGHUP via `g_unix_signal_add`/atomic
   flags; Windows — console ctrl. Exit stops ONLY the server
   started by this instance (per `server.pid` from its own state directory).
5. **Exit codes**: native window — 0 (even on a signal); browser/fallback —
   128+signal number (the standard Unix convention).

### 3.2 State (state.rs)

The shared state is `App` (`Arc` + per-section mutexes). Background workers
(downloads, updates, tray) have explicit handles and `AtomicBool` cancellation;
no nested locals. The `/api/state` snapshot (~28 KiB contract for JS) is
assembled here too; requests return a fresh cached copy — it is kept by the
`state-refresh` background thread (rebuild once per second); after any POST the cache
is reset, so the UI sees the result of an action immediately. The
`window {win, native, close}` section is for the UI.

### 3.3 HTTP core (http.rs)

A custom mini-HTTP on top of `std::net` (no frameworks): a dispatcher for all
`/api/*` routes (state, start/stop/switch/unload, launch, download, pause-download,
cancel-download, catalog-add, models-check, versions, update, manager-update,
paths, move-models, clients, client-delete, shortcut, install-manager,
net, key, ping, show-window, window-close, clear-log, fork-skip/check…).
Each request boundary is wrapped in `catch_unwind` — a panic does not kill the panel.

### 3.4 Exit and cleanup

* SIGINT/SIGTERM/SIGHUP → atomic flags → the main loop stops only
  its own server and removes the marker if it is still ours.
* "Exit" from the tray: browser mode — SIGTERM to self; native window (Linux) —
  a "q" command into the main thread's pipe (the window closes, exit code 0); Windows —
  force window close (PostMessage).
* At the boundary of every HTTP request and background worker there is `catch_unwind`;
  at runtime there are no `unwrap()`s on user paths (exceptions — `expect` on
  constants and out-of-memory at startup).

### 3.5 Platform branches

Platform-dependent code is isolated in `cfg` branches and in the `win.rs` module (Win32
FFI: registry, memory, CPU counters, processes, disk, MessageBoxW, UAC, mutex)
and `window.rs` (native window). The shared modules (`config.rs`, `models.rs`, `dl.rs`,
`community.rs`, …) are identical on both OSes — fixes land in both builds.

## 4. Module map (`rust/panel/src/`, ~18.8k lines)

| module | lines | role |
|---|---|---|
| `dl.rs` | 1559 | model downloader: queue, parallel downloads, Range resume, progress, cancel, pause; pack freshness check + community discovery and `catalog_add` |
| `clients.rs` | 1397 | configs for 10 client apps: write (local/remote), merge, delete, snapshot (README CRLF) |
| `config.rs` | 1364 | "Launch" card: engine parameters, `sync_basalt_config`/`launch_config`, delete protection, BASALTMF integrity (`model_integrity`), catalog + added packs (extra-catalog.json), network/port/key |
| `tray.rs` | 1259 | tray icon: SNI + dbusmenu (Linux), Shell_NotifyIconW + ICO (Windows); shared icon rendering (PNG/ICO encoders); "Open panel" — window or browser, "Exit" — pipe/force/SIGTERM |
| `manager.rs` | 1130 | panel self-update: GitHub check, download, apply, mode hints (Linux: appimage/installed/source; Windows — installer) |
| `window.rs` | 1130 | native window: Linux — GTK3+WebKit2GTK via dlopen/dlsym; Windows — WebView2 (webview2-com) in its own Win32 window |
| `install.rs` | 1264 | install/uninstall of a user-local copy (API + CLI); Windows: --uninstall with MessageBoxW dialogs, UAC, registry, .lnk cleanup; full removal (--engine/--full): engine folder + vision cache in %TEMP%, paths from settings.json |
| `update.rs` | 970 | engine update: check, download, unpack, activate, rollback |
| `payload.rs` | 885 | shared update parts: run scripts (run.sh / run.bat CRLF), uv, download with progress, tar/zip unpacking, atomic swap |
| `versions.rs` | 840 | engine version store: list, VER_KEEP=3, cleanup, switching, deletion |
| `fork.rs` | 791 | GPU forks: GPU detection, `binary_cc`, `gpu_fork`, `fork_gate`, cache |
| `http.rs` | 761 | mini HTTP server and dispatcher for all API routes |
| `server.rs` | ~760 | engine lifecycle: start (env-ready gate) / stop with graceful unload, hot model switch (/v1/load) and unload (/v1/unload), pidfile, adoption |
| `main.rs` | 722 | CLI, startup order, signals, cleanup on exit; Windows single-instance; native mode |
| `hw.rs` | 662 | hardware: CPU, memory, disk, nvidia-smi (Linux: statvfs/sysfs; Windows: registry, GlobalMemoryStatusEx, GetSystemTimes, typeperf); gpu_info with 3 s cache |
| `community.rs` | 629 | community packs: EXTRA_REPOS, families, texts for added packs (7 languages), memory column (VRAM+RAM) |
| `paths.rs` | 581 | directories: state_dir (priority rules), engine binding, model move |
| `state.rs` | 560 | `/api/state` snapshot (cache + background rebuild) and shared App state; window section |
| `proc.rs` | 464 | processes: cmdline (/proc / powershell CIM), pidfile, HTTP helpers |
| `win.rs` | 418 | Win32 FFI (Windows target only): registry, memory, CPU counters, processes, disk, MessageBoxW, UAC, mutex, AllowSetForegroundWindow |
| `shortcut.rs` | 304 | app menu shortcut: .desktop+icon (Linux), .lnk via PowerShell (Windows) |
| `models.rs` | 170 | installed models: `running` (owned by the engine), integrity, vision |
| `assets.rs` | 147 | embedded assets: pages (gzip), catalogs, logos, mark.svg |
| `sha.rs` | 110 | SHA-256 (own code, no crate) |
| `settings.rs` | 102 | settings.json: read/point write, language |
| `fmt.rs` | 93 | number and unit formatting (KiB/MiB, percentages) |

### 4.1 The `basalt` terminal (`rust/basalt-cli`)

The crate uses the panel as a library (`basalt_manager_panel`): the same folders,
settings, catalog, per-card fork, `config::launch_config`, and
`server::start_server` — the panel and terminal state is shared and mutually visible.

* Commands: `launch` (plan/presets/download/launch/stop/status/show-key),
  `status`, `monitor` (TUI on crossterm: 7 views, the `l` key — language ru↔en),
  `serve` (foreground), `models`, `download`, `downloads`, `connect`,
  `doctor`, `logs`, `update`. Output in ru/en (`ui_lang` or `--lang`); exit
  codes 0/1/2.
* Launch wizard (`wizard.rs`): bare `basalt` or `basalt launch` without flags
  in an interactive terminal (`stdout().is_terminal()`) opens a step-by-step
  Strata-style flow — engine (auto-detection and installation via the same
  `update::check_route`+`start_update` the panel uses) → model choice from the
  catalog (hardware verdict by the hard numbers of VRAM+RAM, download via the dl
  worker with progress) → parameters (context/kv/vision/headroom/access) → preset
  save → launch (`config::launch_config` + `server::start_server`) →
  dashboard. In a pipe/redirect — the old help/error.
* Monitor `q` dialog (`monitor_tui.rs`, `ask_quit=true` — launched from the monitor):
  "just close" / "close and unload the model" (`server::stop_server`) /
  "stay". A regular `basalt monitor` on q only detaches.
* Monitor layout: the footer (separator + tabs + hints) stays in a fixed
  place — the body is padded or truncated to the terminal height minus
  the 4-line footer (the same idea as Strata's `render.py`: reserve for the footer and
  pad the content up to it), so the tabs do not jump when switching
  views. The snapshot (`--once`, pipe) is not padded: `plain_lines` calls render with
  height 0.
* Launch headroom — the same formulas as on the panel pages
  (`plan::headroom`: VRAM/RAM reserve and threads per mode `full|reserve`);
  `same_params` compares the config with the parameters of the running server.

## 5. Assets (UI and catalogs)

The UI is one set of files plus JSON model catalogs in 7 languages. Everything lives
in `rust/panel/assets/` and is embedded at build time: `build.rs` packs the assets into
`web.bundle` + `web.index.json` (gzip, byte-deterministic), injects the client logos
from `logos.json` into `js/logos.js` and checks that the page is complete (`check_html`).
The seven per-language copies (`assets/pages/page-*.html`) are gone — the client
switches the language.

* `rust/panel/assets/web/app.html` — the markup (no demo values: every number and
  name comes from the `/api/state` snapshot);
* `rust/panel/assets/web/app.css` — styles and themes (`localStorage: basalt-theme`);
* `rust/panel/assets/web/js/*.js` — `core.js` (i18n, snapshot, 1 Hz polling, unit
  formatters), `launch.js`, `map.js`, `models.js`, `logs.js`, `api.js`,
  `settings.js`, `wizard.js`, `logos.js`, `app.js`;
* `rust/panel/assets/web/i18n/<lang>.json` — translation dictionaries; there is no
  `ru` dictionary on purpose: the dictionary key is the Russian phrase itself;
* `rust/panel/assets/catalog-{lang}.json` — model catalogs (descriptions,
  requirements; the "VRAM+RAM" column — pack expert size, for dense models —
  total memory need). Regenerated by `tools/gen-catalog.py`: the expert
  sizes are taken from the pack authors' READMEs; descriptions do not duplicate
  the sizes from the columns;
* `logos.json`, `mark.svg`, `ui-langs.json`, `alias-by-file.json` — client app
  logos and reference data.

The language is chosen by the client: `?lang=…` → `B.setLang` → `B.loadLang`, and the
server writes `ui_lang` into the settings so the next launch opens in the same
language. The server knows that language too (the query or `ui_lang`), so the page it
serves already declares it: `assets::page` rewrites two bytes at the offset recorded by
`build.rs` (`langAt` in `web.index.json`) and rebuilds the gzip. The page is still a
single copy — the seven copies of 1.x are not back.
UI edits are made directly in `assets/web/` — afterwards it is enough to
rebuild the binary. Checks before building: `tools/js-check.py` (syntax of every
module), `tools/i18n-scan.py` (every Russian phrase in JS, `app.html` and `msg.rs`
has a translation and keeps its `{gpu}`/`{0}` arguments; `--raw` looks for phrases
outside `t()`), `tools/panel-check.py` (the snapshot section the UI reads).

## 6. Dependencies (crates and why)

| crate | why |
|---|---|
| `serde_json` (preserve_order) | JSON contract for 20 KB of JS; preserve_order — key order like Python dicts, the `/api/state` snapshot is compared byte-for-byte |
| `ureq` (rustls) | HTTPS client for Hugging Face and the GitHub API; no system OpenSSL |
| `flate2` + `tar` + `zip` | unpacking of engine and uv releases (tar.gz/zip) |
| `zbus` + `tokio` (rt, time) | tray: pure-Rust D-Bus (SNI + dbusmenu) without libdbus/-devel |
| `webview2-com` + `windows` (Windows target only) | native WebView2 window + Win32 FFI |

No HTTP frameworks and no logging: a custom mini-HTTP on top of `std::net`.
`Cargo.lock` is in the repository.

## 7. Build

### 7.1 Linux

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd rust
cargo build --release -j 2             # -j 1…2: we spare the machine's memory
# result: rust/target/release/basalt-manager-panel
```

### 7.2 Windows (cross from Linux)

The entire toolchain is userspace, no root and no Windows:

* the rustup target `x86_64-pc-windows-gnu` (host rustc);
* the mingw compiler/linker — in the distrobox fedora container "winebox"
  (`dnf mingw64-gcc`), the `tools/mingw/*` wrappers on PATH;
* the target is added once: `rustup target add x86_64-pc-windows-gnu`.

```bash
tools/build-windows.sh                 # release build
# result: rust/target/x86_64-pc-windows-gnu/release/basalt-manager-panel.exe
#         + WebView2Loader.dll next to it (on the gnu target the link is dynamic)
```

`WebView2Loader.dll` is placed next to the exe by the build scripts and the
installer (a Microsoft requirement: the dll must sit next to the program).

### 7.3 Unit tests

```bash
cargo test --release -j 2              # 65 unit tests
```

## 8. Tests

The common suite is `tests/run_all.sh` (runs everything listed below + the unit
tests). Ports: 8091+ (the live stack is not touched). All black-box tests write
`auto_update_check=False` + `manager_update_check=False` (otherwise the panel
goes to the real GitHub at startup) and run in a sandbox `HOME` +
`BASALT_MANAGER_STATE_DIR`.

| test | port | what it checks |
|---|---|---|
| `tests/rusttest.py` | 8095 | HTTP contract of the Rust panel: pages (7 languages), headers, `/api/state` snapshot, all POST routes |
| `tests/rustclitest.py` | 8092 | configs for 10 clients: write/merge/delete |
| `tests/rustpathtest.py` | 8093 | paths and model move |
| `tests/rustmupdtest.py` | 8094 | panel self-update |
| `tests/rustdltest.py` | 8099 | downloader: queue, resume, cancel |
| `tests/rustflowtest.py` | 8096 | engine update: download/unpack/rollback/switching |
| `tests/rustvertest.py` | 8097 | version store: VER_KEEP, cleanup, deletion |
| `tests/rustinstalltest.py` | 8101 | copy install/uninstall, CLI modes |
| `tests/rustshorttest.py` | 8100 | shortcut: .desktop, icon, removal |
| `tests/rusttraytest.py` | 8102 | live tray: SNI properties, menu, "Exit" → 143 |
| `tests/rustwindtest.py` | 8104 | MANUAL (opens a real window, not part of the suite): native mode, fallback without a display, --no-browser |

**External-service stubs** — via environment hooks: `BASALT_HF_BASE`,
`BASALT_GH_BASE`, `BASALT_RAW_BASE`, `BASALT_GPU_*`. The tests run the binary
and the HTTP API (black-box tests), without real requests to GitHub/Hugging Face.

## 9. Build bundles

| script | result |
|---|---|
| `tools/build-appimage-rust.sh` | AppImage (type 2): the payload is the binary, AppRun executes it, system python3 is NOT required; the runtime is cached in `tools/runtime/` |
| `tools/build-tarball-rust.sh` | portable tar.gz: binary + README.txt |
| `tools/build-windows.sh` | cross-built exe + WebView2Loader.dll |
| `tools/build-installer-windows.sh` | BasaltManager-Setup.exe (Inno under Wine) + BasaltManager-Portable.exe + zip |

Artifacts are placed in the worktree root / `dist/` (not in git). The
version is taken from `MANAGER_VERSION` in `state.rs`.

The Windows panel installer (`installer/BasaltManager-Setup.iss`, Inno Setup 6):
per-user install into `%LOCALAPPDATA%\Programs\Basalt\manager` (no privileges), autostart
(HKCU Run), a Start menu shortcut, `BasaltManager.exe` + `WebView2Loader.dll`.
Everything else on Windows lives in the same `%LOCALAPPDATA%\Programs\Basalt` root: engine
in `engine`, models in `models`, state (settings, logs, caches, engine version
archives) in `state`. Panel only: the desktop installer does not touch the terminal
or PATH — the installations are separate (as with Strata: the desktop app and the
terminal are installed separately). The `basalt` terminal places a one-liner
(`%LOCALAPPDATA%\Programs\Basalt\manager\bin\basalt.exe` on Windows). `install.ps1`
(Windows) has its own PATH logic (`Add-ToUserPath`: value type REG_SZ /
REG_EXPAND_SZ — entries with %USERPROFILE%… are preserved; at the end a
WM_SETTINGCHANGE "Environment" — new terminals see the PATH immediately) and
asks about PATH (Read-Host; `BASALT_NO_PATH=1` — don't touch, `BASALT_PATH=1` —
without asking). On Linux `install.sh` places the terminal in `~/.local/bin`
and, when confirmed, writes a line to `~/.bashrc` or `~/.profile` (under a
marker — reinstalling does not duplicate). The path `BasaltManager.exe --uninstall`
(install.rs → win_uninstall), in case a directory left over from the one-liner
remains, removes it from PATH (`win::env_path` / `set_env_path` /
`broadcast_env_change` / `remove_path_entry`, unit tests); the panel itself
did not touch PATH on removal. Installer art is generated by
`tools/gen-installer-art.rs` (icon, wizard picture, info page).

## 10. Development rules

1. **Don't touch the live stack**: panel 8090, engine 8080; test ports 8091+.
2. **Do not read or write the real state** (`~/.local/share/basalt-manager`, Windows
   `%LOCALAPPDATA%\Programs\Basalt\state`): sandbox `HOME` + `USERPROFILE` (Windows `home()` reads
   `USERPROFILE`) + `BASALT_MANAGER_STATE_DIR`. Tests that override these variables hold
   `paths::TEST_ENV_LOCK` and restore the environment on drop.
3. **`cargo` with `-j 2`**; no `pkill` that could hit live processes.
4. **Commits — thematic, in Russian**, identity:
   `git -c user.name='Никита' -c user.email='272619511+MoonHunterVIP@users.noreply.github.com' commit`.
   Push — only with explicit permission.
5. **Don't break the behavioral contract**: server messages, error formats, and
   check order are a contract with the web UI and client applications.
6. **Update the docs along the way**: the guides live in `docs/`.

## 11. Pitfalls (verified in practice)

* **Format strings with paths** — only via `.display().to_string()` (PathBuf does
  not implement Display).
* **JSON** — `Map<String, Value>`/`serde_json::json!()`; integers via
  `json!(number)`; `.min(&8192)` on `&i64`.
* **zbus**: interface methods return `zbus::fdo::Result`, signals —
  `zbus::Result`; OwnedValue from a string — only via `Value::from`.
* **WebKit2 4.1 LoadEvent**: FINISHED = 3 (the order in 4.1: STARTED=0,
  REDIRECTED=1, COMMITTED=2, FINISHED=3 — verified with the system typelib).
* **A GLib signal source removes itself** (returning 0): a repeated
  `g_source_remove` after the loop is noisy with GLib-CRITICAL — remove sources
  only on the failed-startup path (before gtk_main).
* **DISPLAY is set but empty**: GDK takes the empty name, gtk_init aborts —
  the display check must return false.
* **windows crate 0.62**: GetMessageW/PostMessageW/CreateWindowExW take
  `Option<HWND>`/`Option<HINSTANCE>`; GetModuleHandleW — `Result<HMODULE>`;
  LPARAM → MINMAXINFO via `.0`; COM interfaces are not Send (a wrapper with
  manual `unsafe impl` for statics).
* **webview2-com**: handlers — `Create…CompletedHandler::create(Box::new(closure))`,
  the callback receives converted arguments (HRESULT → `Result<()>`); waiting —
  `wait_with_pump(rx)` (pumps the message queue of the same thread).
* **WebView2Loader.dll**: on the gnu target the link is dynamic (raw-dylib —
  rustc generates the import from the DLL name): the dll must sit next to the exe.
* **PNG signature**: the icon encoder must write the PNG signature (otherwise
  the icon silently falls back to the backup).
* **Background test wrappers**: `cmd & PID=$!` after an `&&` chain gives the PID
  of the subshell, not the program — kill by the real PID, otherwise the "exit code" lies.
* **Icon gradient rounding** — banker's rounding (to even), not
  `.round()`.
* **state_dir**: XDG_DATA_HOME (~/.local/share), NOT XDG_STATE_HOME; Windows —
  always `%LOCALAPPDATA%\Programs\Basalt\state`; default engine `...\Programs\Basalt\engine`, models
  `...\Programs\Basalt\models`.
* **OpenCode limits**: `limit.output` must not exceed `limit.context` (the manager
  writes context/4, clamped to 1024–32768). Hard-coding 32768 with a small context
  makes OpenCode's auto-compaction ask for more tokens than the context allows and
  fail with «Compaction summary reached the output token limit».
* **Test isolation on Windows**: `paths::home()` reads `USERPROFILE` first, so
  sandboxing only `HOME` still lets tests read/write the real user profile.
* **parking_lot pin**: keep `parking_lot 0.12.4` / `parking_lot_core 0.9.11` in
  `Cargo.lock`; newer `parking_lot_core` uses windows-link raw-dylib and needs
  dlltool absent in the rust-mingw GNU toolchain (rust-lang/rust#103939).

## 12. Related documentation

* [User guide](USER_GUIDE.md) — for users.
* [README](../README.md) / [README.ru.md](../README.ru.md) / [README.zh.md](../README.zh.md) — product
  overview (also `README-linux.txt` and `README-windows.txt` — platform cheat sheets).
