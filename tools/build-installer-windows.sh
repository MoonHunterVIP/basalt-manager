#!/usr/bin/env bash
# Цепочка установщика Windows (партия W6): BasaltManager.exe с иконкой и
# версией файла → iscc под Wine → BasaltManager-Setup.exe.
#
# Требования (эта машина):
#   * rustup-цель x86_64-pc-windows-gnu + контейнер winebox (distrobox,
#     fedora:42: mingw binutils — windres, wine);
#   * Inno Setup 6, установленный в префикс (одноразово):
#       curl -L -o /tmp/opencode/innosetup-6.7.4.exe \
#         https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe
#       distrobox enter winebox -- bash -lc \
#         'export WINEPREFIX=/tmp/opencode/wine-smoke WINEDEBUG=-all; \
#          wine "Z:\tmp\opencode\innosetup-6.7.4.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART'
#
# Запуск: tools/build-installer-windows.sh
# Результаты (корень dist/, в git не входят):
#   BasaltManager-Portable.exe — portable-версия (один exe, без установки;
#                               нужен WebView2Loader.dll рядом);
#   BasaltManager-Setup.exe    — установщик Inno Setup;
#   Basalt-Manager-$V-Windows-Portable.zip — Portable exe + WebView2Loader.dll
#                               (имя релизного ассета берётся из MANAGER_VERSION).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/installer/dist"
ICON_O=/tmp/opencode/basalt-icon.o # без пробелов в пути — для link-arg rustc
PREFIX="${WINEPREFIX:-/tmp/opencode/wine-smoke}"

# 1. Ресурсы exe: значок + VERSIONINFO (windres — в контейнере).
#    PATH в контейнере задаём строго: с переотправленным host-PATH обёртка
#    tools/mingw даёт рекурсию (обёртка зовёт distrobox внутри контейнера —
#    грабли W2, аудит 14.1). /tmp/opencode — общий с хостом, путь без
#    пробелов — для link-arg rustc.
distrobox enter winebox -- bash -lc "export PATH=/usr/bin:/bin; x86_64-w64-mingw32-windres '-I$ROOT/installer' -i '$ROOT/installer/icon.rc' -O coff -o /tmp/opencode/basalt-icon.o"

# 2. exe с иконкой: link-arg — абсолютный путь (argv линковщика не проходит
#    через шелл, пробелы в ROOT допустимы); RUSTFLAGS — только для этой цели
export PATH="$HOME/.cargo/bin:$ROOT/tools/mingw:$PATH"
cd "$ROOT/rust"
RUSTFLAGS="-C link-arg=$ICON_O" cargo build --release -j 2 -p basalt-manager-panel \
  --target x86_64-pc-windows-gnu

# 3. Артефакты Windows (корень dist/ — как у Linux-комплектов):
#    * BasaltManager-Portable.exe — portable exe (входит в portable-zip
#      вместе с WebView2Loader.dll; состояние — <корень>\state, где корень
#      по умолчанию %LOCALAPPDATA%\Programs\Basalt (paths.rs::win_basalt_root));
#    * BasaltManager.exe — staging для iscc (в установщике имя установленного
#      exe — BasaltManager.exe, решение 14.3 #1).
#    Релизные ассеты (с именем ОС): Basalt-Manager-$VERSION-Windows-Setup.exe
#    и Basalt-Manager-$VERSION-Windows-Portable.zip.
mkdir -p "$ROOT/dist" "$DIST"
cp target/x86_64-pc-windows-gnu/release/basalt-manager-panel.exe \
  "$ROOT/dist/BasaltManager-Portable.exe"
cp target/x86_64-pc-windows-gnu/release/basalt-manager-panel.exe \
  "$DIST/BasaltManager.exe"

# WebView2Loader.dll рядом с exe (на gnu-цели ссылка динамическая — см.
# build-windows.sh; требование Microsoft:
# learn.microsoft.com/edge/webview2/concepts/distribution)
DLL=$(ls "$HOME"/.cargo/registry/src/*/webview2-com-sys-*/x64/WebView2Loader.dll 2>/dev/null | head -1)
if [ -z "$DLL" ]; then
    echo "WebView2Loader.dll не найден в каталоге cargo registry" >&2
    exit 1
fi
cp "$DLL" "$ROOT/dist/WebView2Loader.dll"
cp "$DLL" "$DIST/WebView2Loader.dll"

# 4. iscc под Wine (Inno 6 в префиксе; OutputDir=dist — относительно .iss)
ISCC='C:\Program Files (x86)\Inno Setup 6\ISCC.exe'
if ! distrobox enter winebox -- bash -lc \
  "test -f \"${PREFIX}/drive_c/Program Files (x86)/Inno Setup 6/ISCC.exe\"" 2>/dev/null; then
  echo "Inno Setup не найден в префиксе $PREFIX — см. требования в шапке скрипта" >&2
  exit 1
fi
distrobox enter winebox -- bash -lc \
  "export WINEPREFIX='$PREFIX' WINEDEBUG=-all; wine \"$ISCC\" \"Z:$ROOT/installer/BasaltManager-Setup.iss\""

# 5. ZIP-комплект Windows (Setup + Portable + WebView2Loader.dll — portable
#    без dll не запускается: на gnu-цели ссылка на него динамическая).
#    Версия — из MANAGER_VERSION (state.rs), как в Linux-комплектах.
VERSION=$(sed -n 's/pub const MANAGER_VERSION: &str = "\(.*\)";/\1/p' \
          "$ROOT/rust/panel/src/state.rs" | head -1)
if [ -z "$VERSION" ]; then
  echo "не найдена MANAGER_VERSION в state.rs" >&2
  exit 1
fi
ZIP="$ROOT/dist/Basalt-Manager-$VERSION-Windows-Portable.zip"
rm -f "$ZIP"   # zip дописывает в существующий архив — старый мусор не оставлять
(cd "$ROOT/dist" && zip -q "$ZIP" \
  BasaltManager-Portable.exe WebView2Loader.dll)

# релизный ассет установщика — с именем ОС в названии
SETUP_ASSET="$ROOT/dist/Basalt-Manager-$VERSION-Windows-Setup.exe"
cp "$ROOT/dist/BasaltManager-Setup.exe" "$SETUP_ASSET"

ls -la "$SETUP_ASSET" "$ZIP"