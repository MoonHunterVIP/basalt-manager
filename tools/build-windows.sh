#!/usr/bin/env bash
# Кросс-сборка панели Basalt Manager под Windows (x86_64-pc-windows-gnu).
#
# Тулчейн целиком userspace, без root и без Windows:
#   * rustup-цель x86_64-pc-windows-gnu (хостовый rustc);
#   * компилятор/линкер mingw — обёртка tools/mingw/x86_64-w64-mingw32-gcc на
#     PATH: rustc и cc-rs (ring) находят инструмент по имени. Внутри обёртки —
#     контейнер distrobox «winebox» (dnf mingw64-gcc) или распакованные без root
#     deb-пакеты mingw-w64 в ~/toolchain/root-mingw;
#   * цель создаётся один раз: rustup target add x86_64-pc-windows-gnu.
#
# Использование:
#   tools/build-windows.sh                 # релизная сборка
#   tools/build-windows.sh --release ...   # дополнительные флаги cargo
# Результат: rust/target/x86_64-pc-windows-gnu/release/basalt-manager-panel.exe
#
# Цена обёртки: ~1 с на вызов контейнера; ring компилируется один раз
# (дальше кэш target/), линк — единичный вызов.
set -euo pipefail
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$HERE")"

export PATH="$HERE/mingw:$PATH"

# нужен компилятор под цель: либо контейнер distrobox «winebox»
#   distrobox create --name winebox --image docker.io/library/fedora:42 --pull &&
#   distrobox enter winebox -- sudo dnf install -y wine mingw64-gcc
# либо распакованные без root deb-пакеты mingw-w64 (см. tools/mingw/):
#   для каждой из mingw-w64-common, mingw-w64-x86-64-dev, gcc-mingw-w64-base,
#   gcc-mingw-w64-x86-64, gcc-mingw-w64-x86-64-posix{,-runtime},
#   binutils-mingw-w64-x86-64:
#     curl -O http://archive.ubuntu.com/ubuntu/<pool/…>.deb
#     dpkg -x <пакет>.deb ~/toolchain/root-mingw
if ! distrobox list 2>/dev/null | grep -q winebox &&
   [ ! -x "$HOME/toolchain/root-mingw/usr/bin/x86_64-w64-mingw32-gcc-posix" ]; then
    echo "нет mingw-компилятора: ни контейнера «winebox», ни ~/toolchain/root-mingw — см. шапку файла" >&2
    exit 1
fi

cd "$ROOT/rust"
# -j 2 — правило проекта: RAM под сборку ограничена (живой стек рядом)
cargo build --release -j 2 -p basalt-manager-panel --target x86_64-pc-windows-gnu "$@"

# WebView2Loader.dll рядом с exe: на gnu-цели webview2-com-sys линкуется
# динамически (raw-dylib импорт) — Windows нужен этот dll рядом с программой
# (требование Microsoft:
# learn.microsoft.com/edge/webview2/concepts/distribution). Дll берётся из
# каталога крейта (полагается с webview2-com-sys).
EXE_DIR="target/x86_64-pc-windows-gnu/release"
DLL=$(ls "$HOME"/.cargo/registry/src/*/webview2-com-sys-*/x64/WebView2Loader.dll 2>/dev/null | head -1)
if [ -z "$DLL" ]; then
    echo "WebView2Loader.dll не найден в каталоге cargo registry" >&2
    exit 1
fi
cp "$DLL" "$EXE_DIR/WebView2Loader.dll"
echo "Готово: $EXE_DIR/basalt-manager-panel.exe + WebView2Loader.dll"
