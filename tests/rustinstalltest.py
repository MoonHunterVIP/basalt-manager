#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест установки/удаления копии Rust-панели (партия 7).

Сеть не нужна: галочки автопроверок выключены, порт движка мёртвый. HOME и
состояние — песочница, порт 8101. Проверки — через HTTP API, через запуск
бинаря в CLI-режиме и файлы в песочном HOME (настоящий ~ не затрагивается;
PATH CLI-запусков урезан, чтобы подсказка про PATH была детерминированной).

Покрытие:
  * POST /api/install-manager: копия, маркер .installed, лончер, ярлык с
    Exec из маркера, autostart (644), повторная установка;
  * CLI --install: точный отчёт (копия/лончер/ярлык/состояние/подсказка);
  * CLI --uninstall без флагов: состояние и модели сохраняются, строки
    «сохранено» и «удалить: --purge»;
  * CLI --uninstall --purge --models: удаляет всё;
  * проверка совместимости флагов: --launch, --purge, --models,
    --install+--uninstall — код 2 и точные сообщения;
  * --install --launch: процесс заменяет лончер, установленная панель
    отвечает на своём порту.

Запуск: python3 tests/rustinstalltest.py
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustinstalltest"
PANEL_PORT = 8101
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

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


def cli_env(home, with_state=True):
    """Окружение CLI-запусков: песочный HOME, урезанный PATH (подсказка про
    ~/.local/bin детерминированно появляется), состояние — песочница."""
    env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"}
    if with_state:
        env["BASALT_MANAGER_STATE_DIR"] = str(SANDBOX / "state")
    return env


def run_cli(args, home, with_state=True):
    p = subprocess.run([str(RUST_BIN)] + args, env=cli_env(home, with_state),
                       capture_output=True, text=True, timeout=60, cwd=str(home))
    return p.returncode, p.stdout, p.stderr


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
        run_checks(panel, home, dead_port)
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


