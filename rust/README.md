# Перенос панели на Rust (начато 2026-12-18)

Python-панель `basalt-manager2.py` живёт и остаётся рабочей до готовности
переноса. План и все записи партий — в `docs/АУДИТ-RUST.md`.

Объём по решению пользователя: серверное ядро + браузер + трей на Linux,
затем **Windows-ветка целиком на Rust** (партии W1–W7, раздел 14 аудита).
Нативное окно (гейт W9) перенесено партией W9 (раздел 16 аудита): Linux —
GTK3 + WebKit2GTK через dlopen (системные библиотеки), Windows — WebView2
(крейт `webview2-com`) в своём окне Win32; нет стека/дисплея/рантайма —
честный фолбэк в браузер.

Готово: **партия 1** — HTTP-ядро (страницы 7 языков байт в байт, `/api/state`,
`/api/key`, железо, форки GPU, короткие маршруты); **партия 3** — жизненный
цикл сервера (запуск/стоп/рестарт, остановка своего сервера при выходе),
карточка «Запуск» (`/api/launch`), конфиг сервера (`sync_basalt_config`),
удаление моделей, карточка API (сеть/порт/ключ), интерфейс Basalt;
**партия 4** — загрузчик моделей (параллельные закачки с очередью и докачкой
через Range) и проверка актуальности паков на Hugging Face, готовность
пакета по заголовку BASALTMF вместо устаревшего каталога (фикс бага STQ);
**партия 5** — полностью: проверка обновлений движка (5a), хранилище версий
(5b), рабочий процесс обновления: закачка/распаковка/откат/переключение (5c),
самообновление панели (5d), пути и перенос моделей (5e); **партия 6** —
полностью: конфиги 10 клиентских приложений (6a), ярлык в меню приложений
(6b); **партия 7** — установка/удаление user-локальной копии: API-установка,
CLI --install/--uninstall с --launch/--purge/--models/--autostart, точная
семантика каталога состояния; **партия 8** — значок в трее (SNI-протокол
через zbus: org.kde.StatusNotifierItem + dbusmenu, иконка рендерится байт
в байт как в Python). Все маршруты API перенесены; `/api/show-window`
показывает нативное окно, когда оно работает (иначе — как Python в
браузерном режиме: «Нативное окно недоступно»).
Дизайн не меняется: страницы отдаются те же, что из Python-исходника.
**Партия 9** — комплекты сборки (`tools/build-appimage-rust.sh`,
`tools/build-tarball-rust.sh`), документация (`docs/РАЗРАБОТКЕ-RUST.md`,
вводная `docs/ПЕРЕХОД-В-НОВУЮ-СЕССИЮ-RUST.md`) и тщательная отладка UI
всех разделов и кнопок (аудит 13.10: багов не найдено, все сообщения
совпадают с Python).
**Партии W1–W7** — Windows-ветка целиком на Rust (аудит, раздел 14):
кросс-цель `x86_64-pc-windows-gnu` (`tools/build-windows.sh`, линкер
mingw в distrobox-контейнере `winebox`); паритетные ветки путей/железа/
процессов/сервера/клиентов (модуль `win.rs` — Win32 FFI); трей
Shell_NotifyIconW с ICO из логотипа; установка/удаление с диалогами
MessageBoxW, UAC, реестром и .lnk через PowerShell; обновления/движок
(uv.exe из zip, run.bat CRLF, .venv\Scripts); установщик Inno Setup 6
(`tools/build-installer-windows.sh` → `BasaltManager-Setup.exe`:
per-user, ru+en, арт мастера из логотипа панели, автозапуск-задача,
exe со значком и VERSIONINFO); проверка под Wine и контроль захламления
(система не захламляется — все следы в state-каталоге).

**Партия P** (`9a2c58e`) — backend-паритет после синхронизации референса
(целостность BASALTMF, пауза закачки, community-паки, `/api/ping`,
sync/launch без «основной модели», Windows single-instance — раздел 15
аудита). **Партия W9** — нативное окно на обеих ОС (раздел 16 аудита):
Linux — GTK3 + WebKit2GTK через dlopen/dlsym (деvel-пакетов нет — системные
библиотеки, как у Python с gi); Windows — `webview2-com` в своём окне Win32
(WebView2Loader.dll рядом с exe: build-windows.sh/установщик кладут его из
каталога крейта). Попутно: сигнатура PNG в build_png (иконка Windows-трея
раньше никогда не показывалась), кэш gpu_info 3 с (/api/state 51 мс →
0.7 мс — паритет с Python).

Перенос функционально завершён (Linux + Windows, backend + нативное окно).
Осталось только решение про релиз (теги, ассеты GitHub, миграция
установленных Python-копий — п. 15 аудита).

