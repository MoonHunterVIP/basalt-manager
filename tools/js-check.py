#!/usr/bin/env python3
"""Проверка JS-модулей панели синтаксисом настоящего Firefox (без Node).

Без node единственная честная проверка JS — движок браузера. Инструмент
открывает стенд в geckodriver и скармливает каждый модуль `new Function`:
синтаксическая ошибка находится с номером строки до того, как страница
успеет показать плашку «Ошибка интерфейса».

    python3 tools/js-check.py [--url http://127.0.0.1:8137] [модуль ...]

Без аргументов проверяются все файлы из rust/panel/assets/web/js.
Нужны: firefox, geckodriver (оба есть в PATH).
"""

import argparse
import json
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

DRIVER = "http://127.0.0.1:4447"
ROOT = Path(__file__).resolve().parent.parent
JS_DIR = ROOT / "rust" / "panel" / "assets" / "web" / "js"


def req(path, method="GET", body=None, timeout=60):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(DRIVER + path, data=data, method=method,
                               headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(r, timeout=timeout) as resp:
        return json.loads(resp.read().decode())


def wait_driver(tried=30):
    for _ in range(tried):
        try:
            req("/status", timeout=3)
            return
        except Exception:  # noqa: BLE001 — ждём, пока драйвер поднимется
            time.sleep(0.3)
    raise SystemExit("geckodriver не отвечает на " + DRIVER)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", default="http://127.0.0.1:8137")
    ap.add_argument("modules", nargs="*", help="имена файлов без .js (по умолчанию — все)")
    args = ap.parse_args()

    files = (args.modules or sorted(p.stem for p in JS_DIR.glob("*.js")))
    driver = subprocess.Popen(["geckodriver", "--port", "4447", "--log", "fatal"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_driver()
        sess = req("/session", "POST", {
            "capabilities": {
                "alwaysMatch": {
                    "browserName": "firefox",
                    "pageLoadStrategy": "eager",
                    "moz:firefoxOptions": {"args": ["-headless"]},
                }
            }
        })["value"]["sessionId"]
        req(f"/session/{sess}/url", "POST", {"url": args.url + "/"}).get("value")
        code = ("var path = arguments[0].path;"
                "return fetch(path).then(function (r) { return r.text(); })"
                ".then(function (t) { try { new Function(t); return 'ok'; }"
                "  catch (e) { return e.name + ': ' + e.message; } });")
        bad = 0
        for name in files:
            v = req(f"/session/{sess}/execute/sync", "POST",
                    {"script": code, "args": [{"path": "/js/" + name + ".js"}]})
            res = v.get("value")
            print(f"{name:>10}: {res}")
            if res != "ok":
                bad += 1
        req(f"/session/{sess}", "DELETE")
        return 1 if bad else 0
    finally:
        driver.terminate()


if __name__ == "__main__":
    sys.exit(main())
