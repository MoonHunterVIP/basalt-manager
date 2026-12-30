#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест хранилища версий Rust-панели (партия 5b, раздел 9b).

Сеть подменена заглушкой GitHub (BASALT_GH_BASE — тот же приём, что в
rustuptest.py), видеокарта зафиксирована хуками BASALT_GPU_*, HOME и
состояние — песочница, порт 8097. Реальных запросов к github.com нет.

Покрытие:
  * список версий на диске (только форк карты, сортировка по тегу, признак
    активной) и ленивая миграция старой плоской раскладки;
  * список релизов «скачать любую версию» (черновики и prerelease отбрасываются,
    has_asset/size под платформу), кэш 6 часов и force;
  * раздел снимка versions (store + op);
  * удаление версии (обычной, активной, пустой папки, несуществующей,
    некорректного тега) и удаление всех.

Запуск: python3 tests/rustvertest.py
"""
import json
import os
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustvertest"
PANEL_PORT = 8097
REPO = "KurrynDev13/Basalt-Ada"
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# ---------------------------------------------------------------- заглушка GitHub

RELEASES = [
    {"tag_name": "v0.7.3-ada.6",
     "assets": [{"name": "Basalt-Ada-v0.7.3-ada.6-x64.tar.gz",
                 "browser_download_url": "http://x/6.tar.gz", "size": 424242}]},
    {"tag_name": "v0.7.3-ada.5",
     "assets": [{"name": "Basalt-Ada-v0.7.3-ada.5-arm64.tar.gz",
                 "browser_download_url": "http://x/5-arm.tar.gz", "size": 111}]},
    {"tag_name": "v0.7.2-ada.9", "assets": []},
    {"tag_name": "v0.7.4-ada.1", "prerelease": True,
     "assets": [{"name": "Basalt-Ada-v0.7.4-ada.1-x64.tar.gz", "size": 7}]},
    {"tag_name": "v0.7.3-ada.7", "draft": True,
     "assets": [{"name": "Basalt-Ada-v0.7.3-ada.7-x64.tar.gz", "size": 9}]},
]


class Stub:
    def __init__(self):
        self.counts = {"list": 0}
        self.lock = threading.Lock()

    def reset(self):
        with self.lock:
            self.counts = {"list": 0}

    def snapshot(self):
        with self.lock:
            return dict(self.counts)


STUB = Stub()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        path, _, _query = self.path.partition("?")
        parts = path.strip("/").split("/")
        if len(parts) >= 4 and parts[0] == "repos" and parts[3] == "releases":
            with STUB.lock:
                STUB.counts["list"] += 1
            body = json.dumps(RELEASES).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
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

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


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
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    # хранилище: новая разметка (два пака ada) + старая плоская раскладка
    # (v0.7.2-ada.9 — мигрирует при первом обходе) + пустая папка (упавшая
    # закачка — в списке не показывается)
    vdir = state / "engine-versions"
    for tag in ("v0.7.3-ada.6", "v0.7.3-ada.5"):
        d = vdir / "ada" / tag
        d.mkdir(parents=True)
        (d / "release.tar.gz").write_bytes(b"fake archive " + tag.encode())
    flat = vdir / "v0.7.2-ada.9"
    flat.mkdir(parents=True)
    (flat / "release.tar.gz").write_bytes(b"fake archive old")
    (vdir / "ada" / "v0.7.3-ada.4").mkdir(parents=True)  # без архива

    # активная версия — ada.5 (запись менеджера)
    (state / "installed-version.json").write_text(
        json.dumps({"tag": "v0.7.3-ada.5", "method": "manager", "fork": "ada",
                    "ts": time.time()}, ensure_ascii=False))

    server = QuietServer(("127.0.0.1", GH_PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    panel = Panel(home, state)
    try:
        run_checks(panel, home, state, vdir)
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


def run_checks(panel, home, state, vdir):
    print("\n--- список версий и релизов ---")
    r = panel.post("/api/versions", {})
    store = r.get("store", [])
    tags = [row["tag"] for row in store]
    check(r.get("ok") is True and r.get("message") == "Версий на диске: 3",
          f"сообщение: {r.get('message')!r}")
    check(tags == ["v0.7.3-ada.6", "v0.7.3-ada.5", "v0.7.2-ada.9"],
          f"сортировка по тегу, только форк ada: {tags}")
    by_tag = {row["tag"]: row for row in store}
    check(by_tag.get("v0.7.3-ada.5", {}).get("active") is True
          and by_tag.get("v0.7.3-ada.6", {}).get("active") is False,
          "признак активной версии")
    check(by_tag.get("v0.7.3-ada.5", {}).get("size") == len(b"fake archive v0.7.3-ada.5"),
          "размер архива")
    check("v0.7.3-ada.4" not in tags, "пустая папка (упавшая закачка) не показывается")
    check((vdir / "ada" / "v0.7.2-ada.9" / "release.tar.gz").is_file()
          and not (vdir / "v0.7.2-ada.9").exists(),
          "плоская раскладка мигрировала в ada/")

    avail = r.get("available", [])
    atags = [row["tag"] for row in avail]
    check(atags == ["v0.7.3-ada.6", "v0.7.3-ada.5", "v0.7.2-ada.9"],
          f"релизы без draft/prerelease: {atags}")
    check(avail[0] == {"tag": "v0.7.3-ada.6", "size": 424242, "has_asset": True},
          f"размер и наличие архива: {avail[0]}")
    check(avail[1] == {"tag": "v0.7.3-ada.5", "size": 0, "has_asset": False},
          "архив не под платформу: has_asset=False")

    print("\n--- кэш списка релизов ---")
    cache = state / "versions-list.json"
    check(cache.is_file(), "кэш versions-list.json записан")
    STUB.reset()
    r2 = panel.post("/api/versions", {})
    check(STUB.snapshot()["list"] == 0, "без force в сеть не ходили")
    check([row["tag"] for row in r2.get("store", [])] == tags, "store тот же")
    STUB.reset()
    panel.post("/api/versions", {"force": True})
    check(STUB.snapshot()["list"] == 1, "force сходил в сеть")

    print("\n--- раздел снимка versions ---")
    snap = panel.raw("GET", "/api/state")["versions"]
    check([row["tag"] for row in snap.get("store", [])] == tags, "снимок: store тот же")
    check(snap.get("op") == {"active": False, "op": None, "tag": None, "phase": None,
                             "got": 0, "total": 0, "error": None, "done": False,
                             "message": None},
          f"снимок: op стартовый: {snap.get('op')}")

    print("\n--- удаление версии ---")
    r = panel.post("/api/version-delete", {"tag": "v0.7.3-ada.4"})
    check(r.get("ok") is True
          and r.get("message") == "Версия v0.7.3-ada.4 удалена из хранилища.",
          f"пустая папка удаляется: {r.get('message')!r}")
    check(not (vdir / "ada" / "v0.7.3-ada.4").exists(), "папки ada.4 нет")
    r = panel.post("/api/version-delete", {"tag": "v0.7.3-ada.99"})
    check(r.get("ok") is False and r.get("message") == "Версия v0.7.3-ada.99 не на диске",
          f"нет на диске: {r.get('message')!r}")
    r = panel.post("/api/version-delete", {"tag": "../escape"})
    check(r.get("ok") is False and r.get("message") == "Некорректное имя версии",
          f"некорректный тег: {r.get('message')!r}")
    r = panel.post("/api/version-delete", {})
    check(r.get("ok") is False and r.get("message") == "Некорректное имя версии",
          f"пустой тег: {r.get('message')!r}")
    r = panel.post("/api/version-delete", {"tag": "v0.7.3-ada.5"})
    check(r.get("ok") is True
          and r.get("message") == "Версия v0.7.3-ada.5 удалена из хранилища. "
                                  "Это активная версия — откат к ней станет недоступен.",
          f"активная версия: {r.get('message')!r}")

    print("\n--- удаление всех ---")
    r = panel.post("/api/version-delete-all", {})
    # чистятся папки ТОГО форка, что показан списком: корень хранилища общий,
    # и сносить в нём папки других форков панель не должна
    check(r.get("ok") is True
          and r.get("message") == "Из хранилища удалено версий: 2 (форк ada). "
                                  "Движок и модели не затрагиваются.",
          f"удалено все: {r.get('message')!r}")
    check(not (vdir / "ada").exists(), "папка форка ada снесена")
    r = panel.post("/api/version-delete-all", {})
    check(r.get("ok") is False and r.get("message") == "На диске нет версий",
          f"повтор: {r.get('message')!r}")


if __name__ == "__main__":
    sys.exit(main())