#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест самообновления панели Rust (под-партия 5d, раздел 9b2).

Сеть подменена заглушкой: BASALT_GH_BASE указывает на 127.0.0.1 и отдаёт
релизы MANAGER_REPO (тот же приём, что в rustuptest.py), файлы закачки —
этой же заглушкой. Видеокарта фиксируется хуками BASALT_GPU_*. Реальных
запросов к github.com нет. HOME и состояние — песочница, порт 8094.

Покрытие:
  * проверка: отбор релиза (черновик/пре-релиз мимо), отбор ассета по
    архитектуре, сообщение «Установлена версия …, последний релиз …»;
  * проверка без force тоже ходит в сеть (кэша нет);
  * закачка: .part → переименование, чистка старых файлов каталога, сообщение
    «… скачан (N КБ)»;
  * применение: режим «source» — отказ с подсказкой; режим «installed» —
    атомарная замена копии, записью applied, доступность гаснет;
  * установщик: .sh получает +x, применение отказывает («не нам»);
  * ошибки: 404 (репозиторий закрыт), 403 (лимит), 500 (сеть), пустой
    список релизов, нет файла под архитектуру, сбой закачки;
  * галочка manager-auto-update-check и фоновая проверка при запуске
    (уведомление {kind: update}).

Запуск: python3 tests/rustmupdtest.py
"""
import io
import json
import os
import platform
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PROJ = Path(__file__).resolve().parents[1]
RUST_BIN = PROJ / "rust" / "target" / "release" / "basalt-manager-panel"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustmupdtest"
PANEL_PORT = 8094
REPO = "MoonHunterVIP/basalt-manager"
# Синтетический релиз заведомо новее версии панели (её читают из снимка,
# см. mver): иначе «есть обновление» не наступит никогда.
REL = "9.1"
REL_RC = "9.2-rc1"   # пре-релиз новее стабильного, но стабильный есть — не берётся
ARCH = "aarch64" if platform.machine().lower() in ("aarch64", "arm64") else "x86_64"
OTHER = "x86_64" if ARCH == "aarch64" else "aarch64"
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def synth_kit(version=REL):
    """Архив комплекта: бинарь-заглушка (ELF-магия, ≥ 1 МБ) в папке комплекта."""
    body = b"\x7fELF\x02\x01\x01\x00" + b"\x00" * 1_000_000
    assert len(body) >= 1_000_000, len(body)
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tf:
        info = tarfile.TarInfo(f"kit-{version}/basalt-manager-panel")
        info.size = len(body)
        info.mode = 0o755
        tf.addfile(info, io.BytesIO(body))
    return buf.getvalue(), body


# ---------------------------------------------------------------- заглушка

class Stub:
    def __init__(self):
        self.lock = threading.Lock()
        self.scenario = "ok"
        self.files = {}          # путь -> байты
        self.counts = {"list": 0}

    def reset_counts(self):
        with self.lock:
            self.counts = {"list": 0}

    def counts_snapshot(self):
        with self.lock:
            return dict(self.counts)


STUB = Stub()


def releases_ok(port):
    kit_url = f"http://127.0.0.1:{port}/kit.tar.gz"
    sh_url = f"http://127.0.0.1:{port}/install.sh"
    return [
        # пре-релиз новее стабильного, но стабильный есть — не берётся
        {"tag_name": REL_RC, "prerelease": True,
         "assets": [{"name": f"Basalt-manager-{REL_RC}-linux-{ARCH}.tar.gz",
                     "browser_download_url": kit_url, "size": 1}]},
        {"tag_name": REL,
         "assets": [
             {"name": f"Basalt-manager-{REL}-linux-{OTHER}.tar.gz",
              "browser_download_url": kit_url, "size": 2},   # чужая архитектура
             {"name": f"Basalt-manager-{REL}-linux-{ARCH}.tar.gz",
              "browser_download_url": kit_url, "size": 424242},
             {"name": f"basalt-manager-{REL}.sh",
              "browser_download_url": sh_url, "size": 3},
         ]},
        {"tag_name": "0.9", "draft": True, "assets": []},     # черновик
    ]


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        path, _, _query = self.path.partition("?")
        parts = path.strip("/").split("/")
        if len(parts) == 4 and parts[0] == "repos" and parts[3] == "releases":
            with STUB.lock:
                STUB.counts["list"] += 1
                scenario = STUB.scenario
            if scenario == "closed":
                self._error(404)
            elif scenario == "limit":
                self._error(403)
            elif scenario == "err500":
                self._error(500)
            elif scenario == "empty":
                self._json([])
            elif scenario == "noarch":
                self._json([{"tag_name": REL,
                             "assets": [{"name": f"Basalt-manager-{REL}-linux-{OTHER}.tar.gz",
                                         "browser_download_url": "http://x/a", "size": 1}]}])
            elif scenario == "badfile":
                self._json([{"tag_name": REL,
                             "assets": [{"name": f"Basalt-manager-{REL}-linux-{ARCH}.tar.gz",
                                         "browser_download_url":
                                             f"http://127.0.0.1:{GH_PORT}/missing.tar.gz",
                                         "size": 5}]}])
            elif scenario == "installer":
                self._json([{"tag_name": "1.3",
                             "assets": [{"name": "basalt-manager-1.3.sh",
                                         "browser_download_url":
                                             f"http://127.0.0.1:{GH_PORT}/install.sh",
                                         "size": STUB.files.get("/install.sh", b"").__len__()}]}])
            else:
                self._json(releases_ok(GH_PORT))
            return
        with STUB.lock:
            data = STUB.files.get(path)
        if data is not None:
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        self._error(404)

    def _json(self, obj, code=200):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _error(self, code):
        self.send_response(code)
        self.send_header("Content-Length", "0")
        self.end_headers()


class QuietServer(ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        exc = sys.exc_info()[1]
        if isinstance(exc, (BrokenPipeError, ConnectionResetError)):
            return
        super().handle_error(request, client_address)


class Panel:
    registry = []

    def __init__(self, home, state_dir):
        self.state = state_dir
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state_dir),
                   BASALT_GH_BASE=f"http://127.0.0.1:{GH_PORT}",
                   BASALT_RAW_BASE=f"http://127.0.0.1:{GH_PORT}",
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
            data = json.dumps(body).encode()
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


def wait_mupd(panel, pred, timeout=60):
    """Ждём снимка manager_update с выполнением pred; None — не дождались."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        m = panel.state_json().get("manager_update") or {}
        if pred(m):
            return m
        time.sleep(0.1)
    return None