def run_checks(panel, home, dead_port):
    lib = home / ".local" / "lib" / "basalt-manager"
    launcher = home / ".local" / "bin" / "basalt-manager"
    desktop = home / ".local" / "share" / "applications" / "basalt-manager.desktop"
    autostart_file = home / ".config" / "autostart" / "basalt-manager.desktop"
    xdg_state = home / ".local" / "share" / "basalt-manager"
    models_dir = home / "Basalt" / "models"

    print("\n--- POST /api/install-manager ---")
    r = panel.post("/api/install-manager", {})
    check(r.get("ok") is True and r.get("message") == (
        f"Копия установлена: {lib}. Запуск — лончером basalt-manager или из "
        "меню приложений; состояние общее с AppImage."),
        f"API установка: {r.get('message')!r}")
    check((lib / "basalt-manager-panel").is_file(), "бинарь установленной копии")
    check((lib / "basalt-manager.svg").is_file(), "иконка рядом с копией")
    check((lib / ".installed").read_text() == f"{launcher}\n",
          ".installed — путь лончера")
    check(launcher.is_file() and 'exec "$SCRIPT" "$@"' in launcher.read_text(),
          "лончер на месте")
    check(oct(launcher.stat().st_mode)[-3:] == "755", "лончер 755")
    check(desktop.is_file(), ".desktop создан")
    entry = desktop.read_text()
    check(f"Exec={launcher}\n" in entry,
          f"Exec из маркера .installed: {[l for l in entry.splitlines() if l.startswith('Exec=')]}")
    check("Icon=basalt-manager\n" in entry, "Icon по имени")

    r = panel.post("/api/install-manager", {"autostart": True})
    check(r.get("ok") is True and ", автозапуск при входе включён" in r.get("message", ""),
          f"API с автозапуском: {r.get('message')!r}")
    check(autostart_file.is_file(), "запись autostart создана")
    ast = autostart_file.read_text()
    check(f"Exec={launcher} --no-browser\n" in ast, "autostart Exec")
    check(oct(autostart_file.stat().st_mode)[-3:] == "644", "autostart 644")

    r = panel.post("/api/install-manager", {})
    check(r.get("ok") is True, f"повторная установка идемпотентна: {r.get('message')!r}")

    print("\n--- CLI: проверка совместимости флагов ---")
    rc, out, err = run_cli(["--launch"], home)
    check(rc == 2 and "--launch работает только с --install" in err,
          f"--launch без --install: код {rc}, {err.splitlines()[0] if err else ''!r}")
    rc, out, err = run_cli(["--purge"], home)
    check(rc == 2 and "--purge работает только с --uninstall" in err,
          f"--purge без --uninstall: код {rc}")
    rc, out, err = run_cli(["--models"], home)
    check(rc == 2 and "--models работает только с --uninstall" in err,
          f"--models без --uninstall: код {rc}")
    rc, out, err = run_cli(["--install", "--uninstall"], home)
    check(rc == 2 and "--install и --uninstall вместе несовместимы" in err,
          f"--install+--uninstall: код {rc}")

    print("\n--- CLI --install: отчёт ---")
    rc, out, err = run_cli(["--install"], home)
    check(rc == 0, f"CLI --install код {rc}: {err}")
    check(out.startswith("Basalt Manager установлен (user-local, без root):\n"),
          "заголовок отчёта")
    check(f"  копия:     {lib}\n" in out, "строка «копия»")
    check(f"  лончер:    {launcher}  (если ~/.local/bin не в PATH — перезайдите "
          "в сессию или добавьте вручную)\n" in out, "строка «лончер» с подсказкой PATH")
    check(f"  Ярлык добавлен: {desktop}\n" in out, "строка ярлыка")
    check(f"  состояние: {xdg_state} (настройки и логи; общее с AppImage)\n" in out,
          "строка состояния (XDG)")
    check("Движок и модели установщиком не ставятся: панель при первом запуске\n"
          "предложит установить движок в ~/Basalt.\n" in out, "финальные строки")

    print("\n--- CLI --uninstall без флагов: состояние и модели сохраняются ---")
    xdg_state.mkdir(parents=True, exist_ok=True)
    (xdg_state / "server.log").write_text("лог\n")
    (models_dir / "Test.basalt").write_bytes(b"x")
    rc, out, err = run_cli(["--uninstall"], home)
    check(rc == 0, f"CLI --uninstall код {rc}: {err}")
    check("Basalt Manager удалён:\n" in out, "заголовок отчёта удаления")
    check(f"  удалено: {lib}\n" in out, "удалена копия")
    check(f"  удалено: {launcher}\n" in out, "удалён лончер")
    check(f"  удалено: {desktop}\n" in out, "удалён ярлык")
    check(f"  удалено: {autostart_file}\n" in out, "удалена запись autostart")
    check(f"  сохранено: {xdg_state} (настройки)\n" in out,
          "строка «сохранено»: логи удаляются всегда, поэтому без «и логи»")
    check(f"            удалить: --purge или вручную rm -rf {xdg_state}\n" in out,
          "подсказка про --purge")
    check(f"  модели сохранены: {models_dir}\n" in out, "строка «модели сохранены»")
    check("Конфиги клиентов не тронуты.\n" in out,
          "финальная строка (движок назван строкой «движок сохранён»)")
    check(not lib.exists() and not launcher.exists() and not desktop.exists()
          and not autostart_file.exists(), "копия, лончер, ярлык, autostart удалены")
    check(xdg_state.is_dir() and models_dir.is_dir(), "состояние и модели целы")

    print("\n--- CLI --uninstall --purge --models: удаляет всё ---")
    xdg_state.mkdir(parents=True, exist_ok=True)
    (xdg_state / "server.log").write_text("лог\n")
    rc, out, err = run_cli(["--install"], home)
    check(rc == 0, f"переустановка код {rc}: {err}")
    rc, out, err = run_cli(["--uninstall", "--purge", "--models"], home)
    check(rc == 0, f"CLI --purge --models код {rc}: {err}")
    check(f"  удалено: {xdg_state} (настройки)\n" in out, "состояние удалено")
    check(f"  удалено: {models_dir} (модели)\n" in out, "модели удалены")
    check("  сохранено:" not in out and "  модели сохранены:" not in out,
          "нет строк «сохранено»")
    check(not xdg_state.exists() and not models_dir.exists(),
          "состояние и модели удалены с диска")

    print("\n--- CLI --install --launch: процесс заменяет установленная панель ---")
    # XDG-состояние новой панели: автопроверки выключены, порт движка мёртвый;
    # BASALT_MANAGER_STATE_DIR не задаём — установленная копия берёт XDG
    xdg_state.mkdir(parents=True, exist_ok=True)
    (xdg_state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))
    launch_port = free_port()
    p = subprocess.Popen(
        [str(RUST_BIN), "--install", "--launch", "--no-browser", "--no-tray",
         "--port", str(launch_port)],
        env=cli_env(home, with_state=False), stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, text=True, start_new_session=True)
    # после exec процесс — лончер → установленная панель; ждём её на порту
    deadline = time.monotonic() + 40
    up = False
    while time.monotonic() < deadline:
        if p.poll() is not None:
            break
        try:
            with urllib.request.urlopen(
                    f"http://127.0.0.1:{launch_port}/api/state", timeout=2) as r_:
                up = r_.status == 200
            if up:
                break
        except Exception:
            time.sleep(0.1)
    check(up, "установленная панель запустилась лончером и отвечает /api/state")
    try:
        os.killpg(os.getpgid(p.pid), signal.SIGTERM)
        p.wait(timeout=10)
    except Exception:
        try:
            os.killpg(os.getpgid(p.pid), signal.SIGKILL)
            p.wait(timeout=5)
        except Exception:
            pass
    # отчёт печатается ДО замены процесса (паритет с print перед os.execv)
    try:
        report = p.stdout.read() if p.stdout else ""
    except Exception:
        report = ""
    check(report.startswith("Basalt Manager установлен (user-local, без root):"),
          "отчёт напечатан до exec")

    # финальная уборка: копия и все следы
    rc, out, err = run_cli(["--uninstall", "--purge", "--models"], home)
    check(rc == 0, f"финальная уборка код {rc}: {err}")


if __name__ == "__main__":
    sys.exit(main())
