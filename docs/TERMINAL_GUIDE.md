# The `basalt` terminal — full guide

<p align="center"><sub><b>English</b> · <a href="РУКОВОДСТВО-ТЕРМИНАЛА.md">Русский</a></sub></p>

The `basalt` terminal gives the same server capabilities as the panel, without a window:
launch, monitoring, models, downloads and client connections. It works through the same
core as the panel — the same folders, settings, model catalog and engine fork — so panel
and terminal can be used side by side. The terminal is a single dependency-free binary.

* Installing it: [INSTALL.md](INSTALL.md#terminal-basalt) (one-line command, asks about `PATH`).
* This page is about **using** it. `basalt <command> --help` repeats everything below for
  one command at a time.

## Quick start

```sh
basalt                              # launch wizard: engine → model → parameters → launch
basalt launch --plan                # what would happen; nothing changes
basalt status                       # what is running now
basalt monitor                      # live monitor in this window
basalt connect opencode --write     # teach OpenCode to use this server
```

The wizard asks one step at a time: which engine folder, which model, then parameters —
context size (8K…1M, trimmed to what the model supports, with the memory cost spelled out:
«128K context ≈ +0.7 GB for the KV cache»), KV format, vision, headroom mode. If a server
is already running, `basalt` without flags jumps to the monitor instead of asking again.

## Global rules

| Rule | Detail |
| --- | --- |
| Help | `basalt --help`, or `basalt <command> --help` for one command |
| Language | `--lang ru\|en`; or the `ui_lang` setting; terminal help exists in Russian and English |
| Version | `basalt --version` |
| Machine output | most commands accept `--output json` — stable fields for scripts |
| Unknown flag or model | a plain message with the closest match, nothing runs |
| Exit codes | `0` — ok, `1` — error, `2` — usage error |

## Commands at a glance

| Command | What it does |
| --- | --- |
| `basalt` / `basalt launch` | set up and start the server (wizard by default) |
| `basalt status` | server state: model, address, key, metrics |
| `basalt monitor` | live monitor: hardware and engine metrics |
| `basalt serve` | run the server in this window (foreground; Ctrl+C stops it) |
| `basalt models` | installed models and the Hugging Face catalog |
| `basalt download` | download one catalog pack with progress |
| `basalt downloads` | this terminal's download queue: list, pause, resume, cancel |
| `basalt connect` | wire up client apps: configs, keys, checks |
| `basalt doctor` | read-only check of the PC, engine fork, disk, models |
| `basalt logs` | server log: tail or follow |
| `basalt update` | check for engine and manager updates |

## `basalt launch` — the main command

`basalt launch` with no flags is the wizard. With flags it does everything the panel's
launch card does: pick the model, set parameters, save them, start the server and (unless
`--no-tui`) show the progress screen.

```
basalt launch [--plan] [--model NAME | --family F] [--model-path PATH]
              [--context SIZE] [--kv FORMAT] [--vision on|off] [--vram full|reserve]
              [--access local|lan] [--port N] [--new-key | --no-api-key | --api-key KEY]
              [--preset NAME] [--save-preset NAME] [--no-tui] [--yes] [--restart] [--open]
              [--status | --stop | --show-key | --list-presets | --delete-preset NAME]
```

| Flag | Meaning |
| --- | --- |
| `--plan` | print what would happen and exit; changes nothing |
| `--model NAME` | `.basalt` file — catalog name, an installed file, or any unique part of the name |
| `--family F` | catalog family (`qwen4`, `qwen38-fn`, …); usually clarify with `--model` |
| `--model-path PATH` | a file that already lies in the models folder |
| `--context SIZE` | `32k…1m` shorthand or a token count (default: the model's own) |
| `--kv FORMAT` | `fp16, f32, int8, fp8, nvfp4, k8v4, k8v5` (default `nvfp4`) |
| `--vision on\|off` | image understanding (default: as the model supports it) |
| `--vram full\|reserve` | headroom: maximum performance, or leave room for other programs (default `full`) |
| `--access local\|lan` | this PC only, or the home network (LAN requires an API key) |
| `--port N` | server port (default from settings, 8080) |
| `--new-key` / `--no-api-key` / `--api-key KEY` / `--api-key-env NAME` | key: generate / disable / set / take from an environment variable |
| `--preset NAME` | launch a saved preset (command-line flags win over preset values) |
| `--save-preset NAME` | store the chosen parameters under a name |
| `--list-presets` / `--delete-preset NAME` | manage presets |
| `--no-tui` | no screens: download, launch, print the address, return |
| `--yes` | no questions (never restarts a running model on its own) |
| `--restart` | stop the running model and start these settings |
| `--open` | open the Basalt engine web interface |
| `--status`, `--stop`, `--show-key` | short forms of `status`, stop, key |

Examples:

```sh
basalt launch --family qwen4 --model stq-2.75 --context 128k --no-tui --yes
basalt launch --model my-model.basalt --kv k8v5 --vram reserve --access lan --new-key
basalt launch --save-preset 256k-fast --context 262144 --kv k8v5
basalt launch --preset 256k-fast            # start with stored parameters
basalt launch --list-presets                # what is stored
basalt launch --stop                        # stop the server
```

## `basalt serve` — server in this window

Runs the engine in the foreground; Ctrl+C stops it. Handy when you want the log inline.

```
basalt serve [--file MODEL] [--context SIZE] [--kv FORMAT] [--vision on|off]
             [--vram full|reserve] [--port N] [--data-dir DIR] [--plan] [--output human|json]
```

| Flag | Meaning |
| --- | --- |
| `--file MODEL` (or `--model`) | `.basalt` file from the models folder |
| `--context SIZE` | `32k…1m` or a token count (default: the model's own) |
| `--kv FORMAT` | `fp16, f32, int8, fp8, nvfp4, k8v4, k8v5` (default `nvfp4`) |
| `--vision on\|off` | image understanding |
| `--vram full\|reserve` | headroom mode |
| `--port N` | server port (default from settings, 8080) |
| `--data-dir DIR` | take engine, models and settings from another folder |
| `--plan` | show the start plan, change nothing |

## `basalt status`

| Flag | Meaning |
| --- | --- |
| `--url URL` | another server (default: this PC's address from settings) |
| `--output json` | stable JSON for scripts |

Prints: is the server alive, which model is loaded, the address and port, whether a key
is set (masked), engine version and fork, generation and read speed.

## `basalt monitor`

A text UI that refreshes every second. Six views — press `1`–`6` or `←`/`→`:

| Key | View |
| --- | --- |
| 1 | **Overview** — model state, generation and prompt-read speed, VRAM, GPU load, CPU, memory, disk |
| 2 | **Serving** — what is being served right now |
| 3 | **Requests** — generation and prompt-read speed, best rates, history graphs |
| 4 | **Hardware** — this PC and the engine |
| 5 | **Logs** — server log tail |
| 6 | **Connect** — address, key and the setup for each client app |

Other keys: `l` switches the language (ru/en), `?` shows help, `q` or `Esc` exits (the
server keeps running).

The look follows the Strata terminal style: a header line (BASALT · view · address ·
model · state), a tab strip and a `─` rule below it; metrics come as bordered
`╭─ Title ─╮` cards laid out in rows (value, caption, graph), `█░` bars and single-line
`▁▂▃▄▅▆▇█` sparklines; the palette is Basalt orange. Missing data shows as `—` — the
monitor never invents numbers and never starts or stops the server.

| Flag | Meaning |
| --- | --- |
| `--view V` | start in a view: `overview, serving, requests, hardware, logs, connect` |
| `--once` | one text snapshot and exit (for scripts) |
| `--url URL` | watch another server |
| `--output json` | JSON snapshot instead of the TUI |

## `basalt models`

```
basalt models list [--installed|--catalog] [--search S] [--output human|json]
basalt models update [--add] [--output human|json]
basalt models inspect NAME [--output human|json]
basalt models remove NAME [--yes]
```

| Subcommand | Meaning |
| --- | --- |
| `list` | models; default is installed. `--installed` — only `.basalt` files in the folder; `--catalog` — the Hugging Face catalog with sizes, memory needs and fit for your PC; `--search S` — filter by name or description |
| `inspect NAME` | one model: size, quantization, context limit, vision, integrity |
| `remove NAME [--yes]` | delete an installed model (a loaded model is not deleted) |
| `update [--add]` | check the catalog and community repositories for new packs; `--add` adds the found packs to the catalog |

## `basalt download` and `basalt downloads`

```
basalt download NAME [--output human|json]
basalt downloads list [--output json]
basalt downloads pause NAME
basalt downloads resume NAME
basalt downloads cancel [NAME] [--all]
```

* `download NAME` — fetch a catalog pack (name or unique part), wait with progress.
  A dropped connection resumes from the same byte.
* `pause` keeps what is downloaded on disk; `resume` continues it.
* `cancel` removes the unfinished file; `--all` cancels every download of this terminal.
* The panel's queue and the terminal's queue are separate (rows live in the process that
  started them).

## `basalt connect` — client applications

```
basalt connect [APP] [--write] [--check] [--yes] [--show-key]
               [--target local|remote] [--url URL] [--output human|json]
```

| Form | Meaning |
| --- | --- |
| `basalt connect` (no APP) | table of all apps: where each config lives and whether a Basalt block is already written |
| `basalt connect APP` | print that app's config with address and key filled in |
| `--write` | write the config (asks first; everything replaced is backed up; `--yes` skips the question) |
| `--check` | verify the server by sending one test prompt the way that app does |
| `--show-key` | print the API key (otherwise it is masked) |
| `--target remote` | build a ready folder (`~/Downloads/basalt-clients`) to set up **another** PC |
| `--url URL` | point the config at another server |

Supported apps: OpenCode, Zed, Cline (VS Code), Continue, Goose, Crush, DSH, OpenClaw,
OpenClaude, Aider — `basalt connect` prints all of them with their paths.

```sh
basalt connect                     # see the whole list
basalt connect opencode --write    # write OpenCode's config
basalt connect zed --check         # does Zed reach this server?
basalt connect --target remote     # configs folder for another PC
```

## `basalt doctor`

Read-only health check: OS, CPU, RAM, GPU and the engine fork that fits it, disk space,
installed models, server and panel state. Nothing changes.

```sh
basalt doctor
basalt doctor --output json
```

## `basalt logs`

| Flag | Meaning |
| --- | --- |
| no flags | last 40 lines of the server log |
| `--lines N` | how many lines |
| `--follow` | keep printing new lines (Ctrl+C exits) |

## `basalt update`

Checks GitHub releases for the engine (the fork for your card) and the manager.

```sh
basalt update            # check now (cached for 6 hours)
basalt update --check    # force a check
```

Applying an update (and rolling it back) is done in the panel: «Settings → Updates».

## Scripting

Everything a script needs is stable JSON:

```sh
basalt status --output json     # model, address, key presence, speeds
basalt monitor --once --output json
basalt models list --catalog --output json
basalt launch --no-tui --yes --model my.basalt   # exit code tells success from failure
```

Exit codes: `0` ok, `1` error, `2` usage error.

## Troubleshooting

* **«the server runs with different settings»** — a server is already up; either keep it,
  add `--restart`, or stop it first (`basalt launch --stop`).
* **Model did not load («RAM ran out loading»)** — close memory-hungry programs or use
  `--vram reserve`; the model list shows each pack's VRAM+RAM need (`basalt models list --catalog`).
* **GPU mismatch** — the engine folder was installed for another card; doctor shows which
  fork belongs to your GPU; install the right one from the panel.
* **Wrong port** — `basalt status` shows the live address; `--url` points any command at it.

Back to the [README](../README.md#terminal) · [user guide](USER_GUIDE.md) ·
[install guide](INSTALL.md).
