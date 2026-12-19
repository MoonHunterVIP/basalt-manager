#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест ярлыка в меню приложений Rust-панели (под-партия 6b).

Сеть не нужна: галочки автопроверок выключены, порт движка мёртвый. HOME и
состояние — песочница, порт 8100. Все проверки — через HTTP API и файлы в
песочном HOME (каталоги ~ в тесте не настоящие, система не затрагивается).

Покрытие:
  * добавление: .desktop-файл с точными полями (Name/StartupWMClass/
    Categories/Path/Icon), Exec — бинарь панели, иконка basalt-manager.svg,
    права 755;
  * снимок: shortcut=false до и true после;
  * удаление: файл и иконки убраны; повторное удаление — «Ярлыка нет»;
  * маркер .installed: Exec — лончер из маркера, если он существует.

Запуск: python3 tests/rustshorttest.py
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustshorttest"
PANEL_PORT = 8100
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Panel:
    def __init__(self, home, state_dir):
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state_dir),
                   BASALT_GPU_CC="8.9", BASALT_GPU_NAME="NVIDIA GeForce RTX 4090",
                   BASALT_GPU_MEM_MIB="24576", BASALT_GPU_DRIVER="610.00")
        self.log = SANDBOX / "panel.log"
        self.p = subprocess.Popen(
            [str(RUST_BIN), "--port", str(PANEL_PORT), "--no-browser", "--no-tray"],
            env=env, cwd=str(home), stdout=open(self.log, "w"), stderr=subprocess.STDOUT,
            text=True, start_new_session=True)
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
    (home / "Basalt" / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    dead_port = free_port()
    (home / "Basalt" / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    panel = Panel(home, state)
    try:
        run_checks(panel, home)
    finally:
        panel.stop()

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def run_checks(panel, home):
    desktop = home / ".local" / "share" / "applications" / "basalt-manager.desktop"
    icons_app = home / ".local" / "share" / "icons" / "hicolor" / "scalable" / "apps"

    print("\n--- до установки ---")
    check(panel.state_json().get("shortcut") is False, "снимок: shortcut=false")
    r = panel.post("/api/shortcut", {"remove": True})
    check(r.get("ok") is False and r.get("message") == "Ярлыка нет",
          f"удаление без ярлыка: {r.get('message')!r}")

    print("\n--- установка ---")
    r = panel.post("/api/shortcut", {})
    check(r.get("ok") is True and r.get("message") == f"Ярлык добавлен: {desktop}",
          f"сообщение: {r.get('message')!r}")
    check(desktop.is_file(), ".desktop-файл на месте")
    entry = desktop.read_text()
    check("Name=Basalt Manager\n" in entry, "Name")
    check("Comment=Локальный сервер Basalt и конфиги клиентских приложений\n" in entry,
          "Comment")
    check(f"Path={home}\n" in entry or f"Path={RUST_BIN.parent}\n" in entry,
          f"Path: {[l for l in entry.splitlines() if l.startswith('Path=')]}")
    check("Icon=basalt-manager\n" in entry, "Icon по имени")
    check("Terminal=false\n" in entry and "StartupNotify=false\n" in entry,
          "Terminal/StartupNotify")
    check("StartupWMClass=basalt-manager\n" in entry, "StartupWMClass")
    check("Categories=Development;\n" in entry, "Categories")
    exec_line = [l for l in entry.splitlines() if l.startswith("Exec=")]
    check(bool(exec_line) and str(RUST_BIN) in exec_line[0],
          f"Exec — бинарь панели: {exec_line}")
    check((icons_app / "basalt-manager.svg").is_file(), "иконка basalt-manager.svg")
    check(oct(desktop.stat().st_mode)[-3:] == "755",
          f"права .desktop: {oct(desktop.stat().st_mode)}")
    svg = (icons_app / "basalt-manager.svg").read_text()
    check(svg.startswith("<svg") and "ember" in svg, "иконка — SVG-маркер")

    print("\n--- снимок после установки ---")
    check(panel.state_json().get("shortcut") is True, "снимок: shortcut=true")

    print("\n--- повторная установка ---")
    desktop.unlink()
    r = panel.post("/api/shortcut", {})
    check(r.get("ok") is True, f"повторная установка: {r.get('message')!r}")
    exec_line = [l for l in desktop.read_text().splitlines() if l.startswith("Exec=")]
    check(str(RUST_BIN) in exec_line[0], f"Exec — снова бинарь: {exec_line}")
    # ветку маркера .installed (Exec — лончер) проверяет партия 7: она
    # создаёт установленную копию с маркером рядом

    print("\n--- удаление ---")
    r = panel.post("/api/shortcut", {"remove": True})
    check(r.get("ok") is True and r.get("message") == "Ярлык убран из меню приложений",
          f"сообщение: {r.get('message')!r}")
    check(not desktop.exists(), ".desktop убран")
    check(not (icons_app / "basalt-manager.svg").exists(), "иконка убрана")
    check(panel.state_json().get("shortcut") is False, "снимок: shortcut=false снова")


if __name__ == "__main__":
    sys.exit(main())
