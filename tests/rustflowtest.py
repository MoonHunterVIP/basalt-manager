#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест рабочего процесса обновления движка (под-партия 5c).

Сеть подменена заглушками: BASALT_GH_BASE/BASALT_RAW_BASE — API GitHub
(тот же приём, что в rustuptest.py), архивы релиза отдаёт локальный файловый
сервер. Видеокарта — хуки BASALT_GPU_* (Ada), HOME и состояние — песочница,
порт 8096. Реальных запросов нет.

Покрытие:
  * «Сначала проверьте обновления» без gh_check;
  * установка первого движка: закачка → распаковка → сверка архитектуры →
    подмена нагрузки (модели/конфиг не трогаются) → run-скрипты → запись
    установленного → архив в хранилище версий;
  * окружение: uv уже есть, но замка зависимостей нет — точное сообщение;
  * повторный запуск — «Уже установлена эта версия»;
  * откат к версии из хранилища (архив на диске);
  * переключение с закачкой (архива нет — GH /tags/{tag} → файл → откат);
  * ошибки: чужой форк (blackwell), некорректный тег, уже установленная,
    неизвестный тег (404 → «GitHub недоступен: …»).

uv в .tools/ движка создаётся тестом ЗАРАНЕЕ (пустой файл): в бою его кладёт
ensure_uv скачиванием с github.com, а чёрный тест не должен зависеть от
настоящей сети — при пустом замке зависимостей окружение честно не
собирается, и сообщение детерминировано.

