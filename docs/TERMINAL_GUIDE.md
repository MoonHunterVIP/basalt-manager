# The `basalt` terminal

How to use the installed `basalt` terminal command. It gives the same server
capabilities as the panel without a window — launching, monitoring, models and client
connections — through the same core as the panel (same folders, settings, catalog and
engine fork). Panel and terminal can be used side by side; the terminal is a single
dependency-free binary.

For installing the desktop panel and the terminal see [INSTALL.md](INSTALL.md); this
page is about **using** the terminal once it is installed.

## Quick start

In an interactive terminal, a bare `basalt` (or `basalt launch`) opens the launch
wizard: **engine → model → parameters → save → launch**. The parameters step offers
context sizes 8K…1M (trimmed to the model's limit) and shows what a size costs —
for example «128K context ≈ +0.7 GB for the KV cache». On a machine where the server
is already running, it skips straight to the monitor instead of re-asking everything.

```sh
basalt                          # launch wizard
basalt launch --plan            # what would happen; nothing changes
basalt status                   # what is running now
basalt monitor                  # live monitor
```

`basalt <command> --help` lists every flag of a command. An unknown flag or model gets
a plain message with the closest match.

## Install

The one-line command installs the terminal and asks whether to add it to your `PATH` —
if you say no, run it by its full path (`~/.local/bin/basalt` on Linux,
`%LOCALAPPDATA%\Basalt\manager\bin\basalt.exe` on Windows). The desktop panel is
installed separately (with the system installer). Full details — in
[INSTALL.md](INSTALL.md#terminal-basalt).

**Linux (x86_64)**

```bash
curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
```

**Windows (PowerShell)** — open a new terminal afterwards

```powershell
irm -TimeoutSec 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.ps1 | iex
```

You can also build it from source — see the [developer guide](DEVELOPER_GUIDE.md).

## Commands

```
basalt                              # launch wizard (engine → model → parameters)
basalt launch [--plan] [--model NAME] [--family F] [--context 128k] [--kv nvfp4]
              [--vision on|off] [--vram full|reserve] [--access local|lan]
              [--port N] [--new-key] [--no-tui] [--yes] [--restart] [--open]
              [--preset NAME] [--save-preset NAME]
              [--status | --stop | --show-key | --list-presets]
basalt status [--url URL] [--output human|json]
basalt monitor [--url URL] [--view V] [--once] [--output human|json]
basalt serve [--file MODEL] [--context SIZE] [--kv FORMAT] [--plan]
basalt models list [--installed|--catalog] [--search S]
basalt models inspect NAME  ·  basalt models remove NAME [--yes]
basalt download NAME
basalt downloads list | pause | resume | cancel [--all]
basalt connect [APP] [--write] [--check] [--yes] [--show-key]
basalt doctor [--output human|json]
basalt logs [--follow] [--lines N]
basalt update [--check]
```

## Examples

```sh
basalt                                                     # launch wizard
basalt launch --plan --family qwen4 --model stq          # what would happen
basalt launch --model my-model.basalt --no-tui --yes    # download and serve
basalt status --output json                              # state for scripts
basalt monitor                                           # TUI monitor
basalt connect opencode --write                          # OpenCode config
```

## Monitor

`basalt monitor` is a text UI with six views — press `1`–`6` or use `←`/`→` to switch:

| Key | View |
| --- | --- |
| 1 | **Overview** — model state, generation and prompt-read speed, VRAM, GPU load, CPU, memory and disk |
| 2 | **Serving** — what is being served now |
| 3 | **Requests** — recent server requests |
| 4 | **Hardware** — this PC and the engine |
| 5 | **Logs** — server log tail |
| 6 | **Connect** — the address, the key and the setup for each client app |

`l` switches the interface language (en/ru), `?` shows help. `--once` prints a single
text snapshot and exits; `--output json` prints a JSON snapshot for scripts.

## Connect your apps

`basalt connect [APP]` writes ready-made configs for 10 client applications (OpenCode,
Zed, Cline, Continue, Aider, Goose, OpenClaw and others):

```sh
basalt connect opencode           # print the config, with address and key filled in
basalt connect opencode --write   # write it (asks first; anything replaced is backed up)
basalt connect opencode --check   # verify by sending a test prompt the way that app does
```

## Notes

* Output language — the `ui_lang` setting or `--lang` (terminal v1: ru/en; core messages
  are in Russian).
* Downloads: `basalt download` fetches in the foreground with progress and resumes from
  the same byte; the panel's download queue and the terminal's are separate (rows live
  in the initiating process's memory).
* Exit codes: 0 — ok, 1 — error, 2 — usage error.

Back to the [README](../README.md#terminal).