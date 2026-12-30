#!/usr/bin/env bash
# Пересобрать панель, перезапустить изолированный стенд и проверить интерфейс.
#
#   tools/reload.sh [--view models] [--tab installed] [--theme light] [--out файл.png]
#
# Стенд: HOME=/tmp/opencode/home, состояние /tmp/opencode/state, порт 8137.
# Живой стек пользователя (порт 8080 и панель из AppImage) скрипт не трогает.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT=${PORT:-8137}
PIDFILE=/tmp/opencode/panel.pid
STATE=/tmp/opencode/state
RUN=/tmp/opencode/pstate

ARGS=("$@")
cd "$ROOT/rust"
PATH=$HOME/toolchain/bin:$HOME/.cargo/bin:$PATH cargo build -p basalt-manager-panel 2>&1 | grep -Ev '^\s*(Compiling|Finished)' || true

[ -f "$PIDFILE" ] && kill "$(cat "$PIDFILE")" 2>/dev/null || true
sleep 0.7

mkdir -p "$RUN"
mkdir -p "$STATE"
[ -f "$STATE/settings.json" ] || printf '{\n "net_port": 8080,\n "client_auto": false\n}\n' > "$STATE/settings.json"

cd "$RUN"
# pid пишем в файлик, чтобы останавливать именно свой стенд: pkill по
# имени зацепил бы и живой стек пользователя
LAUNCH='echo $$ > '"$PIDFILE"'; exec "$@"'
HOME=/tmp/opencode/home BASALT_MANAGER_STATE_DIR="$STATE" \
  setsid nohup bash -c "$LAUNCH" _ \
  "$ROOT/rust/target/debug/basalt-manager-panel" --port "$PORT" --no-browser --no-tray \
  > /tmp/opencode/panel.log 2>&1 < /dev/null &
sleep 2

cd "$ROOT"
exec python3 tools/panel-check.py --url "http://127.0.0.1:$PORT/" "${ARGS[@]}"
