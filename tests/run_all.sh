#!/bin/bash
# Полный прогон проверок проекта: компиляция Python-скриптов и батарея
# Rust-тестов.
# Запуск из любой директории: bash tests/run_all.sh
# Ни один тест не трогает каталог состояния живого менеджера и не пишет гигабайты.
set -u
cd "$(dirname "$0")/.." || exit 1
fail=0

say() { printf '%-22s %s\n' "$1" "$2"; }

python3 -m py_compile tests/*.py \
  && say "py_compile" "OK" || { say "py_compile" "ПРОВАЛ"; fail=1; }

if PYTHONPATH="${PYFLAKES_PATH:-}" python3 -m pyflakes tests/*.py 2>/dev/null; then
  say "pyflakes" "чисто"
else
  # PYTHONPATH нужен только если pyflakes лежит в отдельной виртуальной среде
  say "pyflakes" "есть замечания (см. вывод выше) или модуль не установлен"
fi

# Rust-ядро проверяется только если собран бинарник: сборка — отдельный шаг
# (cd rust && cargo build --release -j 2).
if [ -x rust/target/release/basalt-manager-panel ]; then
  if timeout 900 python3 tests/rusttest.py > /tmp/basalt-test-rusttest.log 2>&1; then
    say "rusttest" "OK — $(tail -1 /tmp/basalt-test-rusttest.log), $(grep -c '^ok  :' /tmp/basalt-test-rusttest.log) проверок"
  else
    say "rusttest" "ПРОВАЛ — лог /tmp/basalt-test-rusttest.log"
    tail -12 /tmp/basalt-test-rusttest.log
    fail=1
  fi
  # чёрный тест Rust-загрузчика: та же сеть-заглушка, что и у Python- dltest,
  # но против собранного бинарника
  if timeout 900 python3 tests/rustdltest.py > /tmp/basalt-test-rustdltest.log 2>&1; then
    say "rustdltest" "OK — $(tail -1 /tmp/basalt-test-rustdltest.log)"
  else
    say "rustdltest" "ПРОВАЛ — лог /tmp/basalt-test-rustdltest.log"
    tail -12 /tmp/basalt-test-rustdltest.log
    fail=1
  fi
  # чёрный тест проверки обновлений движка (заглушки GitHub API и raw)
  if timeout 900 python3 tests/rustuptest.py > /tmp/basalt-test-rustuptest.log 2>&1; then
    say "rustuptest" "OK — $(tail -1 /tmp/basalt-test-rustuptest.log)"
  else
    say "rustuptest" "ПРОВАЛ — лог /tmp/basalt-test-rustuptest.log"
    tail -12 /tmp/basalt-test-rustuptest.log
    fail=1
  fi
  # чёрный тест хранилища версий (список, миграция, кэш релизов, удаление)
  if timeout 900 python3 tests/rustvertest.py > /tmp/basalt-test-rustvertest.log 2>&1; then
    say "rustvertest" "OK — $(tail -1 /tmp/basalt-test-rustvertest.log)"
  else
    say "rustvertest" "ПРОВАЛ — лог /tmp/basalt-test-rustvertest.log"
    tail -12 /tmp/basalt-test-rustvertest.log
    fail=1
  fi
  # чёрный тест рабочего процесса обновления движка (закачка, откат, переключение)
  if timeout 900 python3 tests/rustflowtest.py > /tmp/basalt-test-rustflowtest.log 2>&1; then
    say "rustflowtest" "OK — $(tail -1 /tmp/basalt-test-rustflowtest.log)"
  else
    say "rustflowtest" "ПРОВАЛ — лог /tmp/basalt-test-rustflowtest.log"
    tail -12 /tmp/basalt-test-rustflowtest.log
    fail=1
  fi
  # чёрный тест самообновления панели (проверка, закачка, применение, ошибки)
  if timeout 900 python3 tests/rustmupdtest.py > /tmp/basalt-test-rustmupdtest.log 2>&1; then
    say "rustmupdtest" "OK — $(tail -1 /tmp/basalt-test-rustmupdtest.log)"
  else
    say "rustmupdtest" "ПРОВАЛ — лог /tmp/basalt-test-rustmupdtest.log"
    tail -12 /tmp/basalt-test-rustmupdtest.log
    fail=1
  fi
  # чёрный тест путей и переноса моделей (сохранение путей, копирование, удаление)
  if timeout 900 python3 tests/rustpathtest.py > /tmp/basalt-test-rustpathtest.log 2>&1; then
    say "rustpathtest" "OK — $(tail -1 /tmp/basalt-test-rustpathtest.log)"
  else
    say "rustpathtest" "ПРОВАЛ — лог /tmp/basalt-test-rustpathtest.log"
    tail -12 /tmp/basalt-test-rustpathtest.log
    fail=1
  fi
  # чёрный тест конфигов клиентов (запись 10 приложений, слияние, удаление)
  if timeout 900 python3 tests/rustclitest.py > /tmp/basalt-test-rustclitest.log 2>&1; then
    say "rustclitest" "OK — $(tail -1 /tmp/basalt-test-rustclitest.log)"
  else
    say "rustclitest" "ПРОВАЛ — лог /tmp/basalt-test-rustclitest.log"
    tail -12 /tmp/basalt-test-rustclitest.log
    fail=1
  fi
  # чёрный тест ярлыка в меню приложений (установка/удаление, .desktop)
  if timeout 900 python3 tests/rustshorttest.py > /tmp/basalt-test-rustshorttest.log 2>&1; then
    say "rustshorttest" "OK — $(tail -1 /tmp/basalt-test-rustshorttest.log)"
  else
    say "rustshorttest" "ПРОВАЛ — лог /tmp/basalt-test-rustshorttest.log"
    tail -12 /tmp/basalt-test-rustshorttest.log
    fail=1
  fi
  # чёрный тест установки/удаления копии (API, CLI-режимы, --launch)
  if timeout 900 python3 tests/rustinstalltest.py > /tmp/basalt-test-rustinstalltest.log 2>&1; then
    say "rustinstalltest" "OK — $(tail -1 /tmp/basalt-test-rustinstalltest.log)"
  else
    say "rustinstalltest" "ПРОВАЛ — лог /tmp/basalt-test-rustinstalltest.log"
    tail -12 /tmp/basalt-test-rustinstalltest.log
    fail=1
  fi
  # живой тест значка в трее (SNI/dbus через сессионную шину, порт 8102)
  if timeout 900 python3 tests/rusttraytest.py > /tmp/basalt-test-rusttraytest.log 2>&1; then
    say "rusttraytest" "OK — $(tail -1 /tmp/basalt-test-rusttraytest.log)"
  else
    say "rusttraytest" "ПРОВАЛ — лог /tmp/basalt-test-rusttraytest.log"
    tail -12 /tmp/basalt-test-rusttraytest.log
    fail=1
  fi
else
  say "rusttest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustdltest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustuptest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustvertest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustflowtest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustmupdtest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustpathtest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustclitest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustshorttest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rustinstalltest" "пропущен: нет rust/target/release/basalt-manager-panel"
  say "rusttraytest" "пропущен: нет rust/target/release/basalt-manager-panel"
fi

echo
[ "$fail" = 0 ] && echo "ИТОГ: всё зелёное" || echo "ИТОГ: есть провалы — см. выше"
exit "$fail"
