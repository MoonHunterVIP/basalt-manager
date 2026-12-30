#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест загрузчика моделей и проверки паков Rust-панели (партия 4).

Сеть подменяета локальной заглушкой: хук BASALT_HF_BASE указывает панели на
127.0.0.1 (тот же приём, что BASALT_GPU_* в tests/rusttest.py) — реальных
запросов к Hugging Face нет. HOME и состояние — песочница, порт 8099.

Покрытие (по логике tests/dltest.py, но чёрно-белое):
  * неизвестный файл / уже скачан / «уже качается»;
  * закачка с прогрессом: файл на диске, конфиг перегенерирован;
  * докачка с места остановки через Range (заглушка логирует заголовки);
  * три параллельные закачки + очередь (BASALT_DL_SLOTS=3), остановка всех;
  * проверка паков: fresh/update/reissued/gone + «лишние» файлы;
  * заголовок BASALTMF: устаревший CATALOG.bytes больше не блокирует целый
    файл, а битый файл из каталога в конфиг не попадает.

Запуск: python3 tests/rustdltest.py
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
CATALOG_ASSET = PROJ / "rust" / "panel" / "assets" / "catalog-ru.json"
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustdltest"
PANEL_PORT = 8099
SIZE = 2_000_000          # «размер пака» в заглушке (каталожные гигабайты не качаем)
FAIL = []


def check(cond, label):
    print(("ok  : " if cond else "FAIL: ") + label)
    if not cond:
        FAIL.append(label)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def make_pack(total: int) -> bytes:
    """Синтетический .basalt РОВНО на total байт: заголовок BASALTMF v2
    (64 + таблица одной секции 128 = 192) + данные. total_size в заголовке
    равен полному размеру файла — как у настоящих паков."""
    assert total > 192
    payload = total - 192
    header = (b"BASALTMF" + (2).to_bytes(4, "little") + (1).to_bytes(4, "little")
              + total.to_bytes(8, "little") + b"\0" * 40)
    section = (b"dense".ljust(64, b"\0") + (192).to_bytes(8, "little")
               + payload.to_bytes(8, "little") + b"\0" * 48)
    assert len(header) == 64 and len(section) == 128
    return header + section + b"\xAB" * payload


# ---------------------------------------------------------------- заглушка HF

class StubState:
    def __init__(self):
        self.files = {}     # путь запроса -> байты
        self.trees = {}     # репозиторий -> список файлов дерева
        self.requests = []  # (путь, заголовок Range)
        self.lock = threading.Lock()

    def saw_range(self, path):
        with self.lock:
            return any(p == path and r for p, r in self.requests)


STATE = StubState()
# Имя файла -> задержка между чанками (сек). По умолчанию 0.05; сцены, где
# остановка должна гарантированно застать активную закачку, замедляют свой
# файл: без этого быстрая заглушка успевает докачать пак, пока тест ждёт
# паузу другой строки (снимок состояния обновляется не мгновенно).
SLOW_FILES = {}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        path, _, _query = self.path.partition("?")
        with STATE.lock:
            STATE.requests.append((path, self.headers.get("Range")))
        if path.startswith("/api/models/") and path.endswith("/tree/main"):
            repo = path[len("/api/models/"):-len("/tree/main")]
            body = json.dumps(STATE.trees.get(repo, []), ensure_ascii=False).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if "/resolve/main/" in path:
            data = STATE.files.get(path)
            if data is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            start = 0
            rng = self.headers.get("Range")
            if rng and rng.startswith("bytes="):
                try:
                    start = int(rng[6:].split("-")[0])
                except ValueError:
                    start = 0
            chunk = data[start:]
            self.send_response(206 if start else 200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(len(chunk)))
            if start:
                self.send_header("Content-Range", f"bytes {start}-{len(data) - 1}/{len(data)}")
            self.end_headers()
            # медленная выдача: закачка всё ещё «идёт», когда жмём остановку
            delay = SLOW_FILES.get(path.rsplit("/", 1)[-1], 0.05)
            view = memoryview(chunk)
            try:
                for i in range(0, len(view), 65536):
                    self.wfile.write(view[i:i + 65536])
                    self.wfile.flush()
                    time.sleep(delay)
            except (BrokenPipeError, ConnectionResetError):
                # панель оборвала поток (отмена) — дописывать нечего
                pass
            return
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()


