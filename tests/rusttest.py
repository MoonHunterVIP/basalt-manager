#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрная проверка HTTP-контракта Rust-панели: страницы, заголовки, API и
жизненный цикл. Тест не лезет внутрь реализации — только то, что видит браузер.

Исторически это был parity-тест: один и тот же контракт прогонялся по Python-
панели и по Rust-бинарю, и ответы сверялись между собой. Rust стал основной
реализацией, поэтому проверки теперь идут против контракта самой Rust-панели
(коды, заголовки, форма JSON, детерминированные отказы), без сравнения с
Python- эталоном.

UI-контракт (страницы на 7 языках, ключи JSON, русские тексты) переписывать
нельзя: сверяем, что панель отдаёт их корректно и одинаково с самой собой
(gzip-вариант распаковывается в тот же байт).

Ни один запуск не трогает живой стек: состояние — свой песочник, порт 8095,
браузер и трей выключены.

Запуск: python3 tests/rusttest.py
"""
import gzip
import json
import os
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

PROJ = Path(__file__).resolve().parents[1]
RUST_BIN = PROJ / "rust" / "target" / "release" / "basalt-manager-panel"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rusttest"
RS_PORT = 8095
LANGS = ("ru", "en", "es", "it", "ko", "tr", "zh")
# Маршруты, которые Rust-ядро делает полностью (короткие настройки и тексты).
# Пустые/детерминированные тела — отказ без сети, ответ детерминирован.
DONE_POSTS = [
    ("/api/clear-log", {}),
    ("/api/auto-update-check", {"enabled": True}),
    ("/api/auto-update-check", {"enabled": False}),
    ("/api/manager-auto-update-check", {"enabled": True}),
    ("/api/manager-auto-update-check", {"enabled": False}),
    # режим «source» (копии в ~/.local нет): детерминированный отказ с подсказкой
    ("/api/manager-update-apply", {}),
    # пути: относительный «Basalt» — та же папка, что и по умолчанию;
    # пустой models_dir — снять привязку (модели внутри папки движка)
    ("/api/paths", {"engine_dir": "Basalt"}),
    ("/api/paths", {"models_dir": ""}),
    # конфиги клиентов: в песочнице конфиг сервера без моделей — детерминированный отказ
    ("/api/clients", {"app": "aider"}),
    ("/api/clients", {}),
    ("/api/client-delete", {"app": "aider"}),
    ("/api/client-delete", {"app": "zzz"}),
    ("/api/window-close", {"mode": "tray"}),
    ("/api/window-close", {"mode": "exit"}),
    ("/api/window-close", {"mode": "zzz"}),
    ("/api/fork-check", {}),
    ("/api/fork-skip", {}),
    # установка user-локальной копии: ставит в один и тот же песочный HOME
    ("/api/install-manager", {"autostart": False}),
    # нативного окна в тесте нет (--no-browser): ответ «Нативное окно недоступно»
    ("/api/show-window", {}),
]
# Жизненный цикл и карточка «Запуск». Песочница: движок «есть», но лаунчера нет,
# порт мёртвый, в папке моделей два фейковых пакета. Запросы мутируют общий
# HOME (конфиг сервера, файлы моделей), поэтому между вызовами состояние
# HOME восстанавливается.
LIFECYCLE_POSTS = [
    ("/api/stop", {}),
    ("/api/start", {}),
    ("/api/restart", {}),
    ("/api/launch", {"file": "Qwen4-TestFake.basalt"}),
    ("/api/launch", {"file": "Zzz-Test-7B.basalt", "max_context": 4096, "kv": "int8"}),
    ("/api/launch", {"max_context": 0}),
    ("/api/launch", {"kv": "zzz"}),
    ("/api/launch", {"vram_reserve_mib": 99999}),
    ("/api/launch", {"vision": True}),
    ("/api/delete", {"file": "Qwen4-TestFake.basalt"}),
    ("/api/delete", {"file": "Zzz-Test-7B.basalt"}),
    ("/api/delete", {"file": "nope.basalt"}),
    ("/api/net", {}),
    ("/api/net", {"mode": "zzz"}),
    ("/api/net", {"port": 80}),
    ("/api/net", {"key": "on"}),
    ("/api/net", {"key": "off"}),
    ("/api/open-interface", {}),
    # загрузчик: пустой запрос — детерминированный отказ, без сети
    ("/api/download", {}),
    ("/api/cancel-download", {}),
    ("/api/stop-download", {}),
    # пауза закачки и community-каталог: пустые запросы — отказ без сети
    ("/api/pause-download", {}),
    ("/api/catalog-add", {}),
    ("/api/catalog-add", {"repo": "x/y", "file": "z.txt"}),
]

FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port(port):
    with socket.socket() as s:
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", port))
            return True
        except OSError:
            return False


def pick_dead_port():
    """Свободный порт, который в момент проверок ничего не слушает: ping
    здоровья в песочнице обязан провалиться, а живой движок на 8080 трогать
    нельзя."""
    for port in range(8096, 8200):
        if free_port(port):
            return port
    raise SystemExit("нет свободного порта для песочницы")


def snap_tree(root):
    """Снимок всех файлов дерева (для восстановления общего HOME)."""
    out = {}
    if root.exists():
        for f in sorted(root.rglob("*")):
            if f.is_file():
                out[f] = f.read_bytes()
    return out


def restore_tree(root, snap):
    """Вернуть дерево к снимку: лишние файлы удалить, изменённые — записать."""
    if root.exists():
        for f in list(root.rglob("*")):
            if f.is_file() and f not in snap:
                f.unlink()
    for f, data in snap.items():
        if not f.exists() or f.read_bytes() != data:
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_bytes(data)


class Panel:
    """Запущенная в песочнице панель: общий HOME, своё состояние, без браузера
    и трея."""

    def __init__(self, name, cmd, home, port):
        self.name, self.port, self.home = name, port, home
        self.state = SANDBOX / f"state-{name}"
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(self.state),
                   BASALT_GPU_CC="8.9", BASALT_GPU_NAME="NVIDIA GeForce RTX 4090",
                   BASALT_GPU_DRIVER="580.65.06", BASALT_GPU_MEM_MIB="24564")
        # вывод панели — в файл: при сбое запроса видно, что она писала в этот
        # момент (в pipe оно бы кончилось буфером и молчанием)
        self.log = SANDBOX / f"panel-{name}.log"
        t0 = time.monotonic()
        self.p = subprocess.Popen(cmd, env=env, cwd=str(home),
                                  stdout=open(self.log, "w"), stderr=subprocess.STDOUT,
                                  text=True, start_new_session=True)
        self.ready_ms = None
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            if self.p.poll() is not None:
                out = self.log.read_text() if self.log.exists() else ""
                raise SystemExit(f"{name}: панель завершилась (код {self.p.returncode}):\n{out}")
            try:
                self.get("/api/state")
                self.ready_ms = (time.monotonic() - t0) * 1000
                return
            except Exception:
                time.sleep(0.02)
        self.stop()
        raise SystemExit(f"{name}: панель не ответила за 40 с")

    def raw(self, method, path, body=None, headers=None, timeout=25):
        """Запрос без авто-разжатия: (код, заголовки, тело). 404/400 не ошибка."""
        req = urllib.request.Request(f"http://127.0.0.1:{self.port}{path}", method=method)
        for k, v in (headers or {}).items():
            req.add_header(k, v)
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            req.add_header("Content-Type", "application/json")
        try:
            with urllib.request.urlopen(req, data, timeout=timeout) as r:
                return r.status, dict(r.headers), r.read()
        except urllib.error.HTTPError as e:
            return e.code, dict(e.headers), e.read()
        except (urllib.error.URLError, OSError) as e:
            tail = self.log.read_text()[-1500:] if self.log.exists() else ""
            raise AssertionError(f"{self.name}: запрос {method} {path} не удался ({e}); "
                                 f"панель жива: {self.p.poll() is None}\nвывод панели:\n{tail}") from e

    def get(self, path, **kw):
        return self.raw("GET", path, **kw)

    def post(self, path, body=None, **kw):
        return self.raw("POST", path, body if body is not None else {}, **kw)

    def json(self, method, path, body=None, headers=None):
        code, hd, raw = self.raw(method, path, body, headers)
        return code, hd, json.loads(raw.decode("utf-8"))

    def rss_mib(self):
        for line in Path(f"/proc/{self.p.pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024
        return 0.0

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


def start_panel(home):
    return Panel("rust", [str(RUST_BIN), "--port", str(RS_PORT),
                          "--no-browser", "--no-tray"], home, RS_PORT)


def main():
    if not RUST_BIN.exists():
        raise SystemExit(f"Нет бинарника {RUST_BIN}\n"
                         f"Соберите: cd rust && cargo build --release -j 2")
    if not free_port(RS_PORT):
        raise SystemExit(f"Порт {RS_PORT} занят — тест его не займёт (живой стек не трогаем)")
    if SANDBOX.exists():
        shutil.rmtree(SANDBOX)
    (SANDBOX / "home").mkdir(parents=True)

    home = SANDBOX / "home"
    # Сценарий для проверок жизненного цикла: папка движка «есть», но лаунчера
    # нет; порт в конфиге — мёртвый (ping здоровья обязан провалиться, живой
    # движок на 8080 трогать нельзя); в папке моделей — два фейковых пакета
    # (не из каталога: любой непустой файл считается докачанным).
    eng = home / "Basalt"
    (eng / "models").mkdir(parents=True)
    dead_port = pick_dead_port()
    (eng / "basalt_config.json").write_text(
        json.dumps({"server": {"port": dead_port}}, ensure_ascii=False))
    (eng / "models" / "Qwen4-TestFake.basalt").write_bytes(b"x" * 1000)
    (eng / "models" / "Zzz-Test-7B.basalt").write_bytes(b"x" * 1000)
    # настройки панели: порт сети — тот же мёртвый, чтобы ответы «сервер не
    # запущен» были детерминированными; автопроверки обновлений выключены,
    # чтобы при старте панели не ходили в настоящий GitHub
    stdir = SANDBOX / "state-rust"
    stdir.mkdir(parents=True, exist_ok=True)
    (stdir / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False,
                    "manager_update_check": False}, ensure_ascii=False))

    rs = start_panel(home)
    try:
        rs = run_checks(rs, home)
        measure(rs)
    finally:
        rs.stop()

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def run_checks(rs, home):  # noqa: C901
    """Возвращает актуальный объект панели: её перезапускаем для проверки языка."""
    print("\n--- страницы (7 языков) ---")
    for lang in LANGS:
        code, hd, raw = rs.get(f"/?lang={lang}", headers={"Accept-Encoding": "identity"})
        check(code == 200, f"{lang}: панель отдала 200")
        check(len(raw) > 0, f"{lang}: страница не пуста ({len(raw)} байт)")
        check("text/html" in hd.get("Content-Type", ""),
              f"{lang}: Content-Type {hd.get('Content-Type')}")
        check(f'<html lang="{lang}"' in raw.decode("utf-8", "replace"),
              f"{lang}: <html lang=\"{lang}\">")
        # тот же ответ с gzip должен распаковываться в те же байты
        code_g, hd_g, gz = rs.get(f"/?lang={lang}", headers={"Accept-Encoding": "gzip"})
        ok = hd_g.get("Content-Encoding") == "gzip" and gzip.decompress(gz) == raw
        check(ok, f"{lang}: gzip-вариант распаковывается в ту же страницу "
                  f"({len(gz)} -> {len(raw)} байт)")
        check(code_g == 200, f"{lang}: gzip-ответ 200")

    print("\n--- заголовки и коды ---")
    code, hd, _ = rs.get("/")
    # версия в Server — та же, что у панели в снимке: тест не приходится
    # править на каждом релизе
    _, _, hst = rs.json("GET", "/api/state")
    ver = (hst.get("manager_update") or {}).get("version") or hst.get("manager_version") or ""
    check(bool(ver) and hd.get("Server", "") == f"BasaltManager/{ver}",
          f"Server: {hd.get('Server')}, версия панели в снимке: {ver!r}")
    check(hd.get("Cache-Control") == "no-store", "Cache-Control: no-store")
    check("Date" in hd and hd["Date"].endswith(" GMT"), f"Date в формате RFC: {hd.get('Date')}")
    code, hd, body = rs.get("/api/nope")
    check(code == 404 and body == b"Not found", f"404 для неизвестного GET: {code} {body!r}")

    print("\n--- /api/ping ---")
    code, _, p = rs.json("GET", "/api/ping")
    check(code == 200 and isinstance(p, dict) and p.get("ok") is True,
          f"ping: ok={p.get('ok') if isinstance(p, dict) else p!r}")
    check(isinstance(p, dict) and "pid" in p, f"ping: есть pid, ключи {list(p) if isinstance(p, dict) else p!r}")

    print("\n--- /api/key ---")
    code, _, k = rs.json("GET", "/api/key")
    check(code == 200 and isinstance(k, dict) and "key" in k,
          f"/api/key: ключи {list(k) if isinstance(k, dict) else k!r}")

    print("\n--- /api/state: структура ---")
    code, _, a = rs.json("GET", "/api/state")
    check(code == 200 and isinstance(a, dict) and len(a) > 0,
          f"/api/state: верхних ключей {len(a) if isinstance(a, dict) else a!r}")
    # снимок стабилен между двумя запросами (живые ключи плывут, но структура та же)
    _, _, a2 = rs.json("GET", "/api/state")
    check(isinstance(a2, dict) and set(a) == set(a2),
          "снимок: набор верхних ключей стабилен между запросами")

    print("\n--- короткие POST-маршруты ---")
    for path, body in DONE_POSTS:
        code, _, p = rs.json("POST", path, body)
        check(isinstance(p, dict) and "ok" in p,
              f"POST {path} {json.dumps(body, ensure_ascii=False)}: "
              f"ok={p.get('ok') if isinstance(p, dict) else p!r}")

    print("\n--- жизненный цикл и карточка «Запуск» ---")
    eng = home / "Basalt"
    base = snap_tree(eng)
    for path, body in LIFECYCLE_POSTS:
        restore_tree(eng, base)
        code, _, p = rs.json("POST", path, body)
        # сгенерированный ключ случайный — его формат проверяем отдельно
        key = p.pop("key", None) if isinstance(p, dict) else None
        check(isinstance(p, dict),
              f"POST {path} {json.dumps(body, ensure_ascii=False)}: JSON-ответ")
        if key is not None:
            check(re.fullmatch(r"basalt-[0-9a-f]{12}", str(key)) is not None,
                  f"POST {path}: новый ключ формата basalt-xxxxxxxxxxxx")
    # после всей серии проверок конфигурация должна остаться исходной
    restore_tree(eng, base)
    check(snap_tree(eng) == base, "общий HOME восстановлен после проверок")

    code, _, p = rs.json("POST", "/api/zzz", {})
    check(isinstance(p, dict) and p.get("ok") is False
          and "Неизвестный маршрут" in str(p.get("message")),
          f"неизвестный POST: {p.get('message') if isinstance(p, dict) else p!r}")

    print("\n--- язык по настройке (без ?lang=) ---")
    for lang in ("es", "zh"):
        rs.stop()
        state = rs.state / "settings.json"
        st = json.loads(state.read_text()) if state.exists() else {}
        st["ui_lang"] = lang
        state.write_text(json.dumps(st, ensure_ascii=False))
        rs = start_panel(home)
        page = rs.get("/")[2].decode("utf-8")
        check(f'<html lang="{lang}"' in page, f"ui_lang={lang}: страница отдаётся на этом языке")
    return rs


def measure(rs):
    print("\n--- замеры (та же машина, песочник) ---")
    print(f"запуск до первого /api/state: Rust {rs.ready_ms:.0f} мс")
    times = []
    for _ in range(150):
        t0 = time.monotonic()
        rs.get("/api/state")
        times.append((time.monotonic() - t0) * 1000)
    t0 = time.monotonic()
    rs.get("/")
    page = (time.monotonic() - t0) * 1000
    print(f"Rust: /api/state медиана {statistics.median(times):.2f} мс, "
          f"мин {min(times):.2f}, макс {max(times):.2f}; страница {page:.2f} мс; "
          f"RSS {rs.rss_mib():.1f} МиБ")


if __name__ == "__main__":
    sys.exit(main())