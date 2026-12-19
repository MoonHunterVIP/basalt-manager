#!/bin/sh
# Basalt Manager (Rust) — сборка AppImage (type 2).
#
# Отличие от Python-сборки (build-appimage.sh): payload — сам бинарь панели,
# AppRun его просто исполняет. Системный python3 НЕ нужен: AppImage
# самостоятелен (плюс для неизменяемых дистрибутивов Bazzite и прочих).
# Состояние живёт в XDG-home (APPIMAGE-ветка state_dir), монтирование RO не
# мешает.
#
# Что нужно для сборки:
#   * собранный бинарь  — cd rust && cargo build --release -j 2;
#   * mksquashfs        — пакет squashfs-tools (Ubuntu: sudo apt install squashfs-tools);
#   * сеть              — один раз скачается runtime (кэш: tools/runtime/,
#                         общий с Python-сборкой).
#
# Использование:
#   tools/build-appimage-rust.sh [--out DIR]
# Результат: Basalt-Manager-<версия>-<arch>.AppImage (по умолчанию в корне проекта).
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(dirname "$HERE")
OUT="$ROOT"

while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,18p' "$0"; exit 0 ;;
    *) echo "Неизвестный аргумент: $1 (см. --help)" >&2; exit 1 ;;
  esac
done

die() { echo "Ошибка: $*" >&2; exit 1; }

# --- зависимости сборки ---------------------------------------------------
command -v mksquashfs >/dev/null 2>&1 || \
  die "нужен mksquashfs (пакет squashfs-tools: apt/dnf/pacman)"

BIN="$ROOT/rust/target/release/basalt-manager-panel"
[ -f "$BIN" ] || die "нет бинарника $BIN — соберите: cd rust && cargo build --release -j 2"

# --- версия и архитектура ---------------------------------------------------
VERSION=$(sed -n 's/pub const MANAGER_VERSION: &str = "\(.*\)";/\1/p' \
          "$ROOT/rust/panel/src/state.rs" | head -1)
[ -n "$VERSION" ] || die "не найдена MANAGER_VERSION в state.rs"

case "$(uname -m)" in
  x86_64)  RT=x86_64 ;;
  aarch64) RT=aarch64 ;;
  *) die "пока собирается только для x86_64 и aarch64 (у вас: $(uname -m))" ;;
esac

# --- runtime type-2 (кэш в tools/runtime/, общий с Python-сборкой) ---------
RT_DIR="$HERE/runtime"
RT_FILE="$RT_DIR/runtime-$RT"
if [ ! -s "$RT_FILE" ]; then
  mkdir -p "$RT_DIR"
  URL="https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-$RT"
  echo "Скачиваю runtime type-2: $URL"
  python3 - "$URL" "$RT_FILE" <<'EOF' || { rm -f "$RT_FILE"; die "не удалось скачать runtime"; }
import sys, urllib.request
url, dst = sys.argv[1], sys.argv[2]
with urllib.request.urlopen(url, timeout=60) as r, open(dst, "wb") as f:
    f.write(r.read())
EOF
fi
# грубая проверка: это ELF и не обрывок (подпись .sig не проверяем — нужен gnupg+ключ)
python3 - "$RT_FILE" <<'EOF' || die "скачанный runtime не похож на ELF"
import sys
with open(sys.argv[1], "rb") as f:
    sys.exit(0 if f.read(4) == b"\x7fELF" else 1)
EOF

# --- AppDir ----------------------------------------------------------------
TMP=$(mktemp -d "${TMPDIR:-/tmp}/basalt-appimage-rust.XXXXXX")
trap 'rm -rf "$TMP"' EXIT INT TERM
APPDIR="$TMP/AppDir"
mkdir -p "$APPDIR"

cp "$BIN" "$APPDIR/basalt-manager-panel"
chmod 755 "$APPDIR/basalt-manager-panel"

# иконка: basalt-mark.svg из проекта (та же, что встроена в бинарь)
[ -f "$ROOT/basalt-mark.svg" ] || die "нет $ROOT/basalt-mark.svg"
cp "$ROOT/basalt-mark.svg" "$APPDIR/basalt-manager.svg"
ln -s basalt-manager.svg "$APPDIR/.DirIcon"

# .desktop: имя файла совпадает с именем AppImage без версии/архитектуры —
# так appimaged (стандартный демон AppImage) заводит запись в меню приложений.
cat > "$APPDIR/Basalt-Manager.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Basalt Manager
Comment=Локальный сервер Basalt и конфиги клиентских приложений
Exec=AppRun
Icon=basalt-manager
Terminal=false
StartupWMClass=basalt-manager
Categories=Development;
EOF

# AppRun: исполняет бинарь напрямую; аргументы пробрасывает как есть.
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
# Basalt Manager — AppRun AppImage: Rust-бинарь, системный Python не нужен.
set -eu
APPDIR=${APPDIR:-$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)}
BIN="$APPDIR/basalt-manager-panel"
if [ ! -f "$BIN" ]; then
  echo "Менеджер не найден: $BIN" >&2
  exit 1
fi
exec "$BIN" "$@"
EOF
chmod 755 "$APPDIR/AppRun"

# --- payload + сборка -------------------------------------------------------
PAYLOAD="$TMP/payload.squashfs"
# compression: zstd — runtime type-2 поддерживает только zlib/zstd (xz не читает)
mksquashfs "$APPDIR" "$PAYLOAD" -noappend -comp zstd -no-progress >/dev/null

NAME="Basalt-Manager-$VERSION-Linux-$RT.AppImage"
mkdir -p "$OUT"
cat "$RT_FILE" "$PAYLOAD" > "$OUT/$NAME"
chmod 755 "$OUT/$NAME"

SIZE=$(du -h "$OUT/$NAME" | cut -f1)
echo "Готово: $OUT/$NAME ($SIZE)"
echo "Запуск:  ./$NAME            (порт по умолчанию 8090)"
echo "         ./$NAME --port 8095 --no-browser"
