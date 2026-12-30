#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Чёрный тест конфигов клиентских приложений Rust-панели (партия 6, раздел 10).

Сеть не нужна: галочки автопроверок выключены, порт движка мёртвый. HOME и
состояние — песочница, порт 8092. Запускается бинарь панели; все проверки —
через HTTP API и файлы в песочном HOME.

Покрытие:
  * отказ без моделей в конфиге сервера;
  * запись локальных конфигов всех 10 приложений (opencode global + слияние,
    continue/zed/goose/cline/crush/dsh/openclaw/openclaude/aider), в том
    числе слияние с чужими настройками и отметки в текстовых конфигах;
  * раздел снимка clients (where/written);
  * remote-цель: отказ без «Домашней сети», запись в Загрузки/basalt-clients
    + README.txt;
  * удаление: свои файлы — по отметке, общие — только блок Basalt,
    восстановление из .basalt-bak, «не найден — удалять нечего».

Запуск: python3 tests/rustclitest.py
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
SANDBOX = Path(tempfile.gettempdir()) / "basalt-manager-tests" / "rustclitest"
PANEL_PORT = 8092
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
        run_checks(panel, home, state, eng, dead_port)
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


def run_checks(panel, home, state, eng, dead_port):
    print("\n--- без моделей в конфиге сервера ---")
    r = panel.post("/api/clients", {"app": "aider"})
    check(r.get("ok") is False
          and r.get("message") == "В конфиге сервера нет моделей — сначала скачайте модель (раздел «Модели»)",
          f"отказ без моделей: {r.get('message')!r}")
    r = panel.post("/api/client-delete", {"app": "zzz"})
    check(r.get("ok") is False and r.get("message") == "Неизвестное приложение",
          f"неизвестное приложение: {r.get('message')!r}")

    print("\n--- модели в конфиге: запись локальных конфигов ---")
    cfg = json.loads((eng / "basalt_config.json").read_text())
    cfg["models"] = [
        {"model": "Qwen4-Test.basalt", "alias": "qwen4", "max-context": 32768},
        {"model": "Gemma4-Test.basalt", "alias": "gemma4", "max-context": 8192},
    ]
    (eng / "basalt_config.json").write_text(json.dumps(cfg, ensure_ascii=False))

    # opencode: глобальный конфиг с нуля
    r = panel.post("/api/clients", {"app": "opencode"})
    oc_path = home / ".config" / "opencode" / "opencode.json"
    check(r.get("ok") is True
          and r.get("message") == f"Записан {oc_path} "
                          f"(глобальный конфиг; модели записаны в конфиг: qwen4, gemma4)",
          f"opencode: {r.get('message')!r}")
    oc = json.loads(oc_path.read_text())
    prov = oc["providers"]["basalt"]
    check(prov["settings"]["baseURL"] == f"http://127.0.0.1:{dead_port}/v1",
          f"baseURL: {prov['settings']['baseURL']!r}")
    # предел вывода — четверть контекста (1024…32768): потолок больше контекста
    # ломает компакцию OpenCode, см. clients.rs::opencode_output_limit
    check(prov["models"]["qwen4"]["limit"] == {"context": 32768, "output": 8192},
          f"лимиты qwen4: {prov['models']['qwen4']['limit']}")
    check(prov["models"]["gemma4"]["limit"]["output"] == 2048, "output gemma4")

    # opencode: слияние с чужим провайдером
    oc["providers"]["other"] = {"x": 1}
    oc_path.write_text(json.dumps(oc, ensure_ascii=False))
    panel.post("/api/clients", {"app": "opencode"})
    oc2 = json.loads(oc_path.read_text())
    check("other" in oc2["providers"] and "basalt" in oc2["providers"],
          "чужой провайдер сохранён при слиянии")

    # continue: текст с отметкой
    r = panel.post("/api/clients", {"app": "continue"})
    cont_path = home / ".continue" / "config.yaml"
    check(r.get("ok") is True and r.get("message") == f"Записан {cont_path} (модели: qwen4, gemma4)",
          f"continue: {r.get('message')!r}")
    text = cont_path.read_text()
    check("Basalt Manager" in text and "model: qwen4" in text and "model: gemma4" in text,
          "continue: отметка и модели на месте")

    # zed: слияние в существующий settings.json
    zed_path = home / ".config" / "zed" / "settings.json"
    zed_path.parent.mkdir(parents=True, exist_ok=True)
    zed_path.write_text(json.dumps({"theme": "dark"}))
    r = panel.post("/api/clients", {"app": "zed"})
    zed = json.loads(zed_path.read_text())
    check(zed.get("theme") == "dark" and "basalt" in zed["language_models"]["openai_compatible"],
          "zed: чужие настройки сохранены, блок добавлен")
    check(str(r.get("message", "")).startswith(f"Провайдер «basalt» записан в {zed_path}."),
          f"zed: сообщение: {r.get('message')!r}")
    check("BASALT_API_KEY (сервер без ключа — подойдёт любой)" in r.get("message", ""),
          "zed: заметка про ключ без ключа сервера")

    # goose: отдельный файл, ключа нет
    r = panel.post("/api/clients", {"app": "goose"})
    goose_path = home / ".config" / "goose" / "custom_providers" / "basalt.json"
    check(r.get("ok") is True
          and r.get("message").endswith(". Ключ не задан — сервер принимает запросы без него"),
          f"goose: {r.get('message')!r}")
    goose = json.loads(goose_path.read_text())
    check(goose["requires_auth"] is False and goose["api_key_env"] == "BASALT_API_KEY",
          "goose: requires_auth/api_key_env")

    # cline: слияние providers.json
    r = panel.post("/api/clients", {"app": "cline"})
    cline_path = home / ".cline" / "data" / "settings" / "providers.json"
    cline = json.loads(cline_path.read_text())
    check("openai-compatible" in cline["providers"] and cline["providers"]["openai-compatible"]["tokenSource"] == "manual",
          "cline: запись на месте")
    check(str(r.get("message", "")).startswith(f"Провайдер openai-compatible записан в {cline_path}"),
          f"cline: сообщение: {r.get('message')!r}")

    # crush
    r = panel.post("/api/clients", {"app": "crush"})
    crush_path = home / ".config" / "crush" / "crush.json"
    crush = json.loads(crush_path.read_text())
    check(crush["providers"]["basalt"]["api_key"] == "local-no-key",
          f"crush: ключ-заглушка: {crush['providers']['basalt']['api_key']!r}")

    # dsh: сначала пишется, потом — сниппет (файл уже есть)
    r = panel.post("/api/clients", {"app": "dsh"})
    dsh_path = home / ".dsh" / "cordis.patch.yml"
    check(r.get("ok") is True and str(r.get("message", "")).startswith(f"Записан {dsh_path}"),
          f"dsh: {r.get('message')!r}")
    check("- insert:" in dsh_path.read_text(), "dsh: «- insert:» на месте")

    # openclaw: слияние + модель по умолчанию
    ow_path = home / ".openclaw" / "openclaw.json"
    ow_path.parent.mkdir(parents=True, exist_ok=True)
    ow_path.write_text(json.dumps({"agents": {"defaults": {}}}))
    r = panel.post("/api/clients", {"app": "openclaw"})
    ow = json.loads(ow_path.read_text())
    check("basalt" in ow["models"]["providers"], "openclaw: провайдер на месте")
    check(ow["agents"]["defaults"]["model"]["primary"] == "basalt/qwen4",
          f"openclaw: модель по умолчанию: {ow['agents']['defaults']['model'].get('primary')!r}")
    check("basalt/qwen4" in r.get("message", ""), "openclaw: сообщение про модель")

    # openclaude: env-блок + права 600
    r = panel.post("/api/clients", {"app": "openclaude"})
    ocj_path = home / ".openclaude.json"
    ocj = json.loads(ocj_path.read_text())
    check(ocj["env"]["OPENAI_MODEL"] == "qwen4" and "OPENAI_BASE_URL" in ocj["env"],
          "openclaude: env-блок")
    check(oct(ocj_path.stat().st_mode)[-3:] == "600",
          f"openclaude: права 600: {oct(ocj_path.stat().st_mode)}")

    # aider
    r = panel.post("/api/clients", {"app": "aider"})
    aider_path = home / ".aider.conf.yml"
    check(r.get("ok") is True
          and r.get("message") == (
              f"Записан {aider_path} (модель openai/qwen4); другие скачанные модели: gemma4 — "
              "переключаются строкой model:. Aider также читает .aider.conf.yml в корне проекта — он важнее домашнего"),
          f"aider: {r.get('message')!r}")

    print("\n--- раздел снимка clients ---")
    clients = panel.state_json()["clients"]
    check(len(clients) == 10, f"10 приложений: {len(clients)}")
    by_id = {c["id"]: c for c in clients}
    check(all(c["target"] == "local" for c in clients), "цель local")
    check(by_id["aider"]["where"] == str(aider_path) and by_id["aider"]["written"] is True,
          f"aider: where/written: {by_id['aider']}")
    check(by_id["zed"]["where"] == str(zed_path) and by_id["zed"]["written"] is True,
          "zed: where/written")

    print("\n--- remote: отказ без «Домашней сети» ---")
    r = panel.post("/api/clients", {"app": "aider", "target": "remote"})
    check(r.get("ok") is False
          and r.get("message") == "Сервер слушает только этот ПК — включите «Домашняя сеть» в карточке API и повторите",
          f"отказ: {r.get('message')!r}")

    print("\n--- удаление ---")
    r = panel.post("/api/client-delete", {"app": "continue"})
    check(r.get("ok") is True and r.get("message") == f"Удалён {cont_path}",
          f"continue удалён: {r.get('message')!r}")
    check(not cont_path.exists(), "файла continue нет")
    r = panel.post("/api/client-delete", {"app": "continue"})
    check(r.get("ok") is False
          and r.get("message") == f"Continue: конфиг {cont_path} не найден — удалять нечего",
          f"повторное удаление: {r.get('message')!r}")

    # zed: блок убран, файл с чужими настройками остался
    r = panel.post("/api/client-delete", {"app": "zed"})
    check(r.get("ok") is True and r.get("message") == f"Блок Basalt убран из {zed_path}",
          f"zed: {r.get('message')!r}")
    zed2 = json.loads(zed_path.read_text())
    check(zed2.get("theme") == "dark" and "basalt" not in zed2.get("language_models", {}).get("openai_compatible", {}),
          "zed: чужие настройки целы, блок убран")

    # aider без отметки менеджера — отказ
    aider_path.write_text("model: my-own\n")
    r = panel.post("/api/client-delete", {"app": "aider"})
    check(r.get("ok") is False
          and r.get("message") == f"{aider_path} создан не менеджером — удалите блок Basalt вручную",
          f"aider без отметки: {r.get('message')!r}")

    # continue: восстановление из .basalt-bak
    cont_path.parent.mkdir(parents=True, exist_ok=True)
    cont_path.write_text("name: Basalt\n# Сгенерировано Basalt Manager.\n")
    bak = cont_path.with_name(cont_path.name + ".basalt-bak")
    bak.write_text("старый конфиг пользователя\n")
    r = panel.post("/api/client-delete", {"app": "continue"})
    check(r.get("ok") is True
          and r.get("message") == (
              f"Старый конфиг восстановлен из копии {bak.name}; модели Basalt убраны из {cont_path}"),
          f"восстановление: {r.get('message')!r}")
    check(cont_path.read_text() == "старый конфиг пользователя\n" and not bak.exists(),
          "старый конфиг вернулся, копия убрана")

    print("\n--- remote: запись в Загрузки/basalt-clients ---")
    r = panel.post("/api/net", {"key": "on"})
    check(r.get("ok") is True, f"ключ включён: {r.get('message')!r}")
    r = panel.post("/api/net", {"mode": "lan"})
    check(r.get("ok") is True, f"режим lan: {r.get('message')!r}")
    # смена сети перегенерировала конфиг сервера: «скачанные» модели из него
    # выпали (файлов на диске нет) — возвращаем записи, как после закачки
    (eng / "basalt_config.json").write_text(json.dumps(cfg, ensure_ascii=False))
    r = panel.post("/api/clients", {"app": "aider", "target": "remote"})
    check(r.get("ok") is True
          and str(r.get("message", "")).startswith("Файл "),
          f"remote-запись: {r.get('message')!r}")
    # папка «Загрузки» в песочнице создаётся панелью (ни одной нет — Downloads)
    cdir = home / "Downloads" / "basalt-clients"
    if not cdir.is_dir():
        cdir = home / "Загрузки" / "basalt-clients"
    check((cdir / "aider.conf.yml").is_file(), "файл в basalt-clients")
    check((cdir / "README.txt").is_file(), "README.txt создан")
    readme = (cdir / "README.txt").read_text()
    check(readme.startswith("Конфиги клиентов Basalt — сгенерировано Basalt Manager."),
          "README: заголовок")
    check("Aider     aider.conf.yml" in readme and "Zed       zed-settings.json" in readme,
          "README: инструкции по клиентам")

    print("\n--- remote: раздел снимка ---")
    st = json.loads((state / "settings.json").read_text())
    st["client-target"] = "remote"
    (state / "settings.json").write_text(json.dumps(st, ensure_ascii=False))
    clients = panel.state_json()["clients"]
    by_id = {c["id"]: c for c in clients}
    check(all(c["target"] == "remote" for c in clients), "цель remote в снимке")
    check(by_id["aider"]["where"] == str(cdir / "aider.conf.yml")
          and by_id["aider"]["written"] is True,
          f"aider remote: {by_id['aider']}")
    check(by_id["zed"]["written"] is False, "незаписанный файл: written=false")


if __name__ == "__main__":
    sys.exit(main())