## Как собирать

    export PATH="$HOME/.cargo/bin:$PATH"
    cd rust
    cargo build --release -j 2             # -j 1…2: берегём память машины
    cargo test --release -j 2              # юнит-тесты
    python3 ../tests/rusttest.py           # паритет с Python-панелью (нужен собранный бинарь)
    python3 ../tests/rustdltest.py         # чёрный тест загрузчика: закачка/очередь/остановка,
                                           # пауза, целостность, community-обнаружение и
                                           # «Добавить» (порт 8099, заглушка HF)
    python3 ../tests/rustflowtest.py       # чёрный тест обновления движка (порт 8096)
    python3 ../tests/rustmupdtest.py       # чёрный тест самообновления панели (порт 8094)
    python3 ../tests/rustpathtest.py       # чёрный тест путей и переноса моделей (порт 8093)
    python3 ../tests/rustclitest.py        # чёрный тест конфигов клиентов (порт 8092)
    python3 ../tests/rustshorttest.py      # чёрный тест ярлыка (порт 8100)
    python3 ../tests/rustinstalltest.py    # чёрный тест установки/удаления (порт 8101)
    python3 ../tests/rusttraytest.py       # живой тест трея (порт 8102, сессионная шина)
    python3 ../tests/rustwindtest.py       # ручной тест нативного окна (порт 8104;
                                           # ОТКРЫВАЕТ реальное окно — не в батарея)

Порты 8090 и 8080 не занимать (живые панель и движок); паритетный тест
использует 8091/8095 и песочные HOME/состояние. Правила разработки —
`docs/АУДИТ-RUST.md`, раздел 0.

Windows-сборки (кросс-цель `x86_64-pc-windows-gnu`, линкер mingw в
distrobox-контейнере `winebox`; smoke под Wine — префиксы
`/tmp/opencode/wine-*`):

    tools/build-windows.sh                 # rust/target/x86_64-pc-windows-gnu/release/basalt-manager-panel.exe (для smoke)
    tools/build-installer-windows.sh       # артефакты в dist/ (в git не входят):
                                           #   BasaltManager-Portable.exe — portable:
                                           #     запуск с любого места, без установки
                                           #     (рядом кладётся WebView2Loader.dll —
                                           #     динамическая ссылка на gnu-цели;
                                           #     состояние создаётся при первом запуске)
                                           #   BasaltManager-Setup.exe    — установщик Inno
                                           #     (нужен Inno 6 в префиксе — команда в шапке)

## Файлы

    Cargo.toml        профиль release: opt-level="s", lto="fat", strip, panic="unwind"
    panel/            само ядро панели
    panel/assets/web/ один набор интерфейса: app.html, app.css, js/*.js,
                      i18n/<lang>.json (словаря ru нет — ключом является сама
                      русская фраза); язык переключает клиент
    panel/assets/     каталоги моделей по языкам (gen-catalog.py), logos.json,
                      mark.svg, ui-langs.json, alias-by-file.json
    panel/build.rs    упаковка веб-ассетов в web.bundle + web.index.json (gzip),
                      подстановка логотипов в js/logos.js и проверка страницы
                      (check_html) на этапе сборки
    panel/src/        модули: assets clients community config dl fmt fork http
                      hw install manager models msg paths payload proc server
                      settings sha shortcut state tray update versions window
                      win (win.rs — только Windows-цель; community.rs — семьи,
                      тексты и столбик памяти community-паков; window.rs —
                      нативное окно: GTK3/WebKit2 через dlopen на Linux,
                      WebView2 в окне Win32 на Windows)
    target/           сборка, в git не входит

Установщик Windows (партия W6, в корне репозитория):

    installer/BasaltManager-Setup.iss  скрипт Inno Setup (per-user, ru+en);
                                       корень {app} = %LOCALAPPDATA%\Programs\Basalt,
                                       внутри manager / engine / models / state
    installer/icon.rc                  ресурсы exe: значок + VERSIONINFO
    tools/iss-check.py                 статика .iss без компилятора (BOM,
                                       begin/end, {cm:} ↔ [CustomMessages],
                                       задачи, наличие файлов из [Files])
    installer/art/                     арт мастера/значок/страница (коммитится)
    installer/dist/                    staging установки (BasaltManager.exe), в git не входит
    tools/gen-installer-art.rs         генератор арта (одноразовый, stdlib)
    tools/build-installer-windows.sh   цепочка: windres → cargo → iscc (Wine);
                                       артефакты: dist/BasaltManager-Portable.exe
                                       и dist/BasaltManager-Setup.exe

## Замеры (после партии 4, песочник, эта машина)

    запуск до первого ответа   Python 145 мс  |  Rust 38 мс
    RSS                        Python 63.8 МиБ |  Rust 5.2 МиБ
    страница (медиана)         Python 1.06 мс |  Rust 0.51 мс
    /api/state (медиана)       Python 14.87 мс | Rust 14.21 мс
    бинарь                     ~4.6 МиБ (TLS-стек rustls)