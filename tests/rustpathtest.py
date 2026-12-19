#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест путей и переноса моделей Rust-панели (под-партия 5e, разделы
4 и 4b Python).

Сеть не нужна вовсе: галочки автопроверок выключены, порт движка мёртвый —
панель никуда не ходит. HOME и состояние — песочница, порт 8093.

Покрытие:
  * /api/paths: пустой путь, «не папка», сохранение с нормализацией (хвостовой
    слэш снимается, ~ раскрывается), пустой models_dir снимает привязку;
    формат settings.json как у Python (indent=2 + перевод строки);
  * /api/move-models: та же папка, «не папка», перенос без удаления (старая
    папка цела), перенос с удалением (папка пуста — удалена; не пуста —
    «при желании удалите вручную»), проверка места на диске (разреженный
    файл больше свободного), состояние MOVES в снимке.

Запуск: python3 tests/rustpathtest.py
"""
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

PROJ = Path(__file__).resolve().parents[1]
RUST_BIN = PROJ / "rust" / "target" / "release" / "basalt-manager-panel"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustpathtest"
PANEL_PORT = 8093
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def human_ru(n):
    """Python: human(n) — единицы 1000, русские."""
    units = ("Б", "КБ", "МБ", "ГБ", "ТБ")
    n = float(n)
    for i, unit in enumerate(units):
        if abs(n) < 1000 or i == len(units) - 1:
            return f"{n:.0f} {unit}" if i == 0 else f"{n:.1f} {unit}"
        n /= 1000


class Panel:
    registry = []

    def __init__(self, home, state_dir):
        self.state = state_dir
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state_dir),
                   BASALT_GPU_CC="8.9", BASALT_GPU_NAME="NVIDIA GeForce RTX 4090",
                   BASALT_GPU_MEM_MIB="24576", BASALT_GPU_DRIVER="610.00")
        self.log = SANDBOX / "panel.log"
        self.p = subprocess.Popen(
            [str(RUST_BIN), "--port", str(PANEL_PORT), "--no-browser", "--no-tray"],
            env=env, cwd=str(home), stdout=open(self.log, "w"), stderr=subprocess.STDOUT,
            text=True, start_new_session=True)
        Panel.registry.append(self)
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            if self.p.poll() is not None:
                out = self.log.read_text() if self.log.exists() else ""
                raise SystemExit(f"панель завершилась (код {self.p.returncode}):\n{out}")
            try:
                self.raw("GET", "/api/state")
                return
            except Exception:
                time.sleep(0.02)
        raise SystemExit("панель не ответила за 40 с")

    def raw(self, method, path, body=None, timeout=30):
        req = urllib.request.Request(f"http://127.0.0.1:{PANEL_PORT}{path}", method=method)
        data = None
        if body is not None:
            data = json.dumps(body, ensure_ascii=False).encode("utf-8")
            req.add_header("Content-Type", "application/json")
        with urllib.request.urlopen(req, data, timeout=timeout) as r:
            return json.loads(r.read().decode("utf-8"))

    def post(self, path, body=None):
        return self.raw("POST", path, body if body is not None else {})

    def state_json(self):
        return self.raw("GET", "/api/state")

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


def wait_moves(panel, pred, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        v = panel.state_json().get("moves") or {}
        if pred(v):
            return v
        time.sleep(0.05)
    return None


def main():
    if not RUST_BIN.exists():
        raise SystemExit(f"Нет бинарника {RUST_BIN}\nСоберите: cd rust && cargo build --release -j 2")
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", PANEL_PORT))
        except OSError:
            raise SystemExit(f"Порт {PANEL_PORT} занят — тест его не займёт")
    if SANDBOX.exists():
        shutil.rmtree(SANDBOX)
    home = SANDBOX / "home"
    state = SANDBOX / "state"
    eng = home / "Basalt"
    (eng / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    dead_port = free_port()
    (eng / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    panel = Panel(home, state)
    try:
        run_checks(panel, home, state, eng)
    finally:
        for p in Panel.registry:
            p.stop()
        Panel.registry.clear()

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def run_checks(panel, home, state, eng):
    settings_file = state / "settings.json"

    def settings():
        return json.loads(settings_file.read_text())

    print("\n--- снимок: перенос не шёл ---")
    m = panel.state_json().get("moves") or {}
    check(m == {"active": False, "dir": None, "done_files": 0, "total_files": 0,
                "got": 0, "total": 0, "error": None, "message": None},
          f"стартовое состояние moves: {m}")

    print("\n--- /api/paths: ошибки ---")
    r = panel.post("/api/paths", {"engine_dir": ""})
    check(r.get("ok") is False and r.get("message") == "Путь к папке движка не может быть пустым",
          f"пустой путь: {r.get('message')!r}")
    notdir = home / "не-папка.txt"
    notdir.write_text("я файл")
    r = panel.post("/api/paths", {"engine_dir": str(notdir)})
    check(r.get("ok") is False and r.get("message") == f"«{notdir}» — не папка",
          f"движок не папка: {r.get('message')!r}")
    r = panel.post("/api/paths", {"models_dir": str(notdir)})
    check(r.get("ok") is False and r.get("message") == f"«{notdir}» — не папка",
          f"модели не папка: {r.get('message')!r}")

    print("\n--- /api/paths: сохранение и нормализация ---")
    r = panel.post("/api/paths", {"engine_dir": str(eng) + "/"})
    check(r.get("ok") is True and r.get("message") == "Пути сохранены",
          f"сохранено: {r.get('message')!r}")
    check(settings().get("engine_dir") == str(eng),
          f"хвостовой слэш снят: {settings().get('engine_dir')!r}")
    r = panel.post("/api/paths", {"engine_dir": "~/moved-engine"})
    check(r.get("ok") is True and settings().get("engine_dir") == str(home / "moved-engine"),
          f"~ раскрыт: {settings().get('engine_dir')!r}")
    panel.post("/api/paths", {"engine_dir": str(eng)})  # вернуть обратно
    r = panel.post("/api/paths", {"models_dir": ""})
    check(r.get("ok") is True and "models_dir" not in settings(),
          f"пустой models_dir снимает привязку: {settings().get('models_dir')!r}")
    r = panel.post("/api/paths", {"models_dir": str(home / "models-a")})
    check(r.get("ok") is True and settings().get("models_dir") == str(home / "models-a"),
          f"models_dir сохранён: {settings().get('models_dir')!r}")
    text = settings_file.read_text()
    check(text.endswith("}\n") and '\n  "' in text,
          "формат settings.json как у Python (indent=2 + перевод строки)")

    print("\n--- перенос: подготовка папки с моделями ---")
    models_a = home / "models-a"
    models_a.mkdir()
    (models_a / "a.basalt").write_bytes(b"a" * 1000)
    (models_a / "b.basalt").write_bytes(b"b" * 2000)

    r = panel.post("/api/move-models", {"dir": str(models_a)})
    check(r.get("ok") is False and r.get("message") == "Новая папка совпадает с текущей",
          f"та же папка: {r.get('message')!r}")
    r = panel.post("/api/move-models", {"dir": str(notdir)})
    check(r.get("ok") is False and r.get("message") == f"«{notdir}» — не папка",
          f"не папка: {r.get('message')!r}")

    print("\n--- перенос без удаления старой папки ---")
    models_b = home / "models-b"
    r = panel.post("/api/move-models", {"dir": str(models_b), "remove_old": False})
    check(r.get("ok") is True
          and r.get("message") == f"Копирование 2 моделей в {models_b}…",
          f"старт: {r.get('message')!r}")
    m = wait_moves(panel, lambda v: not v["active"])
    check(m is not None and m.get("error") is None, f"перенос завершился: {m and m.get('error')!r}")
    if m:
        expected = (f"Модели скопированы в {models_b} (2 шт., {human_ru(3000)}). "
                    f"Старая папка {models_a} не тронута — удалите её вручную, "
                    "когда убедитесь, что всё работает")
        check(m.get("message") == expected, f"сообщение: {m.get('message')!r}")
        check(m.get("done_files") == 2 and m.get("total_files") == 2
              and m.get("got") == 3000 and m.get("total") == 3000,
              f"прогресс: {m.get('done_files')}/{m.get('total_files')}, {m.get('got')}/{m.get('total')}")
        check(m.get("dir") == str(models_b), f"направление: {m.get('dir')!r}")
    check((models_b / "a.basalt").is_file() and (models_b / "b.basalt").is_file(),
          "файлы скопированы")
    check((models_a / "a.basalt").is_file(), "старая папка цела")
    check(settings().get("models_dir") == str(models_b),
          f"пути переключены: {settings().get('models_dir')!r}")
    check(json.loads((eng / "basalt_config.json").read_text()) is not None,
          "конфиг сервера перегенерирован (валиден)")

    print("\n--- перенос с удалением: старая папка пустеет ---")
    models_c = home / "models-c"
    r = panel.post("/api/move-models", {"dir": str(models_c), "remove_old": True})
    check(r.get("ok") is True
          and r.get("message") == f"Копирование 2 моделей в {models_c}… и удаление старых файлов",
          f"старт: {r.get('message')!r}")
    m = wait_moves(panel, lambda v: not v["active"])
    check(m is not None and m.get("error") is None, f"перенос завершился: {m and m.get('error')!r}")
    if m:
        expected = (f"Модели скопированы в {models_c} (2 шт., {human_ru(3000)}). "
                    f"Старые файлы и папка {models_b} удалены")
        check(m.get("message") == expected, f"сообщение: {m.get('message')!r}")
    check(not models_b.exists(), "пустая старая папка удалена")
    check((models_c / "a.basalt").is_file(), "файлы на новом месте")

    print("\n--- перенос с удалением: в старой папке есть чужой файл ---")
    (models_c / "чужой.txt").write_text("не моё")
    models_d = home / "models-d"
    r = panel.post("/api/move-models", {"dir": str(models_d), "remove_old": True})
    check(r.get("ok") is True, f"старт: {r.get('message')!r}")
    m = wait_moves(panel, lambda v: not v["active"])
    check(m is not None and m.get("error") is None, f"перенос завершился: {m and m.get('error')!r}")
    if m:
        expected = (f"Модели скопированы в {models_d} (2 шт., {human_ru(3000)}). "
                    f"Старые файлы удалены; папка {models_c} не пуста — "
                    "при желании удалите её вручную")
        check(m.get("message") == expected, f"сообщение: {m.get('message')!r}")
    check(models_c.is_dir() and (models_c / "чужой.txt").is_file(),
          "чужой файл уцелел, папка осталась")
    check(not (models_c / "a.basalt").exists(), "свои файлы удалены")

    print("\n--- проверка места на диске ---")
    models_big = home / "models-big"
    models_big.mkdir()
    panel.post("/api/paths", {"models_dir": str(models_big)})
    free = shutil.disk_usage(models_big).free
    with open(models_big / "big.basalt", "wb") as f:
        f.truncate(free + 10 ** 9)  # разреженный файл: видимый размер > свободного
    models_e = home / "models-e"
    r = panel.post("/api/move-models", {"dir": str(models_e)})
    expected = (f"Недостаточно места на диске: нужно {human_ru(free + 10 ** 9)}, "
                f"свободно {human_ru(free)}")
    check(r.get("ok") is False and r.get("message") == expected,
          f"нет места: {r.get('message')!r}")
    time.sleep(0.3)
    m = panel.state_json().get("moves") or {}
    check(m.get("active") is False, f"копирование не началось: {m.get('active')!r}")
    (models_big / "big.basalt").unlink()


if __name__ == "__main__":
    sys.exit(main())
