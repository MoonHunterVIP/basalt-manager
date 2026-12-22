#!/bin/sh
# Basalt Manager — one-line installer for Linux x86_64: ONLY the `basalt` terminal.
#
#     curl -fsSL --connect-timeout 15 --max-time 120 https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download/install.sh -o install.sh && sh install.sh
#
# The desktop panel is installed SEPARATELY (this one-liner does not touch it):
# download the AppImage or the tar.gz from the release folder, or run the panel's
# own `basalt-manager-panel --install`. This script installs only the terminal.
#
# What it does, in order (and nothing more):
#   1. checks the platform (Linux x86_64) and fetches install-manifest.txt from the release folder;
#   2. downloads the terminal binary named in the manifest and checks its SHA-256;
#   3. puts the terminal in ~/.local/bin/basalt (a foreign `basalt` is moved aside, not deleted)
#      and asks whether to add that directory to PATH.
#
# The engine and the models are NOT part of this: the panel's first-run wizard (or
# `basalt launch`) downloads them itself.
#
# Settings (all optional): BASALT_FEED — release folder URL (default GitHub Releases
# MoonHunterVIP/basalt-manager); BASALT_BIN_DIR — directory for the terminal (default
# ~/.local/bin); BASALT_NO_PATH=1 — do not touch PATH.
set -eu

FEED="${BASALT_FEED:-https://github.com/MoonHunterVIP/basalt-manager/releases/latest/download}"
FEED="${FEED%/}"
BIN_DIR="${BASALT_BIN_DIR:-$HOME/.local/bin}"

say() { printf '%s\n' "$*"; }
die() { printf 'basalt installer: %s\n' "$*" >&2; exit 1; }