# ---------------------------------------------------------------- панель

class Panel:
    def __init__(self, home, state_dir):
        self.state = state_dir
        env = dict(os.environ)
        env.update(HOME=str(home), BASALT_MANAGER_STATE_DIR=str(state_dir),
                   BASALT_HF_BASE=f"http://127.0.0.1:{HF_PORT}", BASALT_DL_SLOTS="3")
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
                self.state_json()
                return
            except Exception:
                time.sleep(0.02)
        self.stop()
        raise SystemExit("панель не ответила за 40 с")

    def raw(self, method, path, body=None, timeout=25):
        req = urllib.request.Request(f"http://127.0.0.1:{PANEL_PORT}{path}", method=method)
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            req.add_header("Content-Type", "application/json")
        with urllib.request.urlopen(req, data, timeout=timeout) as r:
            return json.loads(r.read().decode("utf-8"))

    def post(self, path, body=None):
        r = self.raw("POST", path, body if body is not None else {})
        return bool(r.get("ok")), str(r.get("message", ""))

    def state_json(self):
        return self.raw("GET", "/api/state")

    def dl_row(self, name):
        for row in self.state_json()["models"]["dl"]:
            if row["file"] == name:
                return row
        return None

    def stop(self):
        try:
            os.killpg(os.getpgid(self.p.pid), signal.SIGINT)
            self.p.wait(timeout=10)
        except Exception:
            try:
                os.killpg(os.getpgid(self.p.pid), signal.SIGKILL)
            except Exception:
                pass


class QuietServer(ThreadingHTTPServer):
    """Заглушка молчит об обрывах: панель рвёт соединение при отмене закачки —
    это нормальная часть протокола, а не ошибка теста."""

    def handle_error(self, request, client_address):
        exc = sys.exc_info()[1]
        if isinstance(exc, (BrokenPipeError, ConnectionResetError)):
            return
        super().handle_error(request, client_address)


