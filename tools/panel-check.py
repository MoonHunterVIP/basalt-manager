#!/usr/bin/env python3
"""Проверка веб-интерфейса панели в настоящем Firefox (без Selenium).

Инструмент поднимает geckodriver, открывает адрес панели, ждёт, пока интерфейс
отрисует первый снимок, и сообщает то, что видно по-настоящему: ошибки JS,
текст аварийной плашки, несколько значений из модели состояния и скриншот.

    python3 tools/panel-check.py --url http://127.0.0.1:8137/ --view models \\
            --out /tmp/opencode/models.png

Нужны: firefox, geckodriver (оба есть в PATH).
"""

import argparse
import base64
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request

DRIVER = "http://127.0.0.1:4447"


def req(driver_path, method="GET", body=None, timeout=60):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(DRIVER + driver_path, data=data, method=method,
                              headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(r, timeout=timeout) as resp:
        return json.loads(resp.read().decode())


def wait_driver(tried=30):
    last = None
    for _ in range(tried):
        try:
            req("/status", timeout=3)
            return True
        except Exception as e:  # noqa: BLE001 — ждём, пока порт поднимется
            last = e
            time.sleep(0.3)
    raise SystemExit("geckodriver не отвечает: %s" % last)


def value(resp):
    """geckodriver отвечает {'value': …} либо {'value': {'error': …}}."""
    v = resp.get("value")
    if isinstance(v, dict) and ("error" in v or "errorStatusCode" in v):
        raise SystemExit("ошибка драйвера: %s — %s" % (v.get("error"), v.get("message")))
    return v


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", default="http://127.0.0.1:8137/")
    ap.add_argument("--view", help="раздел: main|models|api|log|settings")
    ap.add_argument("--tab", help="вкладка раздела «Модели»: catalog|installed")
    ap.add_argument("--theme", help="dark|light")
    ap.add_argument("--wait", type=float, default=3.5, help="сколько секунд ждать снимков")
    ap.add_argument("--out", help="куда сохранить скриншот (png)")
    ap.add_argument("--size", default="1500,950")
    ap.add_argument("--scroll", type=int, default=0, help="прокрутить на N пикселей перед снимком")
    ap.add_argument("--eval", action="append", default=[], metavar="JS",
                    help="дополнительное выражение для чтения состояния")
    ap.add_argument("--then", action="append", default=[], metavar="JS",
                    help="действие в интерфейсе перед снимком (открыть мастер, переключить шаг)")
    args = ap.parse_args()

    url = args.url
    join = "&" if "?" in url else "?"
    extra = []
    if args.view:
        extra.append("view=" + args.view)
    if args.tab:
        extra.append("tab=" + args.tab)
    if args.theme:
        extra.append("theme=" + args.theme)
    if extra:
        url += join + "&".join(extra)

    proc = subprocess.Popen(["geckodriver", "--port", "4447", "--log", "error"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_driver()
        w, h = (int(x) for x in args.size.split(","))
        sess = value(req("/session", "POST", {"capabilities": {
            "alwaysMatch": {
                "browserName": "firefox",
                "moz:firefoxOptions": {"args": ["-headless", "--width", str(w), "--height", str(h)],
                                       "prefs": {"ui.submenu_delay": 0}},
            }}}))
        sid = sess["sessionId"]
        d = lambda p, m="GET", b=None: req("/session/" + sid + p, m, b)  # noqa: E731

        d("/url", "POST", {"url": url})
        time.sleep(args.wait)

        probe = """
        function txt(sel) { var e = document.querySelector(sel); return e ? e.textContent.trim() : null; }
        var s = window.Basalt && window.Basalt.state;
        var err = document.getElementById('js-error');
        return {
          title: document.title,
          lang: document.documentElement.lang,
          errors: err ? err.textContent.trim() : '',
          view: s ? s.view : null,
          running: s ? s.running : null,
          loading: s ? s.loading : null,
          loaded: s ? s.loadedFile : null,
          models: s ? s.installed.length : null,
          catalog: window.Basalt ? window.Basalt.CATALOG.length : null,
          downloads: s ? s.downloads.length : null,
          version: s ? s.manager.version : null,
          engine: s ? s.engine.version : null,
          status: txt('#q-status-text'),
          model: txt('#q-model option:checked'),
          ctxHint: txt('#ctx-hint'),
          side: txt('#side-speed'),
          top: txt('#top-state'),
          toast: (document.querySelector('.toast') || {}).textContent,
          docHeight: document.documentElement.scrollHeight
        };
        """
        out = value(d("/execute/sync", "POST", {"script": "return (function(){%s})();" % probe, "args": []}))
        for k, v in out.items():
            if v not in (None, "", 0) or k in ("models", "catalog"):
                print("%-9s %s" % (k, v if not isinstance(v, str) else v.replace("\n", " ")[:160]))

        # действия внутри интерфейса (открыть мастер, шагнуть) — и повторный замер,
        # чтобы скриншот показывал состояние ПОСЛЕ действия
        for js in args.then:
            value(d("/execute/sync", "POST", {"script": "return (function(){%s})();" % js, "args": []}))
            time.sleep(0.8)
        if args.then:
            out = value(d("/execute/sync", "POST", {"script": "return (function(){%s})();" % probe, "args": []}))

        for js in args.eval:
            got = value(d("/execute/sync", "POST", {"script": "return (%s);" % js, "args": []}))
            # JSON, а не repr: русские строки остаются читаемыми, а кавычки —
            # кавычками, поэтому вывод можно передать json.loads
            print("eval      ", json.dumps(got, ensure_ascii=False))

        # прокрутка: экран высокий, нижняя часть раздела в кадр иначе не попадает
        if args.scroll:
            value(d("/execute/sync", "POST", {"script": "window.scrollTo(0, %d); return true;" % args.scroll, "args": []}))
            time.sleep(0.6)
        if args.out:
            png = base64.b64decode(value(d("/screenshot")))
            with open(args.out, "wb") as fh:
                fh.write(png)
            print("скриншот  %s (%d КБ)" % (args.out, len(png) // 1024))

        # журнал браузера собирать нечем (geckodriver его не отдаёт), но ошибки
        # интерфейса уже собраны в #js-error — их показывает поле errors выше
        sys.exit(1 if out["errors"] else 0)
    finally:
        proc.terminate()
        proc.wait(timeout=5)


if __name__ == "__main__":
    main()