# Everything below is one function, called on the last line: a download cut off
# mid-way is a syntax error (nothing ran), not a half-installation.
main() {
  # ---- tools
  # Network rule: drop a server that does not answer after 15 s and one more try; the
  # download stops only if no data arrives for 60 s (a slow but working line is not broken).
  if command -v curl >/dev/null 2>&1; then
    fetch() { curl -fsSL --connect-timeout 15 --speed-limit 1 --speed-time 60 --retry 1 --retry-delay 2 -o "$2" "$1"; }
  elif command -v wget >/dev/null 2>&1; then
    if wget --help 2>&1 | grep -q -- '--connect-timeout'; then      # GNU wget
      fetch() { wget -q --dns-timeout=15 --connect-timeout=15 --read-timeout=60 --tries=2 --waitretry=2 -O "$2" "$1"; }
    else                                                            # BusyBox wget
      fetch() { wget -q -T 60 -O "$2" "$1"; }
    fi
  else
    die "нет ни curl, ни wget — ставить нечем. Поставьте curl (sudo apt install curl) и повторите."
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    sha() { sha256sum "$1" | cut -d' ' -f1; }
  elif command -v shasum >/dev/null 2>&1; then
    sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
  else
    die "нет sha256sum/shasum — сверить загрузку нечем. Поставьте coreutils и повторите."
  fi

  # ---- 1. this computer
  os=$(uname -s); arch=$(uname -m)
  case "$os-$arch" in
    Linux-x86_64|Linux-amd64) platform=linux-x86_64 ;;
    *) die "на этом компьютере ($os $arch) сборки Basalt Manager нет. Поддерживается: Linux x86_64 (Windows: install.ps1)." ;;
  esac
  say "Basalt — установщик терминала"
  say "  Этот компьютер: $os $arch ($platform)"
  say "  Папка релиза: $FEED"

  # ---- 2. manifest and download
  work=$(mktemp -d "${TMPDIR:-/tmp}/basalt-install.XXXXXX") || die "не создан временный каталог"
  trap 'rm -rf "$work"' EXIT INT TERM
  host=$(printf '%s' "$FEED" | sed -n 's#^[A-Za-z][A-Za-z0-9+.-]*://\([^/:]*\).*#\1#p')
  host=${host:-$FEED}
  fetch "$FEED/install-manifest.txt" "$work/manifest.txt" || die "$host не ответил (или компьютер офлайн) — установщик не начался. Проверьте, что https://$host открывается, и повторите ту же строку. Ничего не установлено."
  line=$(awk -v p="$platform" '{ sub(/\r$/, "") } $1 == p { print; exit }' "$work/manifest.txt")   # CRLF manifest is read the same way
  [ -n "$line" ] || die "в этом релизе нет Basalt Manager для $platform."
  # line: platform version panel-archive sha size terminal-binary sha size
  set -- $line
  version=$2; term=$6; tsha=$7; tsize=$8
  say "  Версия $version (терминал $(( ${tsize:-0} / 1048576 )) МБ)"

  say "Загружаю терминал…"
  fetch "$FEED/$term" "$work/basalt" || die "загрузка остановилась: $host не ответил или 60 секунд не приходили данные. Повторите ту же строку."
  got=$(sha "$work/basalt")
  [ "$got" = "$tsha" ] || die "терминал не совпадает с контрольной суммой релиза (получено $got, ожидалось $tsha). Ничего не установлено."
  say "  Контрольная сумма терминала — ок."

  # ---- 3. terminal in place
  mkdir -p "$BIN_DIR"
  link="$BIN_DIR/basalt"
  if [ -e "$link" ] || [ -L "$link" ]; then
    # a foreign `basalt` (another program with the same name) is moved aside, not overwritten
    if "$link" --version 2>/dev/null | grep -qi basalt; then
      : # Basalt terminal from a previous install — simply replace it
    else
      kept="$link.before-basalt"; n=1
      while [ -e "$kept" ] || [ -L "$kept" ]; do n=$((n + 1)); kept="$link.before-basalt-$n"; done
      mv "$link" "$kept" || die "$link — не терминал Basalt и отодвинуть его не вышло. Отодвиньте сами или укажите BASALT_BIN_DIR."
      say "Заметка: $link — другая программа. Сохранена как $kept."
    fi
  fi
  mv "$work/basalt" "$link"
  chmod +x "$link"

  # ---- 4. PATH: ask whether to add the terminal's directory (as on Windows).
  # ~/.local/bin is usually already in the desktop PATH — then nothing is needed.
  # BASALT_NO_PATH=1 — do not touch the profile; no tty (pipe install) —
  # yes by default, with an explicit message.
  case ":$PATH:" in
    *":$BIN_DIR:"*)
      say "Установлено. Терминал: basalt launch"
      say "  (рабочий стол панелью ставится отдельно: AppImage / tar.gz / Setup.exe из папки релиза)" ;;
    *)
      add_path=1
      if [ "${BASALT_NO_PATH:-}" = 1 ]; then
        add_path=0
      elif [ -r /dev/tty ]; then
        printf 'Добавить %s в PATH? Тогда «basalt launch» будет работать из любого терминала [Y/n]: ' "$BIN_DIR" >/dev/tty
        ans=''
        read -r ans </dev/tty 2>/dev/null || ans=''
        ans_lc=$(printf '%s' "$ans" | tr '[:upper:]' '[:lower:]')
        case "$ans_lc" in n*|н*) add_path=0 ;; *) add_path=1 ;; esac
      else
        say '  (установка без вопросов: каталог терминала добавлен в PATH. Не трогать PATH: BASALT_NO_PATH=1)'
      fi
      if [ "$add_path" = 1 ]; then
        # the line under a marker — a repeated install does not duplicate it
        prof="$HOME/.bashrc"
        [ -f "$prof" ] || prof="$HOME/.profile"
        if grep -q 'basalt-manager: terminal basalt' "$prof" 2>/dev/null; then
          say "  PATH: строка уже есть в $prof."
        else
          printf '\n# basalt-manager: terminal basalt in PATH\nexport PATH="%s:$PATH"\n' "$BIN_DIR" >>"$prof" || die "не удалось записать $prof"
          say "  Добавлено в $prof — откройте новый терминал (или выполните: . $prof)."
        fi
      else
        say "  PATH не тронут. Терминал: $BIN_DIR/basalt launch"
      fi
      say "Установлено. Терминал: basalt launch"
      say "  (рабочий стол панелью ставится отдельно: AppImage / tar.gz / Setup.exe из папки релиза)"
      ;;
  esac
}

main "$@"