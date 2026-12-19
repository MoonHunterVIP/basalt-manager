#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест проверки обновлений движка Rust-панели (партия 5, раздел 9).

Сеть подменена заглушками: BASALT_GH_BASE (GitHub API) и BASALT_RAW_BASE
(raw-файлы git-деревьев) указывают на 127.0.0.1 — тот же приём, что
BASALT_HF_BASE у rustdltest.py. Видеокарта фиксируется хуками BASALT_GPU_*.
Реальных запросов к github.com нет. HOME и состояние — песочница, порт 8098.

Покрытие:
  * чистая система: доступен релиз (установка), архив под платформу, записи
    update-check.json и installed-version.json;
  * кэш 6 часов: повторная проверка без force не ходит в сеть;
  * детекция установленного патча по хэшам маркеров (tools/model_file.py и
    serve/engine/process.py), available по сравнению тегов;
  * ошибки: GitHub 500 — «GitHub недоступен: HTTP Error 500: …»; нет архива
    под платформу — точный текст;
  * смена видеокарты (дерево Ampere, карта Ada): needs_switch и сообщение
    «Видеокарте нужен …»;
  * фоновая проверка при запуске: уведомление {kind, latest, fork, repo}.

Запуск: python3 tests/rustuptest.py
"""
import json
import os
import platform
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

PROJ = Path(__file__).resolve().parents[1]
RUST_BIN = PROJ / "rust" / "target" / "release" / "basalt-manager-panel"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustuptest"
PANEL_PORT = 8098
REPO = "KurrynDev13/Basalt-Ada"       # форк карты Ada (BASALT_GPU_CC=8.9)
FORK_NAME = "Basalt-Ada"
ARCH = "arm64" if platform.machine().lower() in ("aarch64", "arm64") else "x64"
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# ---------------------------------------------------------------- заглушки GitHub

LATEST = {
    "tag_name": "v0.7.3-ada.6",
    "assets": [
        # ловушки: первый — не той платформы/архива; выбор — первый, кто
        # кончается на «-{arch}.tar.gz»
        {"name": f"Basalt-Ada-v0.7.3-ada.6-x64.zip", "browser_download_url": "http://x/zip", "size": 999},
        {"name": f"Basalt-Ada-v0.7.3-ada.6-arm64.tar.gz", "browser_download_url": "http://x/arm", "size": 111},
        {"name": f"Basalt-Ada-v0.7.3-ada.6-{ARCH}.tar.gz", "browser_download_url": "http://x/rel.tar.gz", "size": 424242},
    ],
}
RELEASES = [
    {"tag_name": "v0.7.3-ada.6"},
    {"tag_name": "v0.7.3-ada.5"},
    {"tag_name": "v0.7.2-ada.9"},        # другая база — в кандидаты не годится
    {"tag_name": "v0.7.3-blackwell.1"},  # та же база, но чужой форк (для детекции)
    {"tag_name": "v0.7.3-ada.7", "draft": True},  # черновик — отбрасывается
]


class Stub:
    """Состояние заглушек: ответы API, raw-файлы, счётчики запросов."""

    def __init__(self):
        self.latest = dict(LATEST)
        self.latest_status = 200
        self.releases = list(RELEASES)
        self.no_asset = False          # релиз без архива под платформу
        self.raw = {}                  # (repo, tag, marker) -> байты
        self.counts = {"latest": 0, "list": 0, "raw": 0}
        self.lock = threading.Lock()

    def reset_counts(self):
        with self.lock:
            self.counts = {"latest": 0, "list": 0, "raw": 0}

    def counts_snapshot(self):
        with self.lock:
            return dict(self.counts)


STUB = Stub()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _json(self, obj, code=200):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path, _, query = self.path.partition("?")
        parts = path.strip("/").split("/")
        # GitHub API: /repos/{owner}/{name}/releases/latest | /releases
        if len(parts) >= 4 and parts[0] == "repos" and parts[3] == "releases":
            repo = "/".join(parts[1:3])
            with STUB.lock:
                if len(parts) >= 5 and parts[4] == "latest":
                    STUB.counts["latest"] += 1
                    if STUB.no_asset:
                        rel = {"tag_name": STUB.latest["tag_name"], "assets": []}
                    elif STUB.latest_status != 200:
                        code = STUB.latest_status
                        self.send_response(code)
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return
                    else:
                        rel = STUB.latest
                    self._json(rel)
                    return
                # список релизов (?per_page=N)
                STUB.counts["list"] += 1
                self._json(STUB.releases)
                return
        # raw-файл git-дерева: /{repo-owner}/{repo-name}/{tag}/{marker…}
        if len(parts) >= 4:
            repo = "/".join(parts[:2])
            tag = parts[2]
            marker = "/".join(parts[3:])
            with STUB.lock:
                STUB.counts["raw"] += 1
                data = STUB.raw.get((repo, tag, marker))
            if data is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()


class QuietServer(ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        exc = sys.exc_info()[1]
        if isinstance(exc, (BrokenPipeError, ConnectionResetError)):
            return
        super().handle_error(request, client_address)


# ---------------------------------------------------------------- панель

class Panel:
    # все созданные за прогон панели: finally в main гасит каждую, иначе
    # перезапуск в фазе уведомления оставил бы зомби на порту
    registry = []

    def __init__(self, home, state_dir, env_extra=None):
        self.state = state_dir
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state_dir),
                   BASALT_GH_BASE=f"http://127.0.0.1:{GH_PORT}",
                   BASALT_RAW_BASE=f"http://127.0.0.1:{GH_PORT}",
                   BASALT_GPU_CC="8.9", BASALT_GPU_NAME="NVIDIA GeForce RTX 4090",
                   BASALT_GPU_MEM_MIB="24576", BASALT_GPU_DRIVER="610.00")
        if env_extra:
            env.update(env_extra)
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
                self.state_json()
                return
            except Exception:
                time.sleep(0.02)
        self.stop()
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

    def upd(self):
        return self.state_json()["update"]

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


# ---------------------------------------------------------------- сценарий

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
    eng = home / "Basalt"
    (eng / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    GH_PORT = free_port()
    dead_port = free_port()
    (eng / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    # автопроверки выключены: phases 1–4 детерминированы, сеть трогает только
    # явный /api/update-check
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    # raw-маркеры для детекции: ada.5 совпадает с локальными файлами, ada.6 — нет
    STUB.raw[(REPO, "v0.7.3-ada.5", "tools/model_file.py")] = b"local-ada5"
    STUB.raw[(REPO, "v0.7.3-ada.5", "serve/engine/process.py")] = b"proc-ada5"
    STUB.raw[(REPO, "v0.7.3-ada.6", "tools/model_file.py")] = b"local-ada6"
    STUB.raw[(REPO, "v0.7.3-ada.6", "serve/engine/process.py")] = b"proc-ada6"

    server = QuietServer(("127.0.0.1", GH_PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    panel = Panel(home, state)
    try:
        run_checks(panel, home, state, eng)
    finally:
        for p in Panel.registry:   # гасим все панели прогона, включая перезапущенную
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


def run_checks(panel, home, state, eng):
    print("\n--- чистая система: проверка без кэша ---")
    r = panel.post("/api/update-check", {"force": True})
    upd = r.get("update", {})
    check(r.get("ok") is True, f"ok: {r}")
    check(r.get("message") == f"Последний релиз v0.7.3-ada.6 ({REPO})",
          f"сообщение: {r.get('message')!r}")
    check(upd.get("latest") == "v0.7.3-ada.6", f"latest: {upd.get('latest')!r}")
    asset = upd.get("asset") or {}
    check(asset.get("name", "").endswith(f"-{ARCH}.tar.gz") and asset.get("size") == 424242,
          f"архив под платформу: {asset}")
    check(upd.get("fork") == "ada" and upd.get("fork_name") == FORK_NAME
          and upd.get("repo") == REPO,
          f"форк/репозиторий: {upd.get('fork')}/{upd.get('fork_name')}/{upd.get('repo')}")
    check(upd.get("installed_tag") is None and upd.get("unknown_build") is True,
          f"патч неизвестен: {upd.get('installed_tag')}/{upd.get('unknown_build')}")
    check(upd.get("available") is True, "доступно: установка (движка нет)")
    check(upd.get("needs_switch") is False and upd.get("error") is None, "без switch/ошибки")
    check(upd.get("checked", 0) > 0, f"checked: {upd.get('checked')}")

    cache = json.loads((state / "update-check.json").read_text())
    check(cache.get("fork") == "ada" and cache.get("tag") == "v0.7.3-ada.6"
          and cache.get("asset", {}).get("size") == 424242,
          f"кэш update-check.json: {cache}")
    installed = json.loads((state / "installed-version.json").read_text())
    check(installed.get("tag") is None and installed.get("method") == "detect"
          and installed.get("fork") == "ada",
          f"запись установленного: {installed}")

    print("\n--- кэш 6 часов: повтор без force не ходит в сеть ---")    # noqa: E800
    STUB.reset_counts()
    r2 = panel.post("/api/update-check", {})
    c = STUB.counts_snapshot()
    check(r2.get("ok") is True and r2.get("update", {}).get("latest") == "v0.7.3-ada.6",
          f"ответ по кэшу: {r2.get('message')!r}")
    check(c["latest"] == 0 and c["raw"] == 0,
          f"в сеть не ходили: latest={c['latest']} raw={c['raw']}")
    # force — наоборот, ходит
    STUB.reset_counts()
    panel.post("/api/update-check", {"force": True})
    c = STUB.counts_snapshot()
    check(c["latest"] == 1, f"force сходил в сеть: latest={c['latest']}")

    print("\n--- движок установлен: детекция патча по маркерам ---")
    bin_dir = eng / "bin"
    bin_dir.mkdir(exist_ok=True)
    (bin_dir / "basalt").write_text("#!/bin/sh\n# nvcc: -arch sm_89\nexec true\n")
    (eng / "docs" / "changelog").mkdir(parents=True, exist_ok=True)
    (eng / "docs" / "changelog" / "0.7.3.md").write_text("# 0.7.3\n")
    (eng / "tools").mkdir(exist_ok=True)
    (eng / "tools" / "model_file.py").write_text("local-ada5")
    (eng / "serve" / "engine").mkdir(parents=True, exist_ok=True)
    (eng / "serve" / "engine" / "process.py").write_text("proc-ada5")

    r = panel.post("/api/update-check", {"force": True})
    upd = r.get("update", {})
    check(upd.get("installed_tag") == "v0.7.3-ada.5",
          f"патч определён: {upd.get('installed_tag')!r}")
    check(upd.get("unknown_build") is False, "патч известен")
    check(upd.get("available") is True, "0.7.3-ada.6 > 0.7.3-ada.5: обновление есть")
    installed = json.loads((state / "installed-version.json").read_text())
    check(installed.get("tag") == "v0.7.3-ada.5" and installed.get("method") == "detect",
          f"запись после детекции: {installed}")

    print("\n--- ошибка GitHub ---")
    # кэш удаляем: при свежем кэше Python (и Rust) тихо работают по нему даже
    # при упавшей сети — это отдельное поведение, проверенное выше
    (state / "update-check.json").unlink(missing_ok=True)
    STUB.latest_status = 500
    r = panel.post("/api/update-check", {"force": True})
    check(r.get("ok") is False
          and r.get("message") == "GitHub недоступен: HTTP Error 500: Internal Server Error",
          f"500: {r.get('message')!r}")
    check(r.get("update", {}).get("error") == r.get("message"), "error в update-секции")
    STUB.latest_status = 200

    print("\n--- нет архива под платформу ---")
    STUB.no_asset = True
    r = panel.post("/api/update-check", {"force": True})
    check(r.get("ok") is False
          and r.get("message") == f"В релизе v0.7.3-ada.6 нет архива для этой платформы ({ARCH}, tar.gz)",
          f"нет архива: {r.get('message')!r}")
    STUB.no_asset = False

    print("\n--- смена видеокарты: дерево Ampere, карта Ada ---")
    (bin_dir / "basalt").write_text("#!/bin/sh\n# nvcc: -arch sm_86\nexec true\n")
    fc = panel.post("/api/fork-check", {})
    check(fc.get("ok") is False, f"fork-check видит расхождение: {fc.get('message')!r}")
    r = panel.post("/api/update-check", {"force": True})
    upd = r.get("update", {})
    check(r.get("ok") is True, f"ok: {r.get('message')!r}")
    check(r.get("message") == f"Видеокарте нужен {FORK_NAME} ({REPO}): доступен релиз v0.7.3-ada.6",
          f"сообщение switch: {r.get('message')!r}")
    check(upd.get("needs_switch") is True and upd.get("installed_tag") is None
          and upd.get("available") is True,
          f"needs_switch: {upd.get('needs_switch')}/{upd.get('installed_tag')}/{upd.get('available')}")

    print("\n--- фоновая проверка при запуске: уведомление ---")
    # дерево осталось Ampere при карте Ada → kind="switch"
    (state / "gpu-fork.json").unlink(missing_ok=True)
    (state / "update-check.json").unlink(missing_ok=True)
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": 1,
                    "auto_update_check": True, "manager_update_check": False},
                   ensure_ascii=False))
    panel.stop()
    time.sleep(0.3)
    panel = Panel(home, state)
    notify = None
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        u = panel.upd()
        if u.get("notify"):
            notify = u
            break
        time.sleep(0.1)
    check(notify is not None, "уведомление появилось в снимке")
    if notify:
        check(notify.get("notify") == {"kind": "switch", "latest": "v0.7.3-ada.6",
                                       "fork": FORK_NAME, "repo": REPO},
              f"уведомление: {notify.get('notify')}")
        check(notify.get("checking") is False, "checking сброшен")


if __name__ == "__main__":
    sys.exit(main())