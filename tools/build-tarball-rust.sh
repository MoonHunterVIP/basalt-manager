#!/bin/sh
# Basalt Manager (Rust) — переносимый tar.gz-комплект: бинарь + README.
#
# Для ручной установки без AppImage: распаковать, запустить бинарь, при
# желании поставить копию в ~/.local (--install — ярлык, лончер, маркер).
# Бинарь самостоятелен: системный python3 не нужен, ассеты (страницы,
# каталоги, иконка) встроены на этапе сборки cargo.
#
# Что нужно для сборки:
#   * собранный бинарь — cd rust && cargo build --release -j 2;
#   * tar.
#
# Использование:
#   tools/build-tarball-rust.sh [--out DIR]
# Результат: Basalt-Manager-<версия>-<arch>.tar.gz (по умолчанию в корне проекта).
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(dirname "$HERE")
OUT="$ROOT"

while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="$2"; shift 2 ;;
    -h|--help)
      sed -n '2,14p' "$0"; exit 0 ;;
    *) echo "Неизвестный аргумент: $1 (см. --help)" >&2; exit 1 ;;
  esac
done

die() { echo "Ошибка: $*" >&2; exit 1; }

BIN="$ROOT/rust/target/release/basalt-manager-panel"
[ -f "$BIN" ] || die "нет бинарника $BIN — соберите: cd rust && cargo build --release -j 2"

VERSION=$(sed -n 's/pub const MANAGER_VERSION: &str = "\(.*\)";/\1/p' \
          "$ROOT/rust/panel/src/state.rs" | head -1)
[ -n "$VERSION" ] || die "не найдена MANAGER_VERSION в state.rs"

case "$(uname -m)" in
  x86_64)  RT=x86_64 ;;
  aarch64) RT=aarch64 ;;
  *) die "пока собирается только для x86_64 и aarch64 (у вас: $(uname -m))" ;;
esac

TMP=$(mktemp -d "${TMPDIR:-/tmp}/basalt-tarball-rust.XXXXXX")
trap 'rm -rf "$TMP"' EXIT INT TERM
DIR="$TMP/Basalt-Manager-$VERSION-Linux-$RT"
mkdir -p "$DIR"

cp "$BIN" "$DIR/basalt-manager-panel"
chmod 755 "$DIR/basalt-manager-panel"

cat > "$DIR/README.txt" <<EOF
Basalt Manager $VERSION — локальная панель сервера Basalt (Rust-сборка, $RT).

Запуск:
    ./basalt-manager-panel                 # панель на http://127.0.0.1:8090
    ./basalt-manager-panel --port 8095 --no-browser

Установка копии в систему (без root, всё в home):
    ./basalt-manager-panel --install       # ~/.local/lib + лончер + ярлык
    ./basalt-manager-panel --install --autostart   # + запуск при входе
После установки запуск — лончером basalt-manager или из меню приложений.
Удаление копии: ./basalt-manager-panel --uninstall (движок и модели
сохраняются; --purge — также настройки и логи, --models — папку с моделями).

Состояние (настройки, логи): ~/.local/share/basalt-manager — общее для
этого бинаря, установленной копии и AppImage. Движок и модели панель
ставит сама при первом запуске (~/Basalt).

Справка: ./basalt-manager-panel --help
EOF

NAME="Basalt-Manager-$VERSION-Linux-$RT.tar.gz"
mkdir -p "$OUT"
tar -czf "$OUT/$NAME" -C "$TMP" "Basalt-Manager-$VERSION-Linux-$RT"

SIZE=$(du -h "$OUT/$NAME" | cut -f1)
echo "Готово: $OUT/$NAME ($SIZE)"