def main():
    global GH_PORT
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
    (home / "Basalt" / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    GH_PORT = free_port()
    dead_port = free_port()
    (home / "Basalt" / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    kit_bytes, kit_body = synth_kit()
    STUB.files["/kit.tar.gz"] = kit_bytes
    STUB.files["/install.sh"] = "#!/bin/sh\necho установщик\n".encode("utf-8")
    # прошлая закачка, которую каталог должен вычистить
    (state / "manager-updates").mkdir()
    (state / "manager-updates" / "old-file.bin").write_bytes("старый файл".encode("utf-8"))

    server = QuietServer(("127.0.0.1", GH_PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    panel = Panel(home, state)
    try:
        run_checks(panel, home, state, kit_body, len(kit_bytes))
    finally:
        for p in Panel.registry:
            p.stop()
        Panel.registry.clear()
        server.shutdown()

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def run_checks(panel, home, state, kit_body, kit_len):
    upd_dir = state / "manager-updates"
    # версия панели берётся из снимка: тест не приходится править на каждом
    # релизе, а синтетический REL всегда новее неё
    mver = panel.state_json().get("manager_version") or ""
    target = home / ".local" / "lib" / "basalt-manager" / "basalt-manager-panel"

    print("\n--- проверка: отбор релиза и ассета ---")
    r = panel.post("/api/manager-update-check", {"force": True})
    m = r.get("update") or {}
    check(r.get("ok") is True
          and r.get("message") == f"Установлена версия {mver}, последний релиз {REL}",
          f"сообщение: {r.get('message')!r}")
    check(m.get("latest") == REL and m.get("available") is True,
          f"latest/available: {m.get('latest')!r}/{m.get('available')!r}")
    asset = m.get("asset") or {}
    check(asset.get("name") == f"Basalt-manager-{REL}-linux-{ARCH}.tar.gz",
          f"ассет своей архитектуры: {asset.get('name')!r}")
    check(asset.get("kind") == "kit" and asset.get("size") == 424242,
          f"назначение/размер: {asset.get('kind')!r}/{asset.get('size')!r}")
    check(m.get("mode") == "source" and m.get("auto_check") is False,
          f"режим/галочка: {m.get('mode')!r}/{m.get('auto_check')!r}")
    check(str(m.get("note", "")).startswith("Запуск из папки проекта:"),
          f"подсказка source: {m.get('note')!r}")
    check(m.get("error") is None, f"ошибки нет: {m.get('error')!r}")

    print("\n--- проверка без force тоже ходит в сеть (кэша нет) ---")
    STUB.reset_counts()
    r = panel.post("/api/manager-update-check", {})
    check(r.get("ok") is True and STUB.counts_snapshot()["list"] == 1,
          f"запрос к релизам: {STUB.counts_snapshot()['list']}")

    print("\n--- закачка комплекта ---")
    r = panel.post("/api/manager-update", {})
    name = f"Basalt-manager-{REL}-linux-{ARCH}.tar.gz"
    check(r.get("ok") is True and r.get("message") == f"Скачиваю {name}",
          f"старт: {r.get('message')!r}")
    m = wait_mupd(panel, lambda x: x.get("done") or x.get("error"))
    check(m is not None and m.get("error") is None, f"закачка завершилась: {m and m.get('error')!r}")
    if m:
        kb = kit_len // 1024
        check(m.get("message") == f"{name} скачан ({kb} КБ)",
              f"сообщение: {m.get('message')!r}")
        check(m.get("file", "").endswith(name), f"путь файла: {m.get('file')!r}")
    check((upd_dir / name).is_file(), "файл на месте")
    check(not (upd_dir / "old-file.bin").exists(), "прошлая закачка вычищена")
    check(not (upd_dir / f"{name}.part").exists(), ".part убран")

    print("\n--- применение в режиме source: отказ с подсказкой ---")
    r = panel.post("/api/manager-update-apply", {})
    check(r.get("ok") is False
          and str(r.get("message", "")).startswith(
              "Обновление панели в этом режиме вручную: Запуск из папки проекта:"),
          f"отказ: {r.get('message')!r}")

    print("\n--- режим installed: атомарная замена копии ---")
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes(b"\x7fELF\x02\x01\x01\x00old-copy\n")
    (target.parent / ".installed").write_text("лончер установленной копии\n")
    r = panel.post("/api/manager-update-apply", {})
    check(r.get("ok") is True
          and r.get("message") == (
              f"Копия обновлена до {REL}: {target}. Перезапустите менеджер — "
              "пока он не перезапущен, работает старая версия."),
          f"замена: {r.get('message')!r}")
    check(target.read_bytes() == kit_body, "копия заменена байт в байт")
    applied = json.loads((state / "manager-update-applied.json").read_text())
    check(applied.get("tag") == REL, f"applied-запись: {applied}")
    m = panel.state_json()["manager_update"]
    check(m.get("applied") == REL and m.get("available") is False,
          f"после замены available гаснет: {m.get('available')!r}")
    # режим в снимке — из MUPD (последняя проверка), как у Python: копия
    # появилась посреди сессии, но проверка была в режиме «source»
    check(str(m.get("note", "")).startswith("Распакуйте архив:"),
          f"файл скачан — подсказка про архив: {m.get('note')!r}")
    # свежая проверка фиксирует режим «installed»: кнопка становится активной
    r = panel.post("/api/manager-update-check", {"force": True})
    m = panel.state_json()["manager_update"]
    check(m.get("mode") == "installed" and m.get("can_apply") is True,
          f"после проверки: {m.get('mode')!r}/{m.get('can_apply')!r}")
    check(m.get("file_kind") == "kit", f"назначение файла: {m.get('file_kind')!r}")

    print("\n--- установщик: +x и отказ применения ---")
    with STUB.lock:
        STUB.scenario = "installer"
    r = panel.post("/api/manager-update-check", {"force": True})
    check(r.get("ok") is True
          and (r.get("update") or {}).get("asset", {}).get("name") == "basalt-manager-1.3.sh",
          f"ассет-установщик: {(r.get('update') or {}).get('asset', {}).get('name')!r}")
    r = panel.post("/api/manager-update", {})
    check(r.get("ok") is True and r.get("message") == "Скачиваю basalt-manager-1.3.sh",
          f"старт: {r.get('message')!r}")
    m = wait_mupd(panel, lambda x: x.get("done") or x.get("error"))
    check(m is not None and m.get("error") is None, f"закачка: {m and m.get('error')!r}")
    sh = upd_dir / "basalt-manager-1.3.sh"
    check(sh.is_file() and os.access(sh, os.X_OK), "установщик исполняемый (+x)")
    r = panel.post("/api/manager-update-apply", {})
    check(r.get("ok") is False
          and str(r.get("message", "")).startswith(
              "Скачан установщик, а не архив комплекта. Запустите установщик в терминале:"),
          f"отказ: {r.get('message')!r}")

    print("\n--- ошибки GitHub ---")
    cases = [
        ("closed", "GitHub не отдаёт релизы MoonHunterVIP/basalt-manager (404): "
                   "репозиторий закрыт или релизов ещё нет"),
        ("limit", "GitHub отклонил запрос (403): исчерпан анонимный лимит "
                  "60 запросов в час — попробуйте позже"),
        ("empty", "В MoonHunterVIP/basalt-manager пока нет релизов"),
    ]
    for scenario, expected in cases:
        with STUB.lock:
            STUB.scenario = scenario
        r = panel.post("/api/manager-update-check", {"force": True})
        check(r.get("ok") is False and r.get("message") == expected,
              f"{scenario}: {r.get('message')!r}")
    with STUB.lock:
        STUB.scenario = "err500"
    r = panel.post("/api/manager-update-check", {"force": True})
    check(r.get("ok") is False and r.get("message") == "GitHub ответил 500",
          f"err500: {r.get('message')!r}")

    print("\n--- нет файла под архитектуру ---")
    with STUB.lock:
        STUB.scenario = "noarch"
    r = panel.post("/api/manager-update-check", {"force": True})
    expected = f"В релизе {REL} нет файла для этой системы (installed, {ARCH})"
    check(r.get("ok") is False and r.get("message") == expected,
          f"нет файла: {r.get('message')!r}")
    r = panel.post("/api/manager-update", {})
    check(r.get("ok") is False and r.get("message") == expected,
          f"старт без ассета: {r.get('message')!r}")

    print("\n--- сбой закачки ---")
    with STUB.lock:
        STUB.scenario = "badfile"
    r = panel.post("/api/manager-update-check", {"force": True})
    check(r.get("ok") is True, f"проверка: {r.get('message')!r}")
    r = panel.post("/api/manager-update", {})
    check(r.get("ok") is True, f"старт: {r.get('message')!r}")
    m = wait_mupd(panel, lambda x: x.get("done") or x.get("error"))
    check(m is not None and m.get("error") == "Скачивание не удалось: HTTP Error 404: Not Found",
          f"ошибка закачки: {m and m.get('error')!r}")
    check(not (upd_dir / f"Basalt-manager-{REL}-linux-{ARCH}.tar.gz.part").exists(),
          "недокачанный .part убран")

    print("\n--- галочка и фоновая проверка при запуске ---")
    r = panel.post("/api/manager-auto-update-check", {"enabled": True})
    check(r.get("ok") is True
          and r.get("message") == "Проверку обновлений панели при запуске включили",
          f"включили: {r.get('message')!r}")
    st = json.loads((state / "settings.json").read_text())
    check(st.get("manager_update_check") is True, "настройки записаны")
    r = panel.post("/api/manager-auto-update-check", {"enabled": False})
    check(r.get("message") == "Проверку обновлений панели при запуске выключили",
          f"выключили: {r.get('message')!r}")

    # перезапуск с включённой галочкой: кэш свежий (force-проверки выше),
    # applied-запись убираем — available снова True, ждём уведомление
    (state / "manager-update-applied.json").unlink()
    with STUB.lock:
        STUB.scenario = "ok"
    st["manager_update_check"] = True
    (state / "settings.json").write_text(json.dumps(st, ensure_ascii=False))
    panel.stop()
    Panel.registry.remove(panel)
    panel = Panel(home, state)
    m = wait_mupd(panel, lambda x: x.get("notify") is not None, timeout=30)
    check(m is not None and m.get("notify") == {"kind": "update", "latest": REL},
          f"уведомление при запуске: {m and m.get('notify')!r}")


if __name__ == "__main__":
    sys.exit(main())