Запуск: python3 tests/rustflowtest.py
"""
import io
import json
import os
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustflowtest"
PANEL_PORT = 8096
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


def synth_tree(arch="sm_89", marker="engine"):
    """Синтетическое дерево Basalt: бинарник с меткой nvcc + serve/."""
    files = {
        "bin/basalt": f"#!/bin/sh\n# nvcc: -arch {arch}\nexec true\n".encode(),
        "serve/engine.py": f"# {marker}\n".encode(),
    }
    return files


def make_archive(path: Path, files=None):
    files = files if files is not None else synth_tree()
    with tarfile.open(path, "w:gz") as tf:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = 0o755 if name.startswith("bin/") else 0o644
            tf.addfile(info, io.BytesIO(data))


# ---------------------------------------------------------------- заглушки

class Stub:
    def __init__(self):
        self.lock = threading.Lock()
        self.archives = {}   # путь файлового сервера -> байты

    def set_archive(self, path, data):
        with self.lock:
            self.archives[path] = data


STUB = Stub()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        path, _, _query = self.path.partition("?")
        parts = path.strip("/").split("/")
        # GitHub API: /repos/{owner}/{name}/releases/latest | /tags/{tag}
        if len(parts) >= 5 and parts[0] == "repos" and parts[3] == "releases":
            if parts[4] == "latest":
                self._json({
                    "tag_name": "v0.7.3-ada.6",
                    "assets": [
                        {"name": "Basalt-Ada-v0.7.3-ada.6-x64.tar.gz",
                         "browser_download_url": f"http://127.0.0.1:{GH_PORT}/v073.tar.gz",
                         "size": STUB.archives.get("/v073.tar.gz", b"").__len__()},
                    ],
                })
                return
            if parts[4] == "tags" and len(parts) >= 6:
                tag = parts[5]
                if tag == "v0.7.2-ada.9":
                    self._json({
                        "tag_name": tag,
                        "assets": [
                            {"name": f"Basalt-Ada-{tag}-x64.tar.gz",
                             "browser_download_url": f"http://127.0.0.1:{GH_PORT}/v072.tar.gz",
                             "size": STUB.archives.get("/v072.tar.gz", b"").__len__()},
                        ],
                    })
                    return
                self._error(404)
                return
        # файлы релизов (скачка архивов)
        with STUB.lock:
            data = STUB.archives.get(path)
        if data is not None:
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        self._error(404)

    def _json(self, obj):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(200)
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


def wait_for(panel, section, pred, timeout=90):
    """Ждём состояния(section) с выполнением pred; None — не дождались."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        v = panel.state_json().get(section)
        if v is not None and pred(v):
            return v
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
    eng = home / "Basalt"
    (eng / "models").mkdir(parents=True)
    state.mkdir(parents=True)

    GH_PORT = free_port()
    dead_port = free_port()
    (eng / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (eng / "models" / "keep-me.basalt").write_bytes(b"models must survive")
    # uv «уже есть» (в бою его кладёт ensure_uv скачиванием — см. шапку теста)
    (eng / ".tools").mkdir(parents=True)
    (eng / ".tools" / "uv").write_bytes(b"")
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    # архивы релизов: v0.7.3-ada.6 (установка) и v0.7.2-ada.9 ( закачка при переключении)
    make_archive(SANDBOX / "v073.tar.gz", synth_tree(marker="v073"))
    make_archive(SANDBOX / "v072.tar.gz", synth_tree(arch="sm_89", marker="v072"))
    STUB.set_archive("/v073.tar.gz", (SANDBOX / "v073.tar.gz").read_bytes())
    STUB.set_archive("/v072.tar.gz", (SANDBOX / "v072.tar.gz").read_bytes())

    server = QuietServer(("127.0.0.1", GH_PORT), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    panel = Panel(home, state)
    try:
        run_checks(panel, home, state, eng, dead_port)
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


def run_checks(panel, home, state, eng, dead_port):
    vdir = state / "engine-versions"

    print("\n--- без проверки: отказ ---")
    r = panel.post("/api/update", {})
    check(r.get("ok") is False and r.get("message") == "Сначала проверьте обновления",
          f"без gh_check: {r.get('message')!r}")

    print("\n--- установка первого движка ---")
    r = panel.post("/api/update-check", {"force": True})
    check(r.get("ok") is True and r["update"]["latest"] == "v0.7.3-ada.6",
          f"проверка: {r.get('message')!r}")
    r = panel.post("/api/update", {})
    check(r.get("ok") is True
          and r.get("message") == f"Начато установка движка из {REPO} (v0.7.3-ada.6)",
          f"старт: {r.get('message')!r}")
    upd = wait_for(panel, "update", lambda u: u.get("done") or u.get("error"))
    check(upd is not None, "обновление завершилось")
    if upd:
        check(upd.get("error") is None, f"ошибки нет: {upd.get('error')!r}")
        expected = (f"Движок установлен: v0.7.3-ada.6 (папка {eng}). "
                    "Окружение не обновлено: в дереве движка нет ни uv.lock, "
                    "ни requirements.txt — не из чего собирать окружение")
        check(upd.get("message") == expected, f"сообщение: {upd.get('message')!r}")
        check(upd.get("active") is False and upd.get("phase") is None, "активность сброшена")

    bin_path = eng / "bin" / "basalt"
    check(bin_path.is_file() and b"-arch sm_89" in bin_path.read_bytes(),
          "бинарник из архива на месте")
    check((eng / "serve" / "engine.py").read_bytes() == b"# v073\n", "serve/ переехал")
    check((eng / "models" / "keep-me.basalt").read_bytes() == b"models must survive",
          "модели не тронуты")
    cfg = json.loads((eng / "basalt_config.json").read_text())
    check(cfg.get("server", {}).get("port") == dead_port, "конфиг сервера не подменён")
    run_sh = eng / "run.sh"
    check(run_sh.is_file() and run_sh.read_text().startswith("#!/usr/bin/env bash"),
          "run.sh создан")
    check(os.access(run_sh, os.X_OK), "run.sh исполняемый")
    check((eng / "run.bat").is_file(), "run.bat создан")
    installed = json.loads((state / "installed-version.json").read_text())
    check(installed.get("tag") == "v0.7.3-ada.6" and installed.get("method") == "manager"
          and installed.get("fork") == "ada",
          f"запись установленного: {installed}")
    store_pack = vdir / "ada" / "v0.7.3-ada.6" / "release.tar.gz"
    check(store_pack.is_file(), "архив лёг в хранилище версий")

    print("\n--- повторный запуск: уже установлена ---")
    r = panel.post("/api/update", {})
    check(r.get("ok") is False and r.get("message") == "Уже установлена эта версия",
          f"повтор: {r.get('message')!r}")

    print("\n--- откат к версии из хранилища ---")
    d = vdir / "ada" / "v0.7.3-ada.5"
    d.mkdir(parents=True)
    make_archive(d / "release.tar.gz", synth_tree(marker="v073-ada5"))
    r = panel.post("/api/version-switch", {"tag": "v0.7.3-ada.5"})
    check(r.get("ok") is True and r.get("message") == "Откатываю движок к v0.7.3-ada.5",
          f"старт отката: {r.get('message')!r}")
    op = wait_for(panel, "versions", lambda v: v["op"].get("done") or v["op"].get("error"))
    check(op is not None, "откат завершился")
    if op:
        check(op["op"].get("error") is None, f"ошибки нет: {op['op'].get('error')!r}")
        check(op["op"].get("message") == "Движок откачен к v0.7.3-ada.5.",
              f"сообщение: {op['op'].get('message')!r}")
    check((eng / "serve" / "engine.py").read_bytes() == b"# v073-ada5\n", "дерево откачено")
    installed = json.loads((state / "installed-version.json").read_text())
    check(installed.get("tag") == "v0.7.3-ada.5", f"запись после отката: {installed}")

    print("\n--- переключение с закачкой (архива нет в хранилище) ---")
    r = panel.post("/api/version-switch", {"tag": "v0.7.2-ada.9"})
    check(r.get("ok") is True
          and r.get("message") == "Скачиваю версию v0.7.2-ada.9 и переключаю движок",
          f"старт: {r.get('message')!r}")
    op = wait_for(panel, "versions", lambda v: v["op"].get("done") or v["op"].get("error"))
    check(op is not None, "переключение завершилось")
    if op:
        check(op["op"].get("error") is None, f"ошибки нет: {op['op'].get('error')!r}")
        check(op["op"].get("message") == "Движок откачен к v0.7.2-ada.9.",
              f"сообщение: {op['op'].get('message')!r}")
    check((vdir / "ada" / "v0.7.2-ada.9" / "release.tar.gz").is_file(),
          "скачанный архив в хранилище")
    check(not (vdir / "ada" / "v0.7.2-ada.9" / "release.tar.gz.part").exists(),
          "временный .part убран")
    check((eng / "serve" / "engine.py").read_bytes() == b"# v072\n", "дерево переключено")

    print("\n--- ошибки переключения ---")
    r = panel.post("/api/version-switch", {"tag": "v0.7.3-blackwell.1"})
    check(r.get("ok") is False
          and r.get("message") == "Версия v0.7.3-blackwell.1 — это Basalt, "
                                  "а видеокарте NVIDIA GeForce RTX 4090 нужен Basalt-Ada",
          f"чужой форк: {r.get('message')!r}")
    r = panel.post("/api/version-switch", {"tag": "../escape"})
    check(r.get("ok") is False and r.get("message") == "Некорректное имя версии",
          f"некорректный тег: {r.get('message')!r}")
    r = panel.post("/api/version-switch", {"tag": "v0.7.2-ada.9"})
    check(r.get("ok") is False and r.get("message") == "Эта версия уже установлена",
          f"уже установлена: {r.get('message')!r}")
    r = panel.post("/api/version-switch", {"tag": "release-9.9.9"})
    check(r.get("ok") is False
          and r.get("message") == "GitHub недоступен: HTTP Error 404: Not Found",
          f"неизвестный тег: {r.get('message')!r}")


if __name__ == "__main__":
    sys.exit(main())