def main():
    global HF_PORT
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

    HF_PORT = free_port()
    dead_port = free_port()
    # конфиг движка и настройки — с мёртвым портом: ping здоровья не достанет
    # живой движок на 8080
    (eng / "basalt_config.json").write_text(
        json.dumps({"server": {"host": "127.0.0.1", "port": dead_port}}, ensure_ascii=False))
    (state / "settings.json").write_text(
        json.dumps({"net_host": "local", "net_port": dead_port,
                    "auto_update_check": False, "manager_update_check": False},
                   ensure_ascii=False))

    # каталог: берём 13 записей с разными именами на диске
    catalog = json.loads(CATALOG_ASSET.read_text(encoding="utf-8"))
    picks, seen = [], set()
    for c in catalog:
        name = c.get("save_as", c["file"])
        if name not in seen:
            seen.add(name)
            picks.append((name, c))
        if len(picks) == 13:
            break
    if len(picks) < 13:
        raise SystemExit("каталог меньше 13 записей — тест не собрать")
    names = {}
    for label, (name, c) in zip("ABCDEFGIJKLMN", picks):
        names[label] = (name, c)

    # заглушка: файлы и деревья репозиториев по ролям
    pack = make_pack(SIZE)
    seed_files = {}     # модели в models-updates.json (размеры для прогресса)
    def add_tree(repo, entries):
        # прямо в STATE.trees: обработчик заглушки читает его, локальная
        # копия в main() осталась бы пустой
        STATE.trees.setdefault(repo, []).extend(entries)
    def tree_entry(name, size, oid):
        return {"path": name, "type": "file", "size": size,
                "lfs": {"size": size, "oid": oid}}

    roles = {
        # A — полная закачка; B — остановка и докачка; C..G — параллельность/очередь
        "A": ("fresh", SIZE, "OID-A0"),
        "B": ("fresh", SIZE, None),
        "C": ("none", SIZE, None), "D": ("none", SIZE, None),
        "E": ("none", SIZE, None), "F": ("none", SIZE, None), "G": ("none", SIZE, None),
        # I..L — роли для проверки паков; oid I совпадает с деревом (иначе
        # «тот же размер, другой oid» дал бы reissued вместо fresh)
        "I": ("none", SIZE, "OID-I"),
        "J": ("none", SIZE, None),
        "K": ("none", SIZE, "OID-K1"),
        "L": ("none", SIZE, None),
        # M, N — тест заголовка BASALTMF (деревья не нужны)
        "M": ("none", 0, None), "N": ("none", 0, None),
    }
    for label, (status, remote, oid) in roles.items():
        name, c = names[label]
        seed_files[name] = {"status": status, "remote": remote or None, "local": None, "oid": oid}
        if label in "ABCDEFGHIJKL":
            repo = c["repo"]
            src = c.get("src") or c["file"]  # catalog-ru: file — имя на диске, src — файл в репозитории
            if label == "A":
                add_tree(repo, [tree_entry(src, SIZE, "OID-A")])
            elif label == "B":
                add_tree(repo, [tree_entry(src, SIZE + 500, "OID-B")])  # размер отличается
            elif label == "I":
                add_tree(repo, [tree_entry(src, SIZE, "OID-I")])
            elif label == "J":
                add_tree(repo, [tree_entry(src, SIZE + 500, "OID-J")])
            elif label == "K":
                add_tree(repo, [tree_entry(src, SIZE, "OID-K2"),
                                tree_entry("Extra-Pack-7B.basalt", 100, "OID-X")])
            elif label == "L":
                pass  # дерева нет — файл пропал из репозитория
            else:
                add_tree(repo, [tree_entry(src, SIZE, f"OID-{label}")])

    (state / "models-updates.json").write_text(
        json.dumps({"checked": 0.0, "files": seed_files, "extra": {}}, ensure_ascii=False))
    # заглушка отдаёт пак для каждого файла закачки (путь запроса = repo/resolve/main/src)
    for label in "ABCDEFGIJKL":
        _name, c = names[label]
        STATE.files[f"/{c['repo']}/resolve/main/{c.get('src') or c['file']}"] = pack

    stub = QuietServer(("127.0.0.1", HF_PORT), Handler)
    threading.Thread(target=stub.serve_forever, daemon=True).start()

    panel = Panel(home, state)
    try:
        run_checks(panel, names, eng, home, state, add_tree, tree_entry)
    finally:
        panel.stop()
        stub.shutdown()

    total = len(FAIL)
    print()
    if total:
        print("Проваленные проверки:")
        for f in FAIL:
            print("  - " + f)
    print(f"ИТОГ: {'всё зелёное' if not total else f'{total} провалов'}")
    return 1 if total else 0


