#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест нативного окна Rust-панели (W9).

Тест ОТКРЫВАЕТ НАСТОЯЩЕЕ ОКНО на рабочем столе (GTK3 + WebKit2GTK), поэтому
в батарею run_all.sh он не входит — запускать вручную:
    python3 tests/rustwindtest.py

Покрытие:
  * нативный режим (стек GTK/WebKit и дисплей есть, без --no-browser):
    /api/state — window.win == true, window.native == true;
    /api/show-window — ok, «Окно открыто»;
  * SIGTERM панелью — код выхода 0 (нативный путь: обработчик сигнала лишь
    пишет «q» в трубу, окно закрывается, Gtk.main возвращается, main()
    доделывает выход штатно); маркер manager.json снят;
  * фолбэк без дисплея (DISPLAY/WAYLAND_DISPLAY пусты): нативный режим не
    стартует — «Не удалось открыть нативное окно — панель в браузере»,
    window.native == false, /api/show-window — «Нативное окно недоступно»,
    SIGTERM — код 143 (путь браузерного режима);
  * --no-browser: окно не открывается (браузерный режим), тот же ответ
    /api/show-window.

Порт 8104. Состояние — песочница; живой стек не трогаем.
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustwindtest"
PANEL_PORT = 8104
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def get_json(port, path, timeout=10):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8"))


def post_json(port, path, body=None, timeout=10):
    req = urllib.request.Request(
        f"http://127.0.0.1:{port}{path}",
        data=json.dumps(body if body is not None else {}).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8"))


def wait_up(port, timeout=40):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            get_json(port, "/api/ping", timeout=2)
            return True
        except Exception:
            time.sleep(0.3)
    return False


def wait_native(port, timeout=25):
    """Ждём, пока окно появится в снимке (gtk-инициализация занимает секунды)."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            st = get_json(port, "/api/state", timeout=5)
            w = st.get("window") or {}
            if w.get("native"):
                return w
        except Exception:
            pass
        time.sleep(0.3)
    return None


def spawn(args, env, log):
    return subprocess.Popen(
        [str(RUST_BIN), "--port", str(PANEL_PORT), *args],
        env=env, cwd=str(SANDBOX / "home"),
        stdout=open(log, "w"), stderr=subprocess.STDOUT, text=True,
        start_new_session=True,
    )


def stop(p, timeout=15):
    """Шлём SIGTERM и ждём кода выхода."""
    try:
        p.send_signal(signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        return p.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        p.kill()
        return p.wait(timeout=5)


def base_env(home, state, drop_display=False):
    env = dict(os.environ)
    env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state))
    if drop_display:
        # фолбэк: дисплея нет — gtk_init не рискуем (Python: _linux_display_ok)
        env.update(DISPLAY="", WAYLAND_DISPLAY="", XDG_RUNTIME_DIR="")
    return env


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

    if not (os.environ.get("DISPLAY", "").strip() or os.environ.get("WAYLAND_DISPLAY", "").strip()):
        raise SystemExit("Нет дисплея (DISPLAY/WAYLAND_DISPLAY пусты) — тест окна не пройдёт;"
                         " запустите из графической сессии")

    # ------------------------------------------------------- 1. нативный режим
    print("\n--- нативный режим: окно, show-window, выход сигналом ---")
    log = SANDBOX / "panel-native.log"
    p = spawn(["--no-tray"], base_env(home, state), log)
    try:
        check(wait_up(PANEL_PORT), "панель поднялась (порт отвечает)")
        w = wait_native(PANEL_PORT)
        check(w is not None, "нативное окно открылось (window.native == true)")
        if w is not None:
            check(w.get("win") is True, "window.win == true (стек GTK3+WebKit на месте)")
            check(w.get("close") == "tray", "window.close == tray (режим по умолчанию)")
        resp = post_json(PANEL_PORT, "/api/show-window")
        check(resp.get("ok") is True and resp.get("message") == "Окно открыто",
              f"/api/show-window — окно открыто ({resp.get('message')})")
        rc = stop(p)
        check(rc == 0, f"SIGTERM — код выхода 0 (нативный путь), получен {rc}")
        check(not (state / "manager.json").exists(), "маркер manager.json снят")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait(timeout=5)

    # ------------------------------------------------------- 2. фолбэк без дисплея
    print("\n--- фолбэк: дисплей недоступен — браузерный режим ---")
    shutil.rmtree(state, ignore_errors=True)
    state.mkdir(parents=True)
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))
    log = SANDBOX / "panel-nodisplay.log"
    p = spawn(["--no-tray"], base_env(home, state, drop_display=True), log)
    try:
        check(wait_up(PANEL_PORT), "панель поднялась без дисплея")
        deadline = time.monotonic() + 10
        found = False
        while time.monotonic() < deadline:
            try:
                text = log.read_text(encoding="utf-8", errors="replace")
            except OSError:
                text = ""
            if "Не удалось открыть нативное окно" in text:
                found = True
                break
            time.sleep(0.2)
        check(found, "в журнале — «Не удалось открыть нативное окно — панель в браузере»")
        st = get_json(PANEL_PORT, "/api/state")
        w = st.get("window") or {}
        check(w.get("native") is False, "window.native == false (окна нет)")
        resp = post_json(PANEL_PORT, "/api/show-window")
        check(resp.get("ok") is False and resp.get("message") == "Нативное окно недоступно",
              f"/api/show-window — недоступно ({resp.get('message')})")
        rc = stop(p)
        check(rc == 143, f"SIGTERM — код выхода 143 (путь браузерного режима), получен {rc}")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait(timeout=5)

    # ------------------------------------------------------- 3. --no-browser
    print("\n--- --no-browser: окно не открывается ---")
    shutil.rmtree(state, ignore_errors=True)
    state.mkdir(parents=True)
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))
    log = SANDBOX / "panel-nobrowser.log"
    p = spawn(["--no-tray", "--no-browser"], base_env(home, state), log)
    try:
        check(wait_up(PANEL_PORT), "панель поднялась (--no-browser)")
        st = get_json(PANEL_PORT, "/api/state")
        w = st.get("window") or {}
        check(w.get("native") is False, "window.native == false (--no-browser выключает окно)")
        resp = post_json(PANEL_PORT, "/api/show-window")
        check(resp.get("ok") is False, "/api/show-window — недоступно")
        rc = stop(p)
        check(rc == 143, f"SIGTERM — код выхода 143, получен {rc}")
    finally:
        if p.poll() is None:
            p.kill()
            p.wait(timeout=5)

    print("\n=== ИТОГ ===")
    if FAIL:
        print("ПРОВАЛОВ:", len(FAIL))
        for f in FAIL:
            print(" -", f)
        return 1
    print("ИТОГ: всё зелёное")
    return 0


if __name__ == "__main__":
    sys.exit(main())