def run_checks(panel, names, eng, home, state, add_tree, tree_entry):
    models = eng / "models"
    config_path = eng / "basalt_config.json"
    pack = make_pack(SIZE)  # тот же синтетический пак, что отдаёт заглушка

    print("\n--- отказ без сети и без каталога ---")
    ok, msg = panel.post("/api/download", {"file": "nope.basalt"})
    check(not ok and msg == "Неизвестный файл", f"неизвестный файл: {msg}")
    ok, msg = panel.post("/api/stop-download", {})
    check(not ok and msg == "Сейчас ничего не качается", f"останавливать нечего: {msg}")

    print("\n--- полная закачка (A) ---")
    name_a = names["A"][0]
    ok, msg = panel.post("/api/download", {"file": name_a})
    check(ok and msg == f"Начата загрузка {name_a}", f"старт: {msg}")
    row = wait_row(panel, name_a, lambda r: r["done"], timeout=60)
    check(row is not None and row["done"] and row["got"] == SIZE,
          f"закачка завершена: got={row and row['got']}")
    check((models / name_a).stat().st_size == SIZE, "файл на диске целиком")
    cfg = json.loads(config_path.read_text())
    check(any(Path(str(m.get("model", ""))).name == name_a for m in cfg.get("models", [])),
          "модель попала в конфиг сервера")

    print("\n--- уже скачан ---")
    ok, msg = panel.post("/api/download", {"file": name_a})
    check(not ok and msg == "Файл уже скачан полностью", f"повторный старт: {msg}")

    print("\n--- отмена удаляет недокачанный файл (B) ---")
    name_b = names["B"][0]
    panel.post("/api/download", {"file": name_b})
    time.sleep(0.4)
    partial = (models / name_b).stat().st_size if (models / name_b).exists() else 0
    check(0 < partial < SIZE, f"частичный файл: {partial} байт")
    ok, msg = panel.post("/api/stop-download", {"file": name_b})
    check(ok and msg == f"Останавливаю {name_b} — недокачанный файл удалю", f"остановка: {msg}")
    check(wait_gone(panel, name_b, 15), "отменённая строка убрана из каталога сразу")
    check(not (models / name_b).exists(), "отмена удалила недокачанный файл")
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(name_b not in inst, "отменённая модель не в карточке (без «Докачать»)")
    # повторная закачка — с нуля (неполного файла нет, Range не нужен)
    ok, msg = panel.post("/api/download", {"file": name_b})
    check(ok, f"повторный старт: {msg}")
    row = wait_row(panel, name_b, lambda r: r["done"], timeout=60)
    check(row is not None and row["done"] and row["got"] == SIZE, "докачка завершилась")

    print("\n--- параллельность и очередь (C..G, слот 3) ---")
    started = []
    for label in "CDE":
        ok, msg = panel.post("/api/download", {"file": names[label][0]})
        started.append((label, ok, msg))
    check(all(ok for _, ok, _ in started), f"три закачки начаты: {[m for _, _, m in started]}")
    ok, msg = panel.post("/api/download", {"file": names["C"][0]})
    check(not ok and "уже качается или ждёт своей очереди" in msg, f"повтор во время закачки: {msg}")
    ok, msg = panel.post("/api/download", {"file": names["F"][0]})
    check(ok and "поставлен в очередь" in msg and "качается 3, ждут 1" in msg,
          f"очередь F: {msg}")
    ok, msg = panel.post("/api/download", {"file": names["G"][0]})
    check(ok and "поставлен в очередь" in msg and "качается 3, ждут 2" in msg,
          f"очередь G: {msg}")
    ok, msg = panel.post("/api/stop-download", {})
    check(ok and msg == "Останавливаю 3 закачки — недокачанные файлы удалены",
          f"остановка всех: {msg}")
    for label in "CDE":
        check(wait_gone(panel, names[label][0], 20), f"{label}: строка убрана после отмены")
        check(not (models / names[label][0]).exists(), f"{label}: файл удалён отменой")
    # воркеры видят отмену не мгновенно: ждём, пока все строки исчезнут,
    # иначе «останавливать нечего» может застать ещё живые закачки
    wait_empty(panel, timeout=20)
    ok, msg = panel.post("/api/cancel-download", {})
    check(not ok and msg == "Сейчас ничего не качается", f"после отмены пусто: {msg}")

    print("\n--- проверка паков (I fresh, J update, K reissued, L gone, extra) ---")
    for label in "IJKL":
        name, _c = names[label]
        (models / name).write_bytes(pack)
    ok, msg = panel.post("/api/models-check", {})
    check(ok and msg.startswith("Проверяем"), f"старт проверки: {msg}")
    ok, msg = panel.post("/api/models-check", {})
    check(not ok and msg == "Проверка моделей уже идёт", f"повтор: {msg}")
    upd = wait_updates(panel, timeout=60)
    if upd is not None:
        files = upd["files"]
        check(files.get(names["I"][0], {}).get("status") == "fresh",
              f"I fresh: {files.get(names['I'][0])}")
        check(files.get(names["J"][0], {}).get("status") == "update",
              f"J update: {files.get(names['J'][0])}")
        check(files.get(names["K"][0], {}).get("status") == "reissued",
              f"K reissued: {files.get(names['K'][0])}")
        check(files.get(names["L"][0], {}).get("status") == "gone",
              f"L gone: {files.get(names['L'][0])}")
        check(upd["extra"] == 1, f"extra: {upd['extra']}")
        check(upd["running"] is False and upd["repos_bad"] == 0,
              f"итоги: ok={upd['repos_ok']} bad={upd['repos_bad']}")
    else:
        check(False, "проверка не завершилась за отведённое время")

    print("\n--- заголовок BASALTMF против устаревшего каталога ---")
    # M: каталожные байты огромные, но заголовок цел и размер совпадает — готов
    name_m = names["M"][0]
    (models / name_m).write_bytes(make_pack(1000))
    # N: файл из каталога без внятного заголовка — не готов
    name_n = names["N"][0]
    (models / name_n).write_bytes(b"x" * 100)
    panel.post("/api/net", {})
    cfg = json.loads(config_path.read_text())
    cfg_names = {Path(str(m.get("model", ""))).name for m in cfg.get("models", [])}
    check(name_m in cfg_names, f"M (заголовок цел) в конфиге: {sorted(cfg_names)}")
    check(name_n not in cfg_names, "N (битый заголовок) не в конфиге")

    print("\n--- целостность установленных моделей (поля карточки) ---")
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(all(m["running"] is False for m in inst.values()),
          "сервер не запущен — запущенных моделей нет")
    check(inst[name_m]["ok"] is True and inst[name_m]["can_dl"] is False,
          "M: цел — готов, «Докачать» не предлагается")
    check(inst[name_n]["ok"] is False and inst[name_n]["can_dl"] is True,
          "N: битый — предлагается «Докачать»")
    check("файл повреждён или докачан не полностью" in (inst[name_n]["reason"] or ""),
          f"N: причина: {inst[name_n]['reason']}")

    print("\n--- пауза закачки ---")
    wait_empty(panel, timeout=25)
    name_c = names["C"][0]
    ok, msg = panel.post("/api/pause-download", {})
    check(not ok and msg == "«» сейчас не качается", f"пауза ничего: {msg}")
    ok, msg = panel.post("/api/download", {"file": name_c})
    check(ok and msg.startswith("Начата загрузка"), f"старт C: {msg}")
    time.sleep(0.4)
    # идёт закачка — карточка не рисует «скачка прервана»/«Докачать»
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(inst.get(name_c, {}).get("reason") is None
          and inst.get(name_c, {}).get("can_dl") is False,
          f"идёт закачка: предупреждение скрыто: {inst.get(name_c)}")
    ok, msg = panel.post("/api/pause-download", {"file": name_c})
    check(ok and msg == f"Пауза: {name_c} — докачать можно в любой момент", f"пауза: {msg}")
    row = wait_row(panel, name_c, lambda r: r["paused"], timeout=15)
    check(row is not None and row["paused"] and not row["cancelled"] and row["finished"] == 0,
          f"строка на паузе (finished=0): {row}")
    # пауза — тоже живая закачка: предупреждение по-прежнему скрыто
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(inst.get(name_c, {}).get("reason") is None
          and inst.get(name_c, {}).get("can_dl") is False,
          f"пауза: предупреждение скрыто: {inst.get(name_c)}")
    partial_c = (models / name_c).stat().st_size
    check(row is not None and row["got"] == partial_c and 0 < partial_c < SIZE,
          f"got — байты на диске: {row and row['got']} против {partial_c}")
    ok, msg = panel.post("/api/pause-download", {"file": name_c})
    check(not ok and msg == f"«{name_c}» сейчас не качается", f"повторная пауза: {msg}")
    # продолжение с паузы — повторным «Скачать», с того же места (Range)
    path_c = (f"/{names['C'][1]['repo']}/resolve/main/"
              f"{names['C'][1].get('src') or names['C'][1]['file']}")
    ok, msg = panel.post("/api/download", {"file": name_c})
    check(ok, f"возобновление: {msg}")
    row = wait_row(panel, name_c, lambda r: r["done"], timeout=60)
    check(row is not None and row["done"] and row["got"] == SIZE, "докачка после паузы завершилась")
    check(STATE.saw_range(path_c), "заглушка видела Range при возобновлении")

    print("\n--- остановка всех при закачке на паузе ---")
    name_d = names["D"][0]
    name_e = names["E"][0]
    # замедляем D: остановка «всех» обязана застать активную закачку, а
    # подтверждение паузы E приходит с новым снимком состояния (до ~2 с) —
    # на обычной скорости D докачался бы раньше
    SLOW_FILES[name_d] = 0.3
    # частичные файлы отменённых прошлых раундов убираем: иначе старт каждой
    # закачки проходит проверку «файл растёт» (2 с) и тайминги сцены плывут
    for label in "DE":
        leftover = models / names[label][0]
        if leftover.exists():
            leftover.unlink()
    ok_d, msg_d = panel.post("/api/download", {"file": name_d})
    ok_e, msg_e = panel.post("/api/download", {"file": name_e})
    check(ok_d and ok_e, f"старт D и E: {msg_d} / {msg_e}")
    time.sleep(0.4)
    ok, msg = panel.post("/api/pause-download", {"file": name_e})
    check(ok, f"пауза E: {msg}")
    row = wait_row(panel, name_e, lambda r: r["paused"], timeout=15)
    check(row is not None, "E на паузе")
    ok, msg = panel.post("/api/stop-download", {})
    check(ok and msg == f"Останавливаю {name_d} — недокачанные файлы удалены",
          f"остановка всех (идёт одна): {msg}")
    check(wait_gone(panel, name_d, 15), "D: строка убрана после отмены")
    check(not (models / name_d).exists(), "D: файл удалён отменой")
    check(panel.dl_row(name_e) is None, "E исчезла из списка (снята с паузы)")
    check(not (models / name_e).exists(), "E: файл удалён снятием с паузы")
    wait_empty(panel, timeout=25)
    SLOW_FILES.clear()

    print("\n--- обнаружение community-паков (EXTRA_REPOS) ---")
    extra0 = "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE-Basalt"
    extra1 = "Shockem/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-IQ3_S-Q8PLE-Basalt"
    extra2 = "reitsu333/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt"
    extra7 = "roofkid/Qwen4-35B-A3B-GSQ-RCO-IQ3_S-Basalt"
    # имена паков — с расширением .basalt: обнаружение берёт только такие
    # (репозитории EXTRA_REPOS сами оканчиваются на «-Basalt» — это названия
    # репозиториев, не файлов)
    fn_file = "Qwen3.8-Flash-Next-GSQ-RCO-IQ3_S-Q8PLE.basalt"
    unc_file = "Qwen3.8-Flash-Next-GSQ-RCO-abliterated-IQ3_S-Q8PLE.basalt"
    q4_file = "Qwen4-35B-A3B-GSQ-RCO-IQ3_S.basalt"
    add_tree(extra0, [tree_entry(fn_file, 500_000, "OID-E0"),
                      tree_entry("notes.txt", 10, None)])  # не .basalt — не обнаруживается
    add_tree(extra1, [tree_entry(unc_file, 60_000_000, "OID-E1")])
    add_tree(extra2, [tree_entry(q4_file, 40_000_000, "OID-E2")])
    add_tree(extra7, [tree_entry(q4_file, 41_000_000, "OID-E7")])
    ok, msg = panel.post("/api/models-check", {})
    check(ok and msg.startswith("Проверяем"), f"проверка начата: {msg}")
    upd = wait_updates(panel, timeout=90)
    check(upd is not None, "проверка завершилась")
    if upd is not None:
        disc = upd.get("discover", {})
        # 4Knopки «Добавить»: fn (оригинал) + fn (без цензуры) + qwen4 (дедуп
        # reitsu333/roofkid — одна семья) + Extra-Pack-7B из каталожного репозитория K
        check(upd["extra"] == 4, f"обнаружено 4: {upd['extra']} ({sorted(disc)})")
        fam = disc.get("qwen38-fn", {})
        check(fam.get("family_name") == "Qwen3.8 Flash-Next", f"имя семьи: {fam}")
        kinds = {it["kind"]: it for it in fam.get("items", [])}
        check(kinds.get("original", {}).get("repo") == extra0
              and kinds.get("original", {}).get("size") == "500.0 КБ",
              f"fn оригинал: {kinds.get('original')}")
        check(kinds.get("unc", {}).get("file") == unc_file, f"fn без цензуры: {kinds.get('unc')}")
        q4 = disc.get("qwen4", {}).get("items", [])
        check(len(q4) == 1 and q4[0]["repo"] == extra2,
              f"qwen4 дедуп — победитель по порядку репозиториев: {q4}")

    print("\n--- «Добавить» обнаруженный пак (catalog-add) ---")
    ok, msg = panel.post("/api/catalog-add", {"repo": extra0, "file": "z.txt"})
    check(not ok and msg == "Некорректный пакет", f"не .basalt: {msg}")
    ok, msg = panel.post("/api/catalog-add", {"repo": extra0, "file": fn_file})
    check(ok and msg == (f"Пак {fn_file} добавлен в каталог "
                         "(раздел «Qwen3.8 Flash-Next») — скачивание как обычно"),
          f"добавление: {msg}")
    extra_cat_path = state / "extra-catalog.json"
    check(extra_cat_path.exists(), "extra-catalog.json записан")
    if extra_cat_path.exists():
        extra_cat = json.loads(extra_cat_path.read_text(encoding="utf-8"))
        check(len(extra_cat) == 1 and extra_cat[0]["file"] == fn_file
              and extra_cat[0]["added"] is True and extra_cat[0]["bytes"] == 500_000,
              f"запись доп. каталога: {extra_cat}")
    ok, msg = panel.post("/api/catalog-add", {"repo": extra0, "file": fn_file})
    check(not ok and msg == f"Пак {fn_file} уже в каталоге", f"дубликат: {msg}")
    ok, msg = panel.post("/api/catalog-add", {"repo": extra7, "file": "Unknown-7B.basalt"})
    check(not ok and msg == ("Не удалось определить размер Unknown-7B.basalt — нажмите "
                             "«Обновить модели» и попробуйте снова"),
          f"неизвестный размер: {msg}")
    snap = panel.state_json()
    upd2 = snap["models"]["updates"]
    check(upd2["extra"] == 3, f"после добавления обнаружено 3: {upd2['extra']}")
    check(all(it["kind"] == "unc"
              for it in upd2["discover"].get("qwen38-fn", {}).get("items", [])),
          "оригинал убран из обнаружения, «без цензуры» остался")
    rows = [c for c in snap["models"]["catalog"] if c.get("file") == fn_file]
    check(len(rows) == 1, "добавленный пак в каталоге интерфейса")
    if rows:
        r = rows[0]
        check(r["desc"] == "Пак сообщества (Qwen3.8 Flash-Next): квантование IQ3_S.",
              f"описание: {r['desc']}")
        check(r["req"] == "", f"требование (размер не дублируем): {r['req']!r}")
        check(r["warn"] is None, "предупреждение — файл маленький")
        check(r["family_ru"] == "Qwen3.8 Flash-Next" and r["base"] == "qwen38-fn"
              and r["kind"] == "original" and r["rec"] is False,
              f"поля семьи: {r}")
        # столбик памяти: веса 500.0 КБ + KV (qwen38-fn: 6912 Б/токен × 128K) + 1.3 ГБ
        check(r["mem"]["total"] == "2.2 ГБ", f"mem total: {r['mem']['total']}")

    print("\n--- закачка добавленного пака ---")
    STATE.files[f"/{extra0}/resolve/main/{fn_file}"] = make_pack(500_000)
    ok, msg = panel.post("/api/download", {"file": fn_file})
    check(ok and msg == f"Начата загрузка {fn_file}", f"старт: {msg}")
    row = wait_row(panel, fn_file, lambda r: r["done"], timeout=30)
    check(row is not None and row["done"] and row["got"] == 500_000,
          f"закачка завершилась: {row}")
    check((models / fn_file).stat().st_size == 500_000, "файл на диске")
    cfg = json.loads(config_path.read_text(encoding="utf-8"))
    check(any(Path(str(m.get("model", ""))).name == fn_file for m in cfg.get("models", [])),
          "модель в конфиге сервера")
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(inst.get(fn_file, {}).get("alias") == "qwen38-fn",
          f"алиас из семьи каталога: {inst.get(fn_file, {})}")

    print("\n--- удаление модели во время закачки ---")
    wait_empty(panel, timeout=25)
    name_b = names["B"][0]
    ok, msg = panel.post("/api/delete", {"file": name_b})
    check(ok, f"удаление целого файла: {msg}")
    check(not (models / name_b).exists(), "целый файл удалён")
    # на паузе: удаление гасит закачку и убирает полосу
    ok, msg = panel.post("/api/download", {"file": name_b})
    check(ok, f"старт B: {msg}")
    time.sleep(0.4)
    ok, msg = panel.post("/api/pause-download", {"file": name_b})
    check(ok, f"пауза B: {msg}")
    ok, msg = panel.post("/api/delete", {"file": name_b})
    check(ok and "отменена" in (msg or ""), f"удаление на паузе: {msg}")
    check(not (models / name_b).exists(), "пауза: файл удалён")
    check(panel.dl_row(name_b) is None, "пауза: полоса исчезла")
    # во время активной закачки: удаление тоже гасит её и удаляет файл
    ok, msg = panel.post("/api/download", {"file": name_b})
    check(ok, f"старт B (активная): {msg}")
    time.sleep(0.4)
    ok, msg = panel.post("/api/delete", {"file": name_b})
    check(ok and "отменена" in (msg or ""), f"удаление во время закачки: {msg}")
    check(not (models / name_b).exists(), "активная: файл удалён")
    inst = {m["name"]: m for m in panel.state_json()["models"]["installed"]}
    check(name_b not in inst, "активная: карточка пуста (без «Докачать»)")

    print("\n--- добавленный пак переживает перезапуск ---")
    panel.stop()
    panel = Panel(home, state)
    snap2 = panel.state_json()
    rows2 = [c for c in snap2["models"]["catalog"] if c.get("file") == fn_file]
    check(len(rows2) == 1, "добавленный пак в каталоге после перезапуска")
    inst2 = {m["name"]: m for m in snap2["models"]["installed"]}
    check(inst2.get(fn_file, {}).get("ok") is True, "модель готова после перезапуска")
    # перезапущенную панель гасим сами: иначе она останется держать порт
    panel.stop()


def wait_empty(panel, timeout):
    """Ждём, пока список закачек опустеет (воркер убирает строку, увидев отмену)."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not panel.state_json()["models"]["dl"]:
            return True
        time.sleep(0.1)
    return False


def wait_row(panel, name, pred, timeout):
    """Ждём строку закачки с выполнением pred (None — не дождались)."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        row = panel.dl_row(name)
        if row is not None and pred(row):
            return row
        time.sleep(0.1)
    return None


def wait_gone(panel, name, timeout):
    """Ждём исчезновения строки закачки из списка (отменённые убирают сразу)."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if panel.dl_row(name) is None:
            return True
        time.sleep(0.1)
    return False


def wait_updates(panel, timeout):
    """Ждём окончания фоновой проверки паков."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        upd = panel.state_json()["models"]["updates"]
        if not upd["running"]:
            return upd
        time.sleep(0.1)
    return None


if __name__ == "__main__":
    sys.exit(